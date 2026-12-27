//! E2EE multi-device sync driver for `key_material(kind = 'share_config')` (`MNSC` v1).
//!
//! Security & concurrency invariants:
//! - Never holds `std::sync::Mutex<LocalStore>` across `.await` points.
//! - Older relays that ignore `share_config` never fail note sync; dirty flag stays set for retry.
//! - Read-only devices (`read`, `read+clip`) skip `share_config` sync entirely.
//! - Retries on both `CAS_MISMATCH` and concurrent `INTEGRITY_ERROR` ("conflicting share_config").

use crate::sync_client::RelayClient;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use mynote_core::error::{CoreError, ErrorCode};
use mynote_store::LocalStore;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_SYNC_ATTEMPTS: usize = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShareConfigSyncReport {
    pub applied_changes: bool,
    pub pushed: bool,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn is_retryable_share_sync_conflict(err: &CoreError) -> bool {
    err.code() == ErrorCode::CasMismatch
        || (err.code() == ErrorCode::IntegrityError && err.message().contains("conflicting share_config"))
}

pub async fn fetch_remote_share_config(client: &RelayClient) -> Result<Option<(i64, Vec<u8>)>, CoreError> {
    let res = client
        .add_headers(client.http.get(client.endpoint("/v1/keys")))
        .send()
        .await
        .map_err(|e| {
            CoreError::new(
                ErrorCode::SyncOffline,
                format!("GET /v1/keys (share_config) failed: {e}"),
                "Retry online",
            )
        })?;
    let val = crate::sync_client::parse_relay_json_with_hints(res, Some(&client.recorded_hints)).await?;
    let Some(o) = val["key_material"]["share_config"].as_object() else {
        return Ok(None);
    };
    let gen = o.get("gen").and_then(|v| v.as_i64()).ok_or_else(|| {
        CoreError::new(
            ErrorCode::IntegrityError,
            "remote share_config missing valid 'gen'",
            "Check relay key_material",
        )
    })?;
    let blob_s = o.get("blob_b64").and_then(|v| v.as_str()).ok_or_else(|| {
        CoreError::new(
            ErrorCode::IntegrityError,
            "remote share_config missing 'blob_b64'",
            "Check relay key_material",
        )
    })?;
    let blob = B64.decode(blob_s).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("bad share_config blob_b64: {e}"),
            "Check relay key_material",
        )
    })?;
    Ok(Some((gen, blob)))
}

/// Upload `key_material.share_config` (`POST /v1/keys`).
/// Returns `Ok(Some(acked_gen))` when the relay persisted it, or `Ok(None)` when running against
/// an older relay that ignored the unknown `share_config` field.
pub async fn push_share_config_material(
    client: &RelayClient,
    gen: i64,
    blob: &[u8],
) -> Result<Option<i64>, CoreError> {
    let body = serde_json::json!({
        "key_records": [],
        "key_material": {
            "share_config": {
                "gen": gen,
                "blob_b64": B64.encode(blob),
            }
        }
    });
    let res = client
        .add_headers(client.http.post(client.endpoint("/v1/keys")).json(&body))
        .send()
        .await
        .map_err(|e| {
            CoreError::new(
                ErrorCode::SyncOffline,
                format!("POST /v1/keys (share_config) failed: {e}"),
                "Retry online",
            )
        })?;
    let val = crate::sync_client::parse_relay_json_with_hints(res, Some(&client.recorded_hints)).await?;
    Ok(val["key_material_gens"]["share_config"].as_i64())
}

/// Serialized `share_config` sync for Daemon async callers (holds async lock across fetch-merge-push).
pub async fn sync_share_config_serialized(
    lock: &tokio::sync::Mutex<()>,
    client: &RelayClient,
    store_mutex: &Mutex<LocalStore>,
    read_only: bool,
) -> Result<ShareConfigSyncReport, CoreError> {
    if read_only {
        return Ok(ShareConfigSyncReport::default());
    }
    let _guard = lock.lock().await;
    sync_share_config_with_mutex(client, store_mutex, false).await
}

/// Best-effort wrapper for daemon call sites: logs sync errors instead of swallowing silently.
pub async fn sync_share_config_best_effort(
    lock: &tokio::sync::Mutex<()>,
    client: &RelayClient,
    store_mutex: &Mutex<LocalStore>,
    read_only: bool,
) -> bool {
    match sync_share_config_serialized(lock, client, store_mutex, read_only).await {
        Ok(sr) => sr.applied_changes,
        Err(e) => {
            eprintln!("[mynote] share_config sync failed: {e}");
            false
        }
    }
}

