//! Daemon Tier 1 plugin discovery, invocation, `reactor` loop-guarded event runner,
//! and verified Tier 2 `.wasm` byte serving
//! (`.ael/system.k` `/v1/local/plugins*`, `M5-P2..P4`, D10, `SEC-10`).

use crate::daemon::{core_err_to_response, ok_json, DaemonState};
use crate::exec_host::enforce_exec_output_gates;
use crate::local_ipc::{IpcEventPayload, IpcSubscribeEvent};
use crate::wasm_host::{resolve_invocation_target, InstalledInvokeParams};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::plugin::{PluginManifestV1, PluginResult, PluginRuntime, PluginSlot, ReactorEventKind};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use zeroize::{Zeroize, Zeroizing};

#[derive(Default, Deserialize)]
pub(crate) struct PutPluginOptionsBody {
    #[serde(default)]
    pub values: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,
    #[serde(default)]
    pub unset: Vec<String>,
}

impl Drop for PutPluginOptionsBody {
    fn drop(&mut self) {
        for val in self.secrets.values_mut() {
            val.zeroize();
        }
    }
}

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
    #[serde(default)]
    pub is_locked: bool,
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

/// `GET /v1/local/plugins/{id}/options` — return redacted persistent & effective options plus
/// `configured_secrets: string[]` (never returns secret plaintext values).
pub(crate) async fn handle_get_plugin_options(
    State(state): State<Arc<DaemonState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let host = state.plugin_host.clone();
    let data_dir = host
        .data_dir()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| state.store.lock().unwrap().data_dir().to_path_buf());
    let res =
        tokio::task::spawn_blocking(move || host.inspect_installed_plugin_options(&id, &data_dir)).await;
    match res {
        Ok(Ok(view)) => ok_json(view),
        Ok(Err(err)) => core_err_to_response(err),
        Err(e) => core_err_to_response(CoreError::new(
            ErrorCode::IntegrityError,
            format!("plugin options reader join error: {e}"),
            "Retry fetching plugin options",
        )),
    }
}

/// `PUT /v1/local/plugins/{id}/options` — atomically update non-secret `plugin_options.json`
/// (`0600` / Windows Protected NTFS DACL) and OS credential store `secrets`, returning redacted view.
pub(crate) async fn handle_put_plugin_options(
    State(state): State<Arc<DaemonState>>,
    AxumPath(id): AxumPath<String>,
    Json(mut body): Json<PutPluginOptionsBody>,
) -> Response {
    let host = state.plugin_host.clone();
    let data_dir = host
        .data_dir()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| state.store.lock().unwrap().data_dir().to_path_buf());
    let values = std::mem::take(&mut body.values);
    let unset = std::mem::take(&mut body.unset);
    let mut zeroizing_secrets = BTreeMap::new();
    for (k, mut v) in std::mem::take(&mut body.secrets) {
        let z = Zeroizing::new(std::mem::take(&mut v));
        v.zeroize();
        zeroizing_secrets.insert(k, z);
    }

    let res = tokio::task::spawn_blocking(move || {
        host.update_installed_plugin_options(&id, &data_dir, &values, &zeroizing_secrets, &unset)
    })
    .await;
    match res {
        Ok(Ok(view)) => ok_json(view),
        Ok(Err(err)) => core_err_to_response(err),
        Err(e) => core_err_to_response(CoreError::new(
            ErrorCode::IntegrityError,
            format!("plugin options writer join error: {e}"),
            "Retry updating plugin options",
        )),
    }
}

#[derive(Default, Deserialize)]
pub(crate) struct UninstallPluginQuery {
    #[serde(default)]
    pub purge_config: bool,
}

