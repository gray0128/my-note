//! Daemon Tier 1 plugin discovery, invocation, and verified Tier 2 `.wasm` byte serving
//! (`docs/interface-contracts.md` §3.2 `/v1/local/plugins*`, `M5-P2`, D10).

use crate::daemon::{core_err_to_response, ok_json, DaemonState};
use crate::wasm_host::resolve_invocation_target;
use axum::extract::{Path as AxumPath, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::plugin::{PluginResult, PluginSlot};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Default, Deserialize)]
pub(crate) struct InvokePluginBody {
    pub slot: Option<PluginSlot>,
    #[serde(alias = "action", alias = "command_id", alias = "action_id")]
    pub action_or_command_id: Option<String>,
    pub block_id: Option<String>,
    #[serde(default)]
    pub expected_heads: Vec<String>,
    #[serde(default)]
    pub args: BTreeMap<String, serde_json::Value>,
    pub content: Option<String>,
    pub lang: Option<String>,
}

/// `GET /v1/local/plugins` — lazy scan of valid plugin manifests + load diagnostics (zero secret values).
pub(crate) async fn handle_list_plugins(State(state): State<Arc<DaemonState>>) -> Response {
    let host = state.plugin_host.clone();
    let res = tokio::task::spawn_blocking(move || host.discovery_report()).await;
    match res {
        Ok(report) => ok_json(report),
        Err(e) => core_err_to_response(CoreError::new(
            ErrorCode::IntegrityError,
            format!("plugin discovery worker join error: {e}"),
            "Retry plugin listing",
        )),
    }
}

/// `GET /v1/local/plugins/{id}/module.wasm` — serve raw `.wasm` bytes ONLY when
/// `runtime == "wasm"` + `tier2_capable == true` + verified `module.imports().is_empty()` + ABI v1.
pub(crate) async fn handle_get_plugin_wasm(
    State(state): State<Arc<DaemonState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let host = state.plugin_host.clone();
    let res = tokio::task::spawn_blocking(move || host.read_tier2_verified_wasm_bytes(&id)).await;
    match res {
        Ok(Ok(wasm_bytes)) => {
            let mut resp = (StatusCode::OK, wasm_bytes).into_response();
            resp.headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("application/wasm"));
            resp
        }
        Ok(Err(err)) => core_err_to_response(err),
        Err(e) => core_err_to_response(CoreError::new(
            ErrorCode::IntegrityError,
            format!("plugin wasm reader join error: {e}"),
            "Retry fetching module.wasm",
        )),
    }
}

/// `POST /v1/local/plugins/{id}/invoke` — Tier 1 plugin execution ONLY.
/// Strictly refuses `is_locked == true` blocks with `423 BLOCK_LOCKED` before any WASM instantiation.
/// Mutating results (`replace_content` / `insert_block`) write via single-writer `LocalStore`
/// with forced `actor = "plugin:<id>"` and broadcast live WS + `LocalIpc` `block.saved` frames.
pub(crate) async fn handle_invoke_plugin(
    State(state): State<Arc<DaemonState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<InvokePluginBody>,
) -> Response {
    let host_for_manifest = state.plugin_host.clone();
    let id_for_manifest = id.clone();
    let manifest_res =
        tokio::task::spawn_blocking(move || host_for_manifest.find_plugin_manifest(&id_for_manifest)).await;
    let (manifest, plugin_dir) = match manifest_res {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => return core_err_to_response(err),
        Err(e) => {
            return core_err_to_response(CoreError::new(
                ErrorCode::IntegrityError,
                format!("plugin lookup join error: {e}"),
                "Retry plugin invocation",
            ))
        }
    };

    let mut block_ctx: Option<mynote_store::BlockDetailDto> = None;
    if let Some(ref bid) = body.block_id {
        let fetched = {
            let store = state.store.lock().unwrap();
            store.get_block(bid)
        };
        let detail = match fetched {
            Ok(d) => d,
            Err(err) => return core_err_to_response(err),
        };
        if detail.is_locked {
            return core_err_to_response(CoreError::new(
                ErrorCode::BlockLocked,
                format!(
                    "block '{bid}' is locked (Tier 2 Vault); Daemon never executes plugins on locked blocks"
                ),
                "Execute Tier 2-capable WASM plugins inside the isolated desktop Web Worker via GET /v1/local/plugins/:id/module.wasm",
            ));
        }
        if !body.expected_heads.is_empty() {
            let exp_set: BTreeSet<&String> = body.expected_heads.iter().collect();
            let act_set: BTreeSet<&String> = detail.head_op_ids.iter().collect();
            if exp_set != act_set {
                return core_err_to_response(
                    CoreError::new(
                        ErrorCode::HeadMismatch,
                        format!("block {bid} heads changed concurrently"),
                        "Refresh block state and retry plugin invocation",
                    )
                    .with_details(serde_json::json!({
                        "expected_heads": body.expected_heads,
                        "actual_heads": detail.head_op_ids,
                    })),
                );
            }
        }
        block_ctx = Some(detail);
    }

    let (resolved_slot, resolved_action) =
        match resolve_invocation_target(&manifest, body.slot, body.action_or_command_id.as_deref()) {
            Ok(pair) => pair,
            Err(err) => return core_err_to_response(err),
        };

    let input_content = match (&block_ctx, &body.content) {
        (Some(detail), _) => match detail.content.clone() {
            Some(c) => c,
            None => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::KeyMissing,
                    format!("block '{}' content is unavailable", detail.id),
                    "Sync missing keys before running plugins on this block",
                ))
            }
        },
        (None, Some(c)) => c.clone(),
        (None, None) => String::new(),
    };
    let input_lang = body
        .lang
        .clone()
        .or_else(|| block_ctx.as_ref().map(|d| d.lang.clone()))
        .unwrap_or_else(|| "text".to_string());
    let ctx_block_id = block_ctx.as_ref().map(|d| d.id.clone());
    let ctx_buffer_id = block_ctx.as_ref().map(|d| d.buffer_id.clone());

    let host_exec = state.plugin_host.clone();
    let manifest_clone = manifest.clone();
    let action_clone = resolved_action.clone();
    let args_clone = body.args.clone();
    let invoke_res = tokio::task::spawn_blocking(move || {
        host_exec.invoke_installed_plugin(
            &manifest_clone,
            &plugin_dir,
            &crate::wasm_host::InstalledInvokeParams {
                slot: resolved_slot,
                action: &action_clone,
                content: &input_content,
                lang: &input_lang,
                block_id: ctx_block_id.as_deref(),
                buffer_id: ctx_buffer_id.as_deref(),
                caller_args: &args_clone,
            },
        )
    })
    .await;

    let outcome = match invoke_res {
        Ok(Ok(out)) => out,
        Ok(Err(err)) => return core_err_to_response(err),
        Err(e) => {
            return core_err_to_response(CoreError::new(
                ErrorCode::IntegrityError,
                format!("plugin worker join error: {e}"),
                "Retry plugin invocation",
            ))
        }
    };

    let forced_actor = manifest.actor_tag();
    let mutation_res = apply_plugin_result_mutation(
        &state,
        block_ctx.as_ref(),
        &body.expected_heads,
        &forced_actor,
        &outcome.result,
    );

    match mutation_res {
        Ok(Some((receipt, updated_blk))) => {
            state.broadcast_block_upserted_with_actor(&updated_blk.id, Some(&forced_actor));
            state.sync_notify.notify_one();
            ok_json(serde_json::json!({
                "plugin_id": manifest.id,
                "slot": resolved_slot,
                "action": resolved_action,
                "actor": forced_actor,
                "result": outcome.result,
                "receipt": receipt,
                "block": updated_blk,
            }))
        }
        Ok(None) => ok_json(serde_json::json!({
            "plugin_id": manifest.id,
            "slot": resolved_slot,
            "action": resolved_action,
            "actor": forced_actor,
            "result": outcome.result,
            "receipt": serde_json::Value::Null,
        })),
        Err(err) => core_err_to_response(err),
    }
}