/// Mutex-safe `share_config` sync for Daemon async handlers (never holds mutex across `.await`).
pub async fn sync_share_config_with_mutex(
    client: &RelayClient,
    store_mutex: &Mutex<LocalStore>,
    read_only: bool,
) -> Result<ShareConfigSyncReport, CoreError> {
    if read_only {
        return Ok(ShareConfigSyncReport::default());
    }
    for attempt in 0..MAX_SYNC_ATTEMPTS {
        let remote = fetch_remote_share_config(client).await?;
        let action = {
            let store = store_mutex.lock().unwrap();
            plan_and_apply_local(&store, remote)?
        };
        match action {
            SyncAction::Done(report) => return Ok(report),
            SyncAction::Push {
                next_gen,
                blob,
                applied_changes,
            } => match push_share_config_material(client, next_gen, &blob).await {
                Ok(Some(acked_gen)) => {
                    let store = store_mutex.lock().unwrap();
                    store.upsert_share_config_material(acked_gen, &blob, now_ms())?;
                    store.set_share_config_dirty(false)?;
                    store.set_share_ledger_sync_seeded(true)?;
                    return Ok(ShareConfigSyncReport {
                        applied_changes,
                        pushed: true,
                    });
                }
                Ok(None) => {
                    return Ok(ShareConfigSyncReport {
                        applied_changes,
                        pushed: false,
                    });
                }
                Err(e) if is_retryable_share_sync_conflict(&e) && attempt + 1 < MAX_SYNC_ATTEMPTS => continue,
                Err(e) => return Err(e),
            },
        }
    }
    Ok(ShareConfigSyncReport::default())
}

/// Direct `share_config` sync for synchronous CLI commands (`mynote sync`, `mynote space join`).
pub async fn sync_share_config_with_relay(
    client: &RelayClient,
    store: &mut LocalStore,
    read_only: bool,
) -> Result<ShareConfigSyncReport, CoreError> {
    if read_only {
        return Ok(ShareConfigSyncReport::default());
    }
    for attempt in 0..MAX_SYNC_ATTEMPTS {
        let remote = fetch_remote_share_config(client).await?;
        match plan_and_apply_local(store, remote)? {
            SyncAction::Done(report) => return Ok(report),
            SyncAction::Push {
                next_gen,
                blob,
                applied_changes,
            } => match push_share_config_material(client, next_gen, &blob).await {
                Ok(Some(acked_gen)) => {
                    store.upsert_share_config_material(acked_gen, &blob, now_ms())?;
                    store.set_share_config_dirty(false)?;
                    store.set_share_ledger_sync_seeded(true)?;
                    return Ok(ShareConfigSyncReport {
                        applied_changes,
                        pushed: true,
                    });
                }
                Ok(None) => {
                    return Ok(ShareConfigSyncReport {
                        applied_changes,
                        pushed: false,
                    });
                }
                Err(e) if is_retryable_share_sync_conflict(&e) && attempt + 1 < MAX_SYNC_ATTEMPTS => continue,
                Err(e) => return Err(e),
            },
        }
    }
    Ok(ShareConfigSyncReport::default())
}

enum SyncAction {
    Done(ShareConfigSyncReport),
    Push {
        next_gen: i64,
        blob: Vec<u8>,
        applied_changes: bool,
    },
}

fn plan_and_apply_local(store: &LocalStore, remote: Option<(i64, Vec<u8>)>) -> Result<SyncAction, CoreError> {
    let local_gen = store.get_share_config_material()?.map(|(g, _)| g).unwrap_or(0);
    let local_dirty = store.share_config_dirty();
    let has_local_targets = !store.list_share_driver_profiles()?.is_empty();
    let has_tombstones = !store.load_share_target_tombstones().is_empty();
    let has_local_shares = !store.list_all_block_shares()?.is_empty();
    let has_share_tombstones = !store.load_share_record_tombstones().is_empty();
    let needs_seed = !store.share_ledger_sync_seeded() && (has_local_shares || has_share_tombstones);

    match remote {
        Some((r_gen, r_blob)) => {
            if r_gen > local_gen || local_dirty || needs_seed {
                let outcome = store.merge_and_apply_remote_share_state(&r_blob)?;
                if outcome.needs_push_merged {
                    let next_gen = r_gen.max(local_gen) + 1;
                    let blob = store.seal_share_state_material_local(&outcome.merged, next_gen)?;
                    Ok(SyncAction::Push {
                        next_gen,
                        blob,
                        applied_changes: outcome.applied_changes,
                    })
                } else {
                    store.upsert_share_config_material(r_gen, &r_blob, now_ms())?;
                    store.set_share_config_dirty(false)?;
                    store.set_share_ledger_sync_seeded(true)?;
                    Ok(SyncAction::Done(ShareConfigSyncReport {
                        applied_changes: outcome.applied_changes,
                        pushed: false,
                    }))
                }
            } else {
                if !store.share_ledger_sync_seeded() {
                    store.set_share_ledger_sync_seeded(true)?;
                }
                Ok(SyncAction::Done(ShareConfigSyncReport::default()))
            }
        }
        None => {
            if local_dirty
                || needs_seed
                || (local_gen == 0
                    && (has_local_targets || has_tombstones || has_local_shares || has_share_tombstones))
            {
                let pt = store.export_local_share_state_plaintext()?;
                let next_gen = local_gen.max(0) + 1;
                let blob = store.seal_share_state_material_local(&pt, next_gen)?;
                Ok(SyncAction::Push {
                    next_gen,
                    blob,
                    applied_changes: false,
                })
            } else {
                Ok(SyncAction::Done(ShareConfigSyncReport::default()))
            }
        }
    }
}
