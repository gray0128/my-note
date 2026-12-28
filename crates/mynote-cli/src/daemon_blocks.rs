//! Block mutation HTTP handler extracted from `daemon.rs` to stay under the ARCH-16 LOC ceiling.

use super::{core_err_to_response, decode_b64_arg, ok_json, resolve_ui_actor, DaemonState, Tier2OpInput};
use axum::extract::{Path as AxumPath, State};
use axum::response::Response;
use axum::Json;
use mynote_core::error::{CoreError, ErrorCode};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
pub(super) struct PatchBlockBody {
    expected_heads: Option<Vec<String>>,
    content: Option<String>,
    // Tier 2 fields (WasmVaultSession encrypted)
    op_id: Option<String>,
    key_id: Option<String>,
    mnb1_b64: Option<String>,
    mnw1_b64: Option<String>,
    public_hint: Option<String>,
    lang: Option<String>,
    after_id: Option<String>,
    before_id: Option<String>,
    buffer_id: Option<String>,
    actor: Option<String>,
    #[serde(default)]
    fast_sync: bool,
}

pub(super) async fn handle_patch_block(
    State(state): State<Arc<DaemonState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<PatchBlockBody>,
) -> Response {
    let actor = match resolve_ui_actor(body.actor.as_deref()) {
        Ok(a) => a.to_string(),
        Err(e) => return core_err_to_response(e),
    };
    let res = {
        let mut store = state.store.lock().unwrap();
        let prev_buffer_id = if body.buffer_id.is_some() {
            store.get_block_for_daemon(&id).ok().map(|b| b.buffer_id)
        } else {
            None
        };
        let mut op_res: Result<(), CoreError> = Ok(());
        if let Some(mnb1_b64) = &body.mnb1_b64 {
            let heads = match &body.expected_heads {
                Some(h) if !h.is_empty() => h,
                _ => {
                    return core_err_to_response(CoreError::new(
                        ErrorCode::InvalidArgument,
                        "expected_heads is required when updating Tier 2 block content",
                        "Pass all current head_op_ids in expected_heads",
                    ));
                }
            };
            op_res = (|| -> Result<(), CoreError> {
                let op_id = body.op_id.as_deref().ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::InvalidArgument,
                        "op_id is required for Tier 2 update",
                        "Use WasmVaultSession.encryptUpdate",
                    )
                })?;
                let key_id = body.key_id.as_deref().ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::InvalidArgument,
                        "key_id is required for Tier 2 update",
                        "Use WasmVaultSession.encryptUpdate",
                    )
                })?;
                let mnb1 = decode_b64_arg("mnb1_b64", mnb1_b64)?;
                let mnw1 = body
                    .mnw1_b64
                    .as_deref()
                    .map(|s| decode_b64_arg("mnw1_b64", s))
                    .transpose()?;
                store
                    .update_tier2_block(
                        &id,
                        Tier2OpInput {
                            op_id,
                            key_id,
                            mnb1: &mnb1,
                            mnw1: mnw1.as_deref(),
                        },
                        heads,
                        body.lang.as_deref(),
                        body.public_hint.as_deref().map(Some),
                        &actor,
                    )
                    .map(|_| ())
            })();
        } else if let Some(content) = &body.content {
            let heads = match &body.expected_heads {
                Some(h) if !h.is_empty() => h,
                _ => {
                    return core_err_to_response(CoreError::new(
                        ErrorCode::InvalidArgument,
                        "expected_heads is required when updating block content",
                        "Pass all current head_op_ids in expected_heads",
                    ));
                }
            };
            op_res = store
                .update_block(&id, content, heads, false, "human")
                .map(|_| ());
        }
        if op_res.is_ok()
            && (body.lang.is_some()
                || body.after_id.is_some()
                || body.before_id.is_some()
                || body.buffer_id.is_some())
            && body.mnb1_b64.is_none()
        {
            op_res = store
                .move_block(
                    &id,
                    body.buffer_id.as_deref(),
                    body.after_id.as_deref(),
                    body.before_id.as_deref(),
                    body.lang.as_deref(),
                    &actor,
                )
                .map(|_| ());
        }
        op_res.and_then(|_| {
            let blk = store.get_block_for_daemon(&id)?;
            let moved_buffer = prev_buffer_id
                .as_deref()
                .is_some_and(|prev| prev != blk.buffer_id.as_str());
            Ok((blk, moved_buffer))
        })
    };
    match res {
        Ok((blk, moved_buffer)) => {
            if moved_buffer {
                state.broadcast_buffers_snapshot(Vec::new());
            }
            state.broadcast_block_upserted_with_actor(&blk.id, Some(&actor));
            if body.fast_sync || state.enable_cloud_sync {
                state.sync_notify.notify_one();
            }
            ok_json(blk)
        }
        Err(e) => core_err_to_response(e),
    }
}