fn apply_plugin_result_mutation(
    state: &DaemonState,
    block_ctx: Option<&mynote_store::BlockDetailDto>,
    expected_heads: &[String],
    forced_actor: &str,
    result: &PluginResult,
) -> Result<Option<(mynote_store::WriteReceipt, mynote_store::BlockDetailDto)>, CoreError> {
    match result {
        PluginResult::ReplaceContent {
            content: new_content,
            lang: new_lang,
        } => {
            if let Some(detail) = block_ctx {
                let mut store = state.store.lock().unwrap();
                let latest = store.get_block(&detail.id)?;
                if latest.is_locked {
                    return Err(CoreError::new(
                        ErrorCode::BlockLocked,
                        format!("block '{}' became locked concurrently", detail.id),
                        "Unlock in desktop UI",
                    ));
                }
                let heads: Vec<String> = if !expected_heads.is_empty() {
                    expected_heads.to_vec()
                } else if latest.has_conflict {
                    return Err(CoreError::new(
                        ErrorCode::ConflictPresent,
                        format!(
                            "block '{}' has multiple concurrent versions; pass expected_heads explicitly",
                            detail.id
                        ),
                        "Merge concurrent versions first or pass expected_heads",
                    ));
                } else {
                    latest.head_op_ids.clone()
                };
                let wr = store.update_block(&detail.id, new_content, &heads, false, forced_actor)?;
                if let Some(l) = new_lang
                    .as_ref()
                    .filter(|l| !l.trim().is_empty() && l.as_str() != latest.lang)
                {
                    store.move_block(&detail.id, None, None, None, Some(l), forced_actor)?;
                }
                let updated = store.get_block_for_daemon(&detail.id)?;
                Ok(Some((wr, updated)))
            } else {
                Ok(None)
            }
        }
        PluginResult::InsertBlock {
            buffer,
            after_block_id,
            lang: ins_lang,
            content: ins_content,
        } => {
            let mut store = state.store.lock().unwrap();
            let default_buf = block_ctx.map(|d| d.buffer_id.as_str()).unwrap_or("scratch");
            let target_buf = buffer.as_deref().unwrap_or(default_buf);
            let target_after = after_block_id.clone().or_else(|| block_ctx.map(|d| d.id.clone()));
            let wr = store.add_block(
                target_buf,
                ins_content,
                Some(ins_lang),
                target_after.as_deref(),
                forced_actor,
                None,
            )?;
            let inserted = store.get_block_for_daemon(&wr.block_id)?;
            Ok(Some((wr, inserted)))
        }
        PluginResult::Noop
        | PluginResult::Toast { .. }
        | PluginResult::Gutter { .. }
        | PluginResult::View { .. } => Ok(None),
    }
}