/// `DELETE /v1/local/plugins/{id}` — safely uninstall an installed plugin directory inside
/// `<plugins_dir>`, stopping any active worker and optionally purging persisted options & OS secrets.
pub(crate) async fn handle_uninstall_plugin(
    State(state): State<Arc<DaemonState>>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<UninstallPluginQuery>,
) -> Response {
    let host = state.plugin_host.clone();
    let data_dir = host
        .data_dir()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| state.store.lock().unwrap().data_dir().to_path_buf());
    let purge = query.purge_config;
    let res =
        tokio::task::spawn_blocking(move || host.uninstall_installed_plugin(&id, &data_dir, purge)).await;
    match res {
        Ok(Ok(report)) => ok_json(report),
        Ok(Err(err)) => core_err_to_response(err),
        Err(e) => core_err_to_response(CoreError::new(
            ErrorCode::IntegrityError,
            format!("plugin uninstall worker join error: {e}"),
            "Retry uninstalling plugin",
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
/// Strictly refuses `is_locked == true` blocks with `423 BLOCK_LOCKED` before any WASM instantiation
/// or OS subprocess spawn (`0` child spawns!).
/// Mutating results (`replace_content` / `insert_block`) write via single-writer `LocalStore`
/// with forced `actor = "plugin:<id>"` and broadcast live WS + `LocalIpc` `block.saved` frames.
pub(crate) async fn handle_invoke_plugin(
    State(state): State<Arc<DaemonState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<InvokePluginBody>,
) -> Response {
    if body.is_locked {
        return core_err_to_response(CoreError::new(
            ErrorCode::BlockLocked,
            "SEC-10 guard: Daemon never executes plugins on locked Tier 2 Vault blocks",
            "Execute Tier 2-capable WASM plugins inside the dedicated mynote-desktop wasmi worker thread via GET /v1/local/plugins/:id/module.wasm",
        ));
    }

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
                "Execute Tier 2-capable WASM plugins inside the dedicated mynote-desktop wasmi worker thread via GET /v1/local/plugins/:id/module.wasm",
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
    let mut args_clone = body.args.clone();
    if manifest.id.as_str() == "quick-excerpt" && !args_clone.contains_key("_source_buffer") {
        if let Some(ref bid) = ctx_buffer_id {
            let resolved_name = {
                let store = state.store.lock().unwrap();
                store
                    .list_buffers()
                    .ok()
                    .and_then(|bufs| bufs.into_iter().find(|b| &b.id == bid).map(|b| b.name))
            };
            if let Some(name) = resolved_name {
                args_clone.insert("_source_buffer".to_string(), serde_json::Value::String(name));
            }
        }
    }
    let invoke_res = tokio::task::spawn_blocking(move || {
        let out = host_exec.invoke_installed_plugin(
            &manifest_clone,
            &plugin_dir,
            &InstalledInvokeParams {
                slot: resolved_slot,
                action: &action_clone,
                content: &input_content,
                lang: &input_lang,
                block_id: ctx_block_id.as_deref(),
                buffer_id: ctx_buffer_id.as_deref(),
                is_locked: false,
                requires_clip_read: false,
                requires_clip_write: false,
                event: None,
                caller_args: &args_clone,
            },
        );
        #[cfg(test)]
        if let Some(ref bid) = ctx_block_id {
            tests::run_mid_invoke_hook(bid);
        }
        out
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
        &manifest,
        block_ctx.as_ref(),
        &body.expected_heads,
        &forced_actor,
        &outcome.result,
    );

    match mutation_res {
        Ok(Some((receipt, updated_blk, created_new_buf))) => {
            if created_new_buf {
                state.broadcast_buffers_snapshot(Vec::new());
            }
            state.broadcast_block_upserted_with_actor(&updated_blk.id, Some(&forced_actor));
            state.sync_notify.notify_one();
            let mut resp = serde_json::json!({
                "plugin_id": manifest.id,
                "slot": resolved_slot,
                "action": resolved_action,
                "actor": forced_actor,
                "result": outcome.result,
                "receipt": receipt,
                "block": updated_blk,
            });
            if let Some(pid) = outcome.exec_pid {
                resp["exec_pid"] = serde_json::json!(pid);
            }
            if let Some(reused) = outcome.reused_worker {
                resp["reused_worker"] = serde_json::json!(reused);
            }
            ok_json(resp)
        }
        Ok(None) => {
            let mut resp = serde_json::json!({
                "plugin_id": manifest.id,
                "slot": resolved_slot,
                "action": resolved_action,
                "actor": forced_actor,
                "result": outcome.result,
                "receipt": serde_json::Value::Null,
            });
            if let Some(pid) = outcome.exec_pid {
                resp["exec_pid"] = serde_json::json!(pid);
            }
            if let Some(reused) = outcome.reused_worker {
                resp["reused_worker"] = serde_json::json!(reused);
            }
            ok_json(resp)
        }
        Err(err) => core_err_to_response(err),
    }
}

pub(crate) fn apply_plugin_result_mutation(
    state: &DaemonState,
    manifest: &PluginManifestV1,
    block_ctx: Option<&mynote_store::BlockDetailDto>,
    expected_heads: &[String],
    forced_actor: &str,
    result: &PluginResult,
) -> Result<Option<(mynote_store::WriteReceipt, mynote_store::BlockDetailDto, bool)>, CoreError> {
    if let PluginRuntime::Exec { ref scopes, .. } = manifest.runtime {
        enforce_exec_output_gates(&manifest.id, scopes, block_ctx.is_some(), result)?;
    }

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
                } else if detail.has_conflict {
                    return Err(CoreError::new(
                        ErrorCode::ConflictPresent,
                        format!(
                            "block '{}' has multiple concurrent versions; pass expected_heads explicitly",
                            detail.id
                        ),
                        "Merge concurrent versions first or pass expected_heads",
                    ));
                } else {
                    detail.head_op_ids.clone()
                };
                let wr = store.update_block(&detail.id, new_content, &heads, false, forced_actor)?;
                if let Some(l) = new_lang
                    .as_ref()
                    .filter(|l| !l.trim().is_empty() && l.as_str() != latest.lang)
                {
                    store.move_block(&detail.id, None, None, None, Some(l), forced_actor)?;
                }
                let updated = store.get_block_for_daemon(&detail.id)?;
                Ok(Some((wr, updated, false)))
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
            let (resolved_buf, created_new) =
                store.resolve_or_create_plugin_buffer(target_buf, forced_actor)?;
            let resolved_buf_id = resolved_buf.to_string();
            let target_after = after_block_id.clone().or_else(|| {
                block_ctx
                    .filter(|d| d.buffer_id == resolved_buf_id)
                    .map(|d| d.id.clone())
            });
            let wr = store.add_block(
                &resolved_buf_id,
                ins_content,
                Some(ins_lang),
                target_after.as_deref(),
                forced_actor,
                None,
            )?;
            let inserted = store.get_block_for_daemon(&wr.block_id)?;
            Ok(Some((wr, inserted, created_new)))
        }
        PluginResult::Noop
        | PluginResult::Toast { .. }
        | PluginResult::Gutter { .. }
        | PluginResult::View { .. } => Ok(None),
    }
}

/// Dispatch one internal `IpcSubscribeEvent` (`block.saved` / `clip.received` / `clip.ephemeral`)
/// to all matching `reactor` plugins (`M5-P4`, `SEC-10` ④):
/// - **Loop guard**: ignores any event whose `actor` starts with `"plugin:"` (zero self-trigger or
///   cross-plugin infinite echo loops);
/// - **Tier 2 guard**: ignores locked blocks (`is_locked == true`, zero plaintext or spawns);
/// - **Rate limit**: enforces per-plugin rolling limit (`PLUGIN_RESOURCE_EXCEEDED`);
/// - **Attribution**: stamps `actor = "plugin:<id>"` on every block write or insert.
pub(crate) fn run_reactor_event_sync(state: &DaemonState, ev: &IpcSubscribeEvent) {
    if ev.actor.trim().starts_with("plugin:") {
        return;
    }

    let event_kind = match &ev.kind {
        IpcEventPayload::BlockSaved(b) => {
            if b.is_locked {
                return;
            }
            ReactorEventKind::BlockSaved
        }
        IpcEventPayload::ClipReceived(_) => ReactorEventKind::ClipReceived,
        IpcEventPayload::ClipEphemeral(_) => ReactorEventKind::ClipEphemeral,
    };

    let reactors = state.plugin_host.discover_reactor_plugins_for_event(event_kind);
    if reactors.is_empty() {
        return;
    }

    let Ok(event_json) = serde_json::to_value(ev) else {
        return;
    };
    let empty_args = BTreeMap::new();

    for (manifest, plugin_dir, action_ids) in reactors {
        for action_id in action_ids {
            let (block_ctx, content, lang, requires_clip_read) = match &ev.kind {
                IpcEventPayload::BlockSaved(b) => {
                    let fetched = state.store.lock().unwrap().get_block(&b.block_id);
                    let Ok(detail) = fetched else {
                        continue;
                    };
                    if detail.is_locked {
                        continue;
                    }
                    let body_str = detail
                        .content
                        .clone()
                        .or_else(|| b.content.clone())
                        .unwrap_or_default();
                    let blk_lang = detail.lang.clone();
                    (Some(detail), body_str, blk_lang, false)
                }
                IpcEventPayload::ClipReceived(c) => (
                    None,
                    c.text_preview.clone().unwrap_or_default(),
                    "text".to_string(),
                    true,
                ),
                IpcEventPayload::ClipEphemeral(c) => (None, c.text.clone(), "text".to_string(), true),
            };

            let ctx_block_id = block_ctx.as_ref().map(|d| d.id.as_str());
            let ctx_buffer_id = block_ctx.as_ref().map(|d| d.buffer_id.as_str());

            if let Err(err) = state.plugin_host.reserve_reactor_slot(&manifest.id) {
                state.plugin_host.record_reactor_error(&manifest.id, &err);
                break;
            }

            let outcome = match state.plugin_host.invoke_installed_plugin_prechecked(
                &manifest,
                &plugin_dir,
                &InstalledInvokeParams {
                    slot: PluginSlot::Reactor,
                    action: &action_id,
                    content: &content,
                    lang: &lang,
                    block_id: ctx_block_id,
                    buffer_id: ctx_buffer_id,
                    is_locked: false,
                    requires_clip_read,
                    requires_clip_write: false,
                    event: Some(&event_json),
                    caller_args: &empty_args,
                },
            ) {
                Ok(out) => out,
                Err(err) => {
                    state.plugin_host.record_reactor_error(&manifest.id, &err);
                    state.plugin_host.record_reactor_invocation_done(&manifest.id);
                    break;
                }
            };

            let forced_actor = manifest.actor_tag();
            let expected_heads: Vec<String> = block_ctx
                .as_ref()
                .map(|d| d.head_op_ids.clone())
                .unwrap_or_default();

            match apply_plugin_result_mutation(
                state,
                &manifest,
                block_ctx.as_ref(),
                &expected_heads,
                &forced_actor,
                &outcome.result,
            ) {
                Ok(Some((_wr, updated_blk, created_new_buf))) => {
                    if created_new_buf {
                        state.broadcast_buffers_snapshot(Vec::new());
                    }
                    state.broadcast_block_upserted_with_actor(&updated_blk.id, Some(&forced_actor));
                    state.sync_notify.notify_one();
                }
                Ok(None) => {}
                Err(err) => {
                    state.plugin_host.record_reactor_error(&manifest.id, &err);
                }
            }
            state.plugin_host.record_reactor_invocation_done(&manifest.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::daemon::{start_daemon_with_plugins_dir, DaemonConfig};
    use crate::local_ipc::{try_send_ipc, ApplyMeta, ApplyRequest, LocalIpcRequest};
    use serde_json::Value;
    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{mpsc, Mutex, OnceLock};
    use std::time::Duration;

    type MidInvokeHook = Box<dyn FnOnce() + Send>;

    static MID_INVOKE_HOOKS: OnceLock<Mutex<HashMap<String, MidInvokeHook>>> = OnceLock::new();
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    fn hooks_map() -> &'static Mutex<HashMap<String, MidInvokeHook>> {
        MID_INVOKE_HOOKS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    pub(super) fn run_mid_invoke_hook(block_id: &str) {
        let hook = hooks_map().lock().unwrap().remove(block_id);
        if let Some(cb) = hook {
            cb();
        }
    }

    fn register_mid_invoke_barrier(block_id: &str) -> (mpsc::Receiver<()>, mpsc::SyncSender<()>) {
        let (entered_tx, entered_rx) = mpsc::sync_channel(1);
        let (resume_tx, resume_rx) = mpsc::sync_channel(1);
        hooks_map().lock().unwrap().insert(
            block_id.to_string(),
            Box::new(move || {
                let _ = entered_tx.send(());
                let _ = resume_rx.recv_timeout(Duration::from_secs(5));
            }),
        );
        (entered_rx, resume_tx)
    }

    fn install_json_inspect(plugins_dir: &Path) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let src = root.join("plugins").join("json-inspect");
        let dst = plugins_dir.join("json-inspect");
        fs::create_dir_all(&dst).unwrap();
        for entry in fs::read_dir(&src).unwrap() {
            let entry = entry.unwrap();
            let p = entry.path();
            if p.is_file() {
                fs::copy(&p, dst.join(entry.file_name())).unwrap();
            }
        }
    }

    #[tokio::test]
    async fn invoke_plugin_without_expected_heads_rejects_concurrent_updates_with_409() {
        let seq = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("mn-dp-race-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let data_dir = dir.join("data");
        let plugins_dir = dir.join("plugins");
        install_json_inspect(&plugins_dir);

        let daemon = start_daemon_with_plugins_dir(
            DaemonConfig {
                data_dir: data_dir.clone(),
                port: 0,
                enable_cloud_sync: false,
            },
            plugins_dir,
        )
        .await
        .unwrap();

        let port = daemon.port;
        let base = format!("http://127.0.0.1:{port}");
        let host_hdr = format!("localhost:{port}");
        let origin_hdr = format!("http://localhost:{port}");
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .no_proxy()
            .build()
            .unwrap();

        let ticket_url = daemon.state.issue_open_ticket().unwrap();
        let ticket_qs = ticket_url.split('?').nth(1).unwrap();
        let ex_resp = client
            .get(format!("{base}/v1/local/auth/exchange?{ticket_qs}"))
            .header("Host", &host_hdr)
            .send()
            .await
            .unwrap();
        assert_eq!(ex_resp.status().as_u16(), 303);
        let session_cookie = ex_resp
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        let (blk_id, op_1) = {
            let mut store = daemon.state.store.lock().unwrap();
            let wr = store
                .add_block("scratch", r#"{"b":1,"a":2}"#, Some("json"), None, "human", None)
                .unwrap();
            (wr.block_id, wr.op_id)
        };

        // 1. Concurrent `PATCH /v1/local/blocks/:id` while plugin executes without `expected_heads`
        let (entered_rx1, resume_tx1) = register_mid_invoke_barrier(&blk_id);
        let invoke_client1 = client.clone();
        let invoke_url1 = format!("{base}/v1/local/plugins/json-inspect/invoke");
        let host1 = host_hdr.clone();
        let origin1 = origin_hdr.clone();
        let cookie1 = session_cookie.clone();
        let bid1 = blk_id.clone();
        let invoke_task1 = tokio::spawn(async move {
            invoke_client1
                .post(invoke_url1)
                .header("Host", host1)
                .header("Origin", origin1)
                .header("Cookie", cookie1)
                .json(&serde_json::json!({
                    "slot": "command",
                    "action_or_command_id": "canonical-json",
                    "block_id": bid1,
                }))
                .send()
                .await
                .unwrap()
        });

        tokio::task::spawn_blocking(move || {
            entered_rx1
                .recv_timeout(Duration::from_secs(5))
                .expect("plugin should reach mid-invoke barrier after snapshotting op_1");
        })
        .await
        .unwrap();

        let patch_resp = client
            .patch(format!("{base}/v1/local/blocks/{blk_id}"))
            .header("Host", &host_hdr)
            .header("Origin", &origin_hdr)
            .header("Cookie", &session_cookie)
            .json(&serde_json::json!({
                "expected_heads": [op_1],
                "content": r#"{"concurrent":"patch_edit"}"#,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(patch_resp.status().as_u16(), 200);
        let patch_json: Value = patch_resp.json().await.unwrap();
        let op_2 = patch_json["data"]["head_op_ids"][0].as_str().unwrap().to_string();
        assert_ne!(op_2, op_1);

        resume_tx1.send(()).unwrap();
        let inv_resp1 = invoke_task1.await.unwrap();
        assert_eq!(inv_resp1.status().as_u16(), 409);
        let inv_json1: Value = inv_resp1.json().await.unwrap();
        assert_eq!(inv_json1["error"]["code"], "HEAD_MISMATCH");
        assert_eq!(
            inv_json1["error"]["details"]["expected_heads"],
            serde_json::json!([op_1])
        );
        assert_eq!(
            inv_json1["error"]["details"]["actual_heads"],
            serde_json::json!([op_2])
        );

        let after_patch: Value = client
            .get(format!("{base}/v1/local/blocks/{blk_id}"))
            .header("Host", &host_hdr)
            .header("Cookie", &session_cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(after_patch["data"]["content"], r#"{"concurrent":"patch_edit"}"#);
        assert_eq!(after_patch["data"]["head_op_ids"], serde_json::json!([op_2]));
        assert_eq!(after_patch["data"]["has_conflict"], false);
        assert_eq!(after_patch["data"]["versions"][0]["actor"], "human");

        // 2. Concurrent CLI `LocalIpc` `UpdateBlock` while plugin executes without `expected_heads`
        let (entered_rx2, resume_tx2) = register_mid_invoke_barrier(&blk_id);
        let invoke_client2 = client.clone();
        let invoke_url2 = format!("{base}/v1/local/plugins/json-inspect/invoke");
        let host2 = host_hdr.clone();
        let origin2 = origin_hdr.clone();
        let cookie2 = session_cookie.clone();
        let bid2 = blk_id.clone();
        let invoke_task2 = tokio::spawn(async move {
            invoke_client2
                .post(invoke_url2)
                .header("Host", host2)
                .header("Origin", origin2)
                .header("Cookie", cookie2)
                .json(&serde_json::json!({
                    "slot": "command",
                    "action_or_command_id": "canonical-json",
                    "block_id": bid2,
                }))
                .send()
                .await
                .unwrap()
        });

        tokio::task::spawn_blocking(move || {
            entered_rx2
                .recv_timeout(Duration::from_secs(5))
                .expect("plugin should reach mid-invoke barrier after snapshotting op_2");
        })
        .await
        .unwrap();

        let ipc_dir = data_dir.clone();
        let ipc_bid = blk_id.clone();
        let ipc_op2 = op_2.clone();
        let op_3 = tokio::task::spawn_blocking(move || {
            let resp = try_send_ipc(
                &ipc_dir,
                &LocalIpcRequest::Apply {
                    meta: ApplyMeta {
                        actor: "cli-user".to_string(),
                        idempotency_key: None,
                        allow_empty: false,
                        force: false,
                    },
                    request: ApplyRequest::UpdateBlock {
                        id: ipc_bid,
                        content: r#"{"z_ipc":9,"a_ipc":1}"#.to_string(),
                        expected_heads: vec![ipc_op2],
                        lang: None,
                    },
                },
                Duration::from_secs(5),
            )
            .unwrap()
            .expect("daemon IPC socket must accept Apply");
            assert!(resp.ok, "IPC UpdateBlock failed: {:?}", resp.error);
            resp.data.unwrap()["op_id"].as_str().unwrap().to_string()
        })
        .await
        .unwrap();
        assert_ne!(op_3, op_2);

        resume_tx2.send(()).unwrap();
        let inv_resp2 = invoke_task2.await.unwrap();
        assert_eq!(inv_resp2.status().as_u16(), 409);
        let inv_json2: Value = inv_resp2.json().await.unwrap();
        assert_eq!(inv_json2["error"]["code"], "HEAD_MISMATCH");
        assert_eq!(
            inv_json2["error"]["details"]["expected_heads"],
            serde_json::json!([op_2])
        );
        assert_eq!(
            inv_json2["error"]["details"]["actual_heads"],
            serde_json::json!([op_3])
        );

        let after_ipc: Value = client
            .get(format!("{base}/v1/local/blocks/{blk_id}"))
            .header("Host", &host_hdr)
            .header("Cookie", &session_cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(after_ipc["data"]["content"], r#"{"z_ipc":9,"a_ipc":1}"#);
        assert_eq!(after_ipc["data"]["head_op_ids"], serde_json::json!([op_3]));
        assert_eq!(after_ipc["data"]["versions"][0]["actor"], "cli-user");

        // 3. Uncontested invocation without `expected_heads` still succeeds cleanly
        let ok_resp = client
            .post(format!("{base}/v1/local/plugins/json-inspect/invoke"))
            .header("Host", &host_hdr)
            .header("Origin", &origin_hdr)
            .header("Cookie", &session_cookie)
            .json(&serde_json::json!({
                "slot": "command",
                "action_or_command_id": "canonical-json",
                "block_id": blk_id,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_resp.status().as_u16(), 200);
        let ok_json_val: Value = ok_resp.json().await.unwrap();
        assert_eq!(ok_json_val["data"]["actor"], "plugin:json-inspect");
        assert_eq!(
            ok_json_val["data"]["block"]["content"],
            "{\n  \"a_ipc\": 1,\n  \"z_ipc\": 9\n}"
        );

        daemon.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn restart_daemon_under_concurrent_subprocess_spawns_releases_daemon_lock_immediately() {
        use crate::clipboard::InMemoryClipboard;
        use crate::daemon::start_daemon_with_clipboard;
        use std::process::{Command, Stdio};
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;

        let seq = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("mn-dp-lockrace-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let data_dir = dir.join("data");
        let probe_exe = std::env::current_exe().expect("resolve current test binary");

        let stop = Arc::new(AtomicBool::new(false));
        let mut spawners = Vec::new();
        for _ in 0..4 {
            let stop_flag = stop.clone();
            let exe = probe_exe.clone();
            spawners.push(std::thread::spawn(move || {
                while !stop_flag.load(Ordering::Relaxed) {
                    let mut cmd = Command::new(&exe);
                    cmd.arg("--help")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null());
                    #[cfg(unix)]
                    {
                        use std::os::unix::process::CommandExt;
                        cmd.process_group(0);
                    }
                    if let Ok(mut child) = cmd.spawn() {
                        let _ = child.wait();
                    }
                }
            }));
        }

        let mut restart_err = None;
        for round in 0..25 {
            match start_daemon_with_clipboard(
                DaemonConfig {
                    data_dir: data_dir.clone(),
                    port: 0,
                    enable_cloud_sync: false,
                },
                Arc::new(InMemoryClipboard::new()),
            )
            .await
            {
                Ok(daemon) => daemon.shutdown(),
                Err(err) => {
                    restart_err = Some((round, err));
                    break;
                }
            }
        }

        stop.store(true, Ordering::Relaxed);
        for handle in spawners {
            let _ = handle.join();
        }
        let _ = fs::remove_dir_all(&dir);

        if let Some((round, err)) = restart_err {
            panic!("daemon restart failed on round {round}: {err:?}");
        }
    }
}
