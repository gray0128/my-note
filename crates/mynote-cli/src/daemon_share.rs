//! SEC-05 localhost HTTP routes (`/v1/local/shares*`) and 60s background TTL expiry sweeper.
//!
//! Security boundary (`SEC-03`):
//! - Raw `block_id` compilation/re-sync requests hard-refuse locked Tier 2 blocks (`423 BLOCK_LOCKED`).
//! - Pre-sealed client bundles from `mynote-desktop` transmit only sealed ciphertext envelopes
//!   (never Tier 2 plaintext, never `#k=<master_key>`, never `VKEK`).

use super::*;
use crate::share_drivers::{
    destroy_all_on_cloudflare, fetch_cloudflare_share_info, load_target_config, load_target_token,
    now_epoch_ms, probe_cloudflare_share_health, publish_to_cloudflare, resync_on_cloudflare,
    revoke_on_cloudflare, save_target_token, validate_share_endpoint, RevocationHandle, ShareTargetConfig,
};
use mynote_core::ids::MonotonicUlidGen;
use mynote_core::share::{
    compile_share_bundle, decode_fragment_key_b64u, decode_share_setup_code, encode_share_setup_code,
    format_share_url, strip_url_fragment, CompileShareInput, ShareDriverKind, ShareGatewayUploadBundle,
    ShareLifecycleStatus, ShareProtectionMode, ShareSetupCodeV1, ShareStorageBackend, ShareThemePreset,
    ShareTtlPreset,
};
use mynote_store::{
    normalize_share_profile_id, share_driver_secret_key, share_manage_token_key, share_master_key_secret_key,
    BlockShareRecord, NewBlockShareInput, ShareDriverProfileRecord, ShareListFilter,
    UpdateBlockShareSyncInput,
};
use zeroize::Zeroizing;

pub(super) fn share_routes() -> Router<Arc<DaemonState>> {
    Router::new()
        .route(
            "/v1/local/shares",
            get(handle_list_shares).post(handle_create_share),
        )
        .route("/v1/local/shares/sweep", post(handle_sweep_shares))
        .route("/v1/local/shares/destroy-all", post(handle_destroy_all_shares))
        .route(
            "/v1/local/shares/targets/{profile_id}",
            axum::routing::put(handle_upsert_target).delete(handle_delete_target),
        )
        .route(
            "/v1/local/shares/targets/{profile_id}/test",
            post(handle_test_target),
        )
        .route(
            "/v1/local/shares/targets/{profile_id}/export-code",
            get(handle_export_target_code),
        )
        .route(
            "/v1/local/shares/targets/import-code",
            post(handle_import_target_code),
        )
        .route(
            "/v1/local/shares/{share_id}",
            get(handle_get_share).delete(handle_delete_share_record),
        )
        .route(
            "/v1/local/shares/{share_id}/sync-context",
            get(handle_share_sync_context),
        )
        .route(
            "/v1/local/shares/{share_id}/sync",
            axum::routing::put(handle_sync_share),
        )
        .route("/v1/local/shares/{share_id}/revoke", post(handle_revoke_share))
}

pub(super) fn spawn_share_sweeper(
    state: Arc<DaemonState>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    let _ = sweep_expired_shares_once(&state).await;
                }
                _ = shutdown_rx.changed() => {
                    break;
                }
            }
        }
    });
}

fn spawn_share_config_push(state: Arc<DaemonState>) {
    tokio::spawn(async move {
        let Some(creds) = state.creds_tx.borrow().clone() else {
            return;
        };
        if creds.scope != "read-write" {
            return;
        }
        let Ok(client) = RelayClient::from_credentials(&creds) else {
            return;
        };
        let _ = crate::share_config_sync::sync_share_config_best_effort(
            &state.share_sync_lock,
            &client,
            &state.store,
            false,
        )
        .await;
    });
}

fn emit_shares_changed_and_push(state: &Arc<DaemonState>) {
    state.broadcast_json(serde_json::json!({ "type": "shares_changed" }));
    spawn_share_config_push(Arc::clone(state));
}

fn target_view_json(store: &LocalStore, rec: &ShareDriverProfileRecord) -> serde_json::Value {
    let cfg = load_target_config(rec).unwrap_or_default();
    let has_token = store
        .load_share_secret(&share_driver_secret_key(&rec.profile_id, "api_token"))
        .ok()
        .flatten()
        .is_some();
    serde_json::json!({
        "profile_id": rec.profile_id,
        "driver_kind": rec.driver_kind,
        "label": rec.label,
        "config": cfg,
        "is_default": rec.is_default,
        "updated_at_ms": rec.updated_at_ms,
        "has_publish_token": has_token,
    })
}

fn resolve_target(
    store: &LocalStore,
    requested_id: Option<&str>,
) -> Result<ShareDriverProfileRecord, CoreError> {
    let profiles = store.list_share_driver_profiles()?;
    if let Some(pid) = requested_id.map(str::trim).filter(|s| !s.is_empty()) {
        return profiles.into_iter().find(|p| p.profile_id == pid).ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("Cloudflare Share target '{pid}' not found"),
                "Configure a Cloudflare Share target first in Shares Manager or 'mynote share target set'",
            )
        });
    }
    profiles
        .iter()
        .find(|p| p.is_default)
        .cloned()
        .or_else(|| profiles.into_iter().next())
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                "no Cloudflare Share target configured",
                "Add your cloud-share Worker endpoint and publish token in Shares Manager or 'mynote share target set'",
            )
        })
}

fn next_share_id(now_ms: i64) -> Result<String, CoreError> {
    let mut rand_80 = [0u8; 10];
    getrandom::fill(&mut rand_80)
        .map_err(|e| CoreError::new(ErrorCode::IntegrityError, format!("CSPRNG failed: {e}"), "Retry"))?;
    let mut g = MonotonicUlidGen::default();
    Ok(g.next(now_ms.max(0) as u64, rand_80).to_string())
}

type DueShareRevocation = (
    BlockShareRecord,
    Option<Zeroizing<String>>,
    Option<Zeroizing<String>>,
);
type TargetWithToken = (ShareDriverProfileRecord, Option<Zeroizing<String>>);

async fn sweep_expired_shares_once(state: &Arc<DaemonState>) -> serde_json::Value {
    let now = now_epoch_ms();
    let due: Vec<DueShareRevocation> = {
        let store = state.store.lock().unwrap();
        store
            .due_expired_shares_for_sweep(now)
            .unwrap_or_default()
            .into_iter()
            .map(|r| {
                let ptok = load_target_token(&store, &r.profile_id).ok().flatten();
                let mtok = store
                    .load_share_secret(&share_manage_token_key(&r.share_id))
                    .ok()
                    .flatten();
                (r, ptok, mtok)
            })
            .collect()
    };
    let mut swept = 0usize;
    let mut failed = 0usize;
    for (rec, ptok, mtok) in due {
        let is_expiry = rec.status == ShareLifecycleStatus::Active;
        let Ok(handle) = serde_json::from_str::<RevocationHandle>(&rec.revocation_json) else {
            let store = state.store.lock().unwrap();
            let _ = store.mark_share_revoking_error(&rec.share_id, "corrupt revocation handle");
            failed += 1;
            continue;
        };
        match revoke_on_cloudflare(
            &handle,
            ptok.as_deref().map(String::as_str),
            mtok.as_deref().map(String::as_str),
        )
        .await
        {
            Ok(()) => {
                let store = state.store.lock().unwrap();
                if is_expiry {
                    let _ = store.mark_share_expired(&rec.share_id, now);
                } else {
                    let _ = store.mark_share_revoked(&rec.share_id, now);
                }
                swept += 1;
            }
            Err(e) => {
                let store = state.store.lock().unwrap();
                let _ = store.mark_share_revoking_error(&rec.share_id, e.message());
                failed += 1;
            }
        }
    }
    if swept > 0 {
        let _ = state
            .store
            .lock()
            .unwrap()
            .mark_share_ledger_locally_mutated(None);
        emit_shares_changed_and_push(state);
    }
    serde_json::json!({ "swept": swept, "failed": failed })
}

#[derive(Deserialize)]
struct ListSharesQuery {
    block_id: Option<String>,
    status: Option<String>,
    limit: Option<usize>,
    #[serde(default)]
    sync: bool,
}

async fn handle_list_shares(
    State(state): State<Arc<DaemonState>>,
    Query(q): Query<ListSharesQuery>,
) -> Response {
    let status = match q.status.as_deref() {
        Some(s) if !s.trim().is_empty() => match ShareLifecycleStatus::parse(s.trim()) {
            Ok(v) => Some(v),
            Err(e) => return core_err_to_response(e),
        },
        _ => None,
    };
    if q.sync {
        let creds_opt = state.creds_tx.borrow().clone();
        if let Some(creds) = creds_opt.filter(|c| c.scope == "read-write") {
            if let Ok(client) = RelayClient::from_credentials(&creds) {
                let _ = crate::share_config_sync::sync_share_config_best_effort(
                    &state.share_sync_lock,
                    &client,
                    &state.store,
                    false,
                )
                .await;
            }
        }
    }
    let store = state.store.lock().unwrap();
    let shares = match store.list_block_shares(&ShareListFilter {
        block_id: q.block_id,
        status,
        limit: q.limit,
    }) {
        Ok(s) => s,
        Err(e) => return core_err_to_response(e),
    };
    let active_counts_by_block = store.active_share_counts_by_block().unwrap_or_default();
    let targets = store.list_share_driver_profiles().unwrap_or_default();
    let target_views: Vec<_> = targets.iter().map(|t| target_view_json(&store, t)).collect();
    let sync_enabled = store.get_local_meta("sync_url").is_some();
    ok_json(serde_json::json!({
        "shares": shares,
        "targets": target_views,
        "active_counts_by_block": active_counts_by_block,
        "sync_enabled": sync_enabled,
    }))
}

#[derive(Deserialize)]
struct CreateShareBody {
    block_id: String,
    #[serde(default)]
    buffer_id: Option<String>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    title_preview: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    ttl: Option<String>,
    #[serde(default)]
    expires_at_ms: Option<i64>,
    #[serde(default)]
    max_views: Option<u32>,
    #[serde(default)]
    target_profile_id: Option<String>,
    #[serde(default)]
    storage_backend: Option<String>,
    #[serde(default)]
    theme: Option<String>,
    // Pre-sealed client bundle (used by mynote-desktop so Tier 2 plaintext never enters Daemon!)
    #[serde(default)]
    share_id: Option<String>,
    #[serde(default)]
    gateway_bundle: Option<ShareGatewayUploadBundle>,
    #[serde(default)]
    content_sha256: Option<String>,
    /// Optional non-Tier-2 or sync master key persisted strictly in OS Keyring (never SQLite!).
    #[serde(default)]
    master_key_b64u: Option<String>,
}

async fn handle_create_share(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<CreateShareBody>,
) -> Response {
    let mode = match body.mode.as_deref().map(ShareProtectionMode::parse).transpose() {
        Ok(m) => m.unwrap_or(ShareProtectionMode::SecretLink),
        Err(e) => return core_err_to_response(e),
    };
    let ttl_preset = match body.ttl.as_deref().map(ShareTtlPreset::parse).transpose() {
        Ok(t) => t.unwrap_or(ShareTtlPreset::SevenDays),
        Err(e) => return core_err_to_response(e),
    };
    let theme = match body.theme.as_deref().map(ShareThemePreset::parse).transpose() {
        Ok(t) => t.unwrap_or(ShareThemePreset::Auto),
        Err(e) => return core_err_to_response(e),
    };
    let requested_storage = match body
        .storage_backend
        .as_deref()
        .map(ShareStorageBackend::parse)
        .transpose()
    {
        Ok(s) => s,
        Err(e) => return core_err_to_response(e),
    };
    let now = now_epoch_ms();
    let pre_sealed = body.gateway_bundle.is_some();

    let (
        profile,
        publish_token,
        share_id,
        buffer_id,
        lang,
        title_preview,
        gateway_bundle,
        url_frag,
        content_sha256,
        expires_at_ms,
    ) = {
        let store = state.store.lock().unwrap();
        let profile = match resolve_target(&store, body.target_profile_id.as_deref()) {
            Ok(p) => p,
            Err(e) => return core_err_to_response(e),
        };
        let publish_token = match load_target_token(&store, &profile.profile_id) {
            Ok(t) => t,
            Err(e) => return core_err_to_response(e),
        };

        if pre_sealed {
            let gw = body.gateway_bundle.unwrap();
            let sid = body
                .share_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| gw.share_id.clone());
            let exp = body.expires_at_ms.or(gw.expires_at_ms);
            let sha = body
                .content_sha256
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| gw.content_sha256.clone());
            (
                profile,
                publish_token,
                sid,
                body.buffer_id.unwrap_or_default(),
                body.lang.unwrap_or_else(|| "markdown".to_string()),
                body.title_preview.unwrap_or_else(|| "Shared Note".to_string()),
                gw,
                body.master_key_b64u.map(Zeroizing::new),
                sha,
                exp,
            )
        } else {
            let blk = match store.get_block(&body.block_id) {
                Ok(b) => b,
                Err(e) => return core_err_to_response(e),
            };
            if blk.is_locked {
                return core_err_to_response(CoreError::new(
                    ErrorCode::BlockLocked,
                    "locked Tier 2 Vault blocks cannot be compiled by the Daemon",
                    "Unlock and seal the block inside mynote-desktop client RAM",
                ));
            }
            let Some(content) = blk.content.as_deref() else {
                return core_err_to_response(CoreError::new(
                    ErrorCode::BlockLocked,
                    "block plaintext unavailable in Daemon",
                    "Unlock or restore key before sharing",
                ));
            };
            let mut master_key = [0u8; 32];
            let mut kdf_salt = [0u8; 16];
            let mut iv = [0u8; 12];
            if getrandom::fill(&mut master_key).is_err()
                || getrandom::fill(&mut kdf_salt).is_err()
                || getrandom::fill(&mut iv).is_err()
            {
                return core_err_to_response(CoreError::new(
                    ErrorCode::IntegrityError,
                    "OS CSPRNG failed",
                    "Retry share creation",
                ));
            }
            let sid = match next_share_id(now) {
                Ok(s) => s,
                Err(e) => return core_err_to_response(e),
            };
            let exp = body.expires_at_ms.or_else(|| ttl_preset.expires_at_ms(now));
            let pwd_z = body.password.map(Zeroizing::new);
            let compiled = match compile_share_bundle(&CompileShareInput {
                share_id: &sid,
                content,
                lang: &blk.lang,
                mode,
                password: pwd_z.as_deref().map(String::as_str),
                theme,
                revision: 1,
                created_at_ms: now,
                expires_at_ms: exp,
                max_views: body.max_views,
                master_key,
                kdf_salt,
                iv,
            }) {
                Ok(c) => c,
                Err(e) => return core_err_to_response(e),
            };
            (
                profile,
                publish_token,
                compiled.share_id,
                blk.buffer_id,
                blk.lang,
                compiled.title_preview,
                compiled.gateway_bundle,
                compiled.url_fragment_key_b64u,
                compiled.content_sha256_hex,
                exp,
            )
        }
    };

    let receipt = match publish_to_cloudflare(
        &profile,
        publish_token.as_deref().map(String::as_str),
        &gateway_bundle,
        requested_storage,
        share_manage_token_key(&share_id),
    )
    .await
    {
        Ok(r) => r,
        Err(e) => return core_err_to_response(e),
    };

    let clean_url = strip_url_fragment(&receipt.public_url).to_string();
    let rev_json = serde_json::to_string(&receipt.revocation_handle).unwrap_or_else(|_| "{}".to_string());
    let saved = {
        let store = state.store.lock().unwrap();
        if let Some(ref mtok) = receipt.manage_token {
            let _ = store.save_share_secret(&share_manage_token_key(&share_id), mtok);
        }
        if let Some(ref frag) = url_frag {
            if !frag.trim().is_empty() {
                let _ = store.save_share_secret(&share_master_key_secret_key(&share_id), frag.trim());
            }
        }
        match store.insert_block_share(&NewBlockShareInput {
            share_id: &share_id,
            block_id: &body.block_id,
            buffer_id: &buffer_id,
            lang: &lang,
            title_preview: &title_preview,
            protection_mode: mode,
            driver_kind: ShareDriverKind::CloudflareShare,
            profile_id: &profile.profile_id,
            public_url: &clean_url,
            storage_backend: &receipt.storage_backend,
            object_key: &receipt.object_key,
            revision: receipt.revision,
            theme: theme.as_str(),
            server_enforced_ttl: true,
            max_views: body.max_views,
            created_at_ms: now,
            expires_at_ms,
            revocation_json: &rev_json,
            content_sha256: &content_sha256,
        }) {
            Ok(rec) => {
                let _ = store.mark_share_ledger_locally_mutated(None);
                rec
            }
            Err(e) => return core_err_to_response(e),
        }
    };
    emit_shares_changed_and_push(&state);

    let share_url = if pre_sealed {
        None
    } else {
        url_frag
            .as_deref()
            .map(|k| format_share_url(&clean_url, Some(k.as_str())).to_string())
    };
    ok_json(serde_json::json!({
        "share": saved,
        "share_url": share_url,
    }))
}

async fn handle_share_sync_context(
    State(state): State<Arc<DaemonState>>,
    AxumPath(share_id): AxumPath<String>,
) -> Response {
    let store = state.store.lock().unwrap();
    let rec = match store.get_block_share(&share_id) {
        Ok(Some(r)) => r,
        Ok(None) => {
            return core_err_to_response(CoreError::new(
                ErrorCode::NotFound,
                format!("share '{share_id}' not found"),
                "Refresh the shares list",
            ))
        }
        Err(e) => return core_err_to_response(e),
    };
    let mk = store
        .load_share_secret(&share_master_key_secret_key(&share_id))
        .ok()
        .flatten()
        .map(|s| s.to_string());
    ok_json(serde_json::json!({
        "share": rec,
        "master_key_b64u": mk,
    }))
}

#[derive(Deserialize)]
struct SyncShareBody {
    #[serde(default)]
    title_preview: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    storage_backend: Option<String>,
    #[serde(default)]
    ttl: Option<String>,
    #[serde(default)]
    expires_at_ms: Option<i64>,
    // Pre-sealed bundle for Tier 2 desktop RAM re-sync
    #[serde(default)]
    gateway_bundle: Option<ShareGatewayUploadBundle>,
    #[serde(default)]
    content_sha256: Option<String>,
}

async fn handle_sync_share(
    State(state): State<Arc<DaemonState>>,
    AxumPath(share_id): AxumPath<String>,
    Json(body): Json<SyncShareBody>,
) -> Response {
    let requested_storage = match body
        .storage_backend
        .as_deref()
        .map(ShareStorageBackend::parse)
        .transpose()
    {
        Ok(s) => s,
        Err(e) => return core_err_to_response(e),
    };
    let ttl_preset = match body.ttl.as_deref().map(ShareTtlPreset::parse).transpose() {
        Ok(t) => t,
        Err(e) => return core_err_to_response(e),
    };
    let now = now_epoch_ms();

    let (rec, handle, ptok, mtok, title_preview, gateway_bundle, content_sha256, next_expires_at_ms) = {
        let store = state.store.lock().unwrap();
        let rec = match store.get_block_share(&share_id) {
            Ok(Some(r)) => r,
            Ok(None) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::NotFound,
                    format!("share '{share_id}' not found"),
                    "List shares via GET /v1/local/shares",
                ))
            }
            Err(e) => return core_err_to_response(e),
        };
        if rec.status != ShareLifecycleStatus::Active {
            return core_err_to_response(CoreError::new(
                ErrorCode::ConflictPresent,
                format!("share '{share_id}' is {:?} and cannot be synced", rec.status),
                "Create a new share link instead",
            ));
        }
        let handle: RevocationHandle = match serde_json::from_str(&rec.revocation_json) {
            Ok(h) => h,
            Err(e) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "Corrupt revocation handle",
                ))
            }
        };
        let ptok = match load_target_token(&store, &rec.profile_id) {
            Ok(t) => t,
            Err(e) => return core_err_to_response(e),
        };
        let mtok = store
            .load_share_secret(&share_manage_token_key(&share_id))
            .ok()
            .flatten();
        let next_exp = body
            .expires_at_ms
            .or_else(|| ttl_preset.and_then(|t| t.expires_at_ms(now)))
            .or(rec.expires_at_ms);

        if let Some(gw) = body.gateway_bundle {
            let title = body.title_preview.unwrap_or_else(|| rec.title_preview.clone());
            let sha = body
                .content_sha256
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| gw.content_sha256.clone());
            (rec, handle, ptok, mtok, title, gw, sha, next_exp)
        } else {
            let blk = match store.get_block(&rec.block_id) {
                Ok(b) => b,
                Err(e) => return core_err_to_response(e),
            };
            if blk.is_locked {
                return core_err_to_response(CoreError::new(
                    ErrorCode::BlockLocked,
                    "locked Tier 2 Vault blocks must be re-sealed in mynote-desktop client RAM",
                    "Sync this share from mynote-desktop while the Vault is unlocked",
                ));
            }
            let Some(content) = blk.content.as_deref() else {
                return core_err_to_response(CoreError::new(
                    ErrorCode::BlockLocked,
                    "block plaintext unavailable in Daemon",
                    "Ensure block key is available",
                ));
            };
            let master_key = if rec.protection_mode == ShareProtectionMode::Public {
                [0u8; 32]
            } else {
                let Some(mk_b64) = store
                    .load_share_secret(&share_master_key_secret_key(&share_id))
                    .ok()
                    .flatten()
                else {
                    return core_err_to_response(CoreError::new(
                        ErrorCode::NotFound,
                        "share master key is missing from OS Keyring; cannot re-sync same URL",
                        "Create a new share link instead",
                    ));
                };
                match decode_fragment_key_b64u(&mk_b64) {
                    Ok(k) => *k,
                    Err(e) => return core_err_to_response(e),
                }
            };
            let mut kdf_salt = [0u8; 16];
            let mut iv = [0u8; 12];
            if getrandom::fill(&mut kdf_salt).is_err() || getrandom::fill(&mut iv).is_err() {
                return core_err_to_response(CoreError::new(
                    ErrorCode::IntegrityError,
                    "OS CSPRNG failed",
                    "Retry sync",
                ));
            }
            let theme = ShareThemePreset::parse(&rec.theme).unwrap_or(ShareThemePreset::Auto);
            let pwd_z = body.password.map(Zeroizing::new);
            let next_rev = rec.revision.saturating_add(1);
            let compiled = match compile_share_bundle(&CompileShareInput {
                share_id: &share_id,
                content,
                lang: &blk.lang,
                mode: rec.protection_mode,
                password: pwd_z.as_deref().map(String::as_str),
                theme,
                revision: next_rev,
                created_at_ms: rec.created_at_ms,
                expires_at_ms: next_exp,
                max_views: rec.max_views,
                master_key,
                kdf_salt,
                iv,
            }) {
                Ok(c) => c,
                Err(e) => return core_err_to_response(e),
            };
            (
                rec,
                handle,
                ptok,
                mtok,
                compiled.title_preview,
                compiled.gateway_bundle,
                compiled.content_sha256_hex,
                next_exp,
            )
        }
    };

    let receipt = match resync_on_cloudflare(
        &handle,
        ptok.as_deref().map(String::as_str),
        mtok.as_deref().map(String::as_str),
        &gateway_bundle,
        requested_storage,
    )
    .await
    {
        Ok(r) => r,
        Err(e) => return core_err_to_response(e),
    };

    let updated_handle = RevocationHandle {
        storage_backend: receipt.storage_backend.clone(),
        object_key: receipt.object_key.clone(),
        ..handle
    };
    let rev_json = serde_json::to_string(&updated_handle).unwrap_or_else(|_| rec.revocation_json.clone());
    let store = state.store.lock().unwrap();
    match store.update_block_share_synced(&UpdateBlockShareSyncInput {
        share_id: &share_id,
        title_preview: &title_preview,
        storage_backend: &receipt.storage_backend,
        object_key: &receipt.object_key,
        revision: receipt.revision,
        updated_at_ms: receipt.updated_at_ms,
        expires_at_ms: next_expires_at_ms,
        revocation_json: &rev_json,
        content_sha256: &content_sha256,
    }) {
        Ok(updated) => {
            let _ = store.mark_share_ledger_locally_mutated(None);
            drop(store);
            emit_shares_changed_and_push(&state);
            ok_json(serde_json::json!({ "share": updated }))
        }
        Err(e) => core_err_to_response(e),
    }
}

async fn handle_get_share(
    State(state): State<Arc<DaemonState>>,
    AxumPath(share_id): AxumPath<String>,
) -> Response {
    let (rec, ptok, mtok) = {
        let store = state.store.lock().unwrap();
        match store.get_block_share(&share_id) {
            Ok(Some(r)) => {
                let p = load_target_token(&store, &r.profile_id).ok().flatten();
                let m = store
                    .load_share_secret(&share_manage_token_key(&share_id))
                    .ok()
                    .flatten();
                (r, p, m)
            }
            Ok(None) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::NotFound,
                    format!("share '{share_id}' not found"),
                    "List shares via GET /v1/local/shares",
                ))
            }
            Err(e) => return core_err_to_response(e),
        }
    };
    let remote_info = if let Ok(handle) = serde_json::from_str::<RevocationHandle>(&rec.revocation_json) {
        fetch_cloudflare_share_info(
            &handle,
            ptok.as_deref().map(String::as_str),
            mtok.as_deref().map(String::as_str),
        )
        .await
        .ok()
        .flatten()
    } else {
        None
    };
    ok_json(serde_json::json!({
        "share": rec,
        "remote_info": remote_info,
    }))
}

async fn handle_revoke_share(
    State(state): State<Arc<DaemonState>>,
    AxumPath(share_id): AxumPath<String>,
) -> Response {
    let (rec, ptok, mtok) = {
        let store = state.store.lock().unwrap();
        let rec = match store.get_block_share(&share_id) {
            Ok(Some(r)) => r,
            Ok(None) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::NotFound,
                    format!("share '{share_id}' not found"),
                    "List shares via GET /v1/local/shares",
                ))
            }
            Err(e) => return core_err_to_response(e),
        };
        let p = match load_target_token(&store, &rec.profile_id) {
            Ok(t) => t,
            Err(e) => return core_err_to_response(e),
        };
        let m = store
            .load_share_secret(&share_manage_token_key(&share_id))
            .ok()
            .flatten();
        (rec, p, m)
    };
    if rec.status == ShareLifecycleStatus::Revoked {
        return ok_json(serde_json::json!({ "share": rec }));
    }
    let handle: RevocationHandle = match serde_json::from_str(&rec.revocation_json) {
        Ok(h) => h,
        Err(e) => {
            return core_err_to_response(CoreError::new(
                ErrorCode::IntegrityError,
                e.to_string(),
                "Inspect revocation_json",
            ))
        }
    };
    let now = now_epoch_ms();
    match revoke_on_cloudflare(
        &handle,
        ptok.as_deref().map(String::as_str),
        mtok.as_deref().map(String::as_str),
    )
    .await
    {
        Ok(()) => {
            let updated = {
                let store = state.store.lock().unwrap();
                let _ = store.mark_share_revoked(&share_id, now);
                let _ = store.mark_share_ledger_locally_mutated(None);
                store.get_block_share(&share_id).ok().flatten()
            };
            emit_shares_changed_and_push(&state);
            ok_json(serde_json::json!({ "share": updated }))
        }
        Err(e) => {
            {
                let store = state.store.lock().unwrap();
                let _ = store.mark_share_revoking_error(&share_id, e.message());
                let _ = store.mark_share_ledger_locally_mutated(None);
            }
            emit_shares_changed_and_push(&state);
            core_err_to_response(e)
        }
    }
}

async fn handle_destroy_all_shares(State(state): State<Arc<DaemonState>>) -> Response {
    let now = now_epoch_ms();
    let (targets, active_rows): (Vec<TargetWithToken>, Vec<BlockShareRecord>) = {
        let store = state.store.lock().unwrap();
        let t = store
            .list_share_driver_profiles()
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                let tok = load_target_token(&store, &p.profile_id).ok().flatten();
                (p, tok)
            })
            .collect();
        let rows = store.list_active_and_revoking_shares().unwrap_or_default();
        (t, rows)
    };

    let mut destroyed_count = 0usize;
    let mut failed_targets = Vec::new();
    let mut cleared_profiles = std::collections::BTreeSet::new();

    for (profile, tok) in targets {
        match destroy_all_on_cloudflare(&profile, tok.as_deref().map(String::as_str)).await {
            Ok(res) if res.ok => {
                destroyed_count += res.destroyed_count;
                cleared_profiles.insert(profile.profile_id);
            }
            Ok(res) => {
                destroyed_count += res.destroyed_count;
                failed_targets.push(serde_json::json!({
                    "profile_id": profile.profile_id,
                    "failed_shares": res.failed,
                }));
            }
            Err(e) => {
                failed_targets.push(serde_json::json!({
                    "profile_id": profile.profile_id,
                    "error": e.message(),
                }));
            }
        }
    }

    let local_revoked = {
        let store = state.store.lock().unwrap();
        let mut n = 0usize;
        for row in active_rows {
            if cleared_profiles.contains(&row.profile_id) {
                let _ = store.mark_share_revoked(&row.share_id, now);
                n += 1;
            }
        }
        if n > 0 {
            let _ = store.mark_share_ledger_locally_mutated(None);
        }
        n
    };
    if local_revoked > 0 {
        emit_shares_changed_and_push(&state);
    }
    ok_json(serde_json::json!({
        "ok": failed_targets.is_empty(),
        "destroyed_count": destroyed_count,
        "local_revoked": local_revoked,
        "failed_targets": failed_targets,
    }))
}

#[derive(Default, Deserialize)]
struct DeleteShareQuery {
    #[serde(default)]
    force_abandon: bool,
}

async fn handle_delete_share_record(
    State(state): State<Arc<DaemonState>>,
    AxumPath(share_id): AxumPath<String>,
    Query(q): Query<DeleteShareQuery>,
) -> Response {
    let res = {
        let store = state.store.lock().unwrap();
        store
            .purge_inactive_share_record(&share_id, q.force_abandon)
            .map(|()| {
                let _ = store.mark_share_ledger_locally_mutated(Some((&share_id, now_epoch_ms())));
            })
    };
    match res {
        Ok(()) => {
            emit_shares_changed_and_push(&state);
            ok_json(serde_json::json!({ "deleted": share_id }))
        }
        Err(e) => core_err_to_response(e),
    }
}

async fn handle_sweep_shares(State(state): State<Arc<DaemonState>>) -> Response {
    ok_json(sweep_expired_shares_once(&state).await)
}

#[derive(Deserialize)]
struct UpsertTargetBody {
    label: String,
    config: ShareTargetConfig,
    #[serde(default)]
    is_default: bool,
    #[serde(default)]
    api_token: Option<String>,
}

async fn handle_upsert_target(
    State(state): State<Arc<DaemonState>>,
    AxumPath(profile_id): AxumPath<String>,
    Json(body): Json<UpsertTargetBody>,
) -> Response {
    let pid = match normalize_share_profile_id(&profile_id) {
        Ok(p) => p,
        Err(e) => return core_err_to_response(e),
    };
    let clean_endpoint = match validate_share_endpoint(&body.config.endpoint) {
        Ok(e) => e,
        Err(e) => return core_err_to_response(e),
    };
    let cfg = ShareTargetConfig {
        endpoint: clean_endpoint,
        storage_backend: body.config.storage_backend,
    };
    let rec = ShareDriverProfileRecord {
        profile_id: pid.clone(),
        driver_kind: ShareDriverKind::CloudflareShare,
        label: if body.label.trim().is_empty() {
            pid.clone()
        } else {
            body.label.trim().to_string()
        },
        config_json: serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string()),
        is_default: body.is_default,
        updated_at_ms: now_epoch_ms(),
    };
    let store = state.store.lock().unwrap();
    let existing_has_token = match load_target_token(&store, &pid) {
        Ok(t) => t.is_some(),
        Err(e) => return core_err_to_response(e),
    };
    let supplied_tok = body.api_token.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if supplied_tok.is_none() && !existing_has_token {
        return core_err_to_response(CoreError::new(
            ErrorCode::InvalidArgument,
            "missing Cloudflare Share publish token (SHARE_PUBLISH_TOKEN): paste your Worker publish token when creating a share target",
            "Copy SHARE_PUBLISH_TOKEN from the machine where cloud-share was deployed or import a setup code",
        ));
    }
    if let Err(e) = store.upsert_share_driver_profile(&rec) {
        return core_err_to_response(e);
    }
    if let Some(tok) = supplied_tok {
        if let Err(e) = save_target_token(&store, &pid, tok) {
            return core_err_to_response(e);
        }
    }
    let _ = store.mark_share_config_locally_mutated(None);
    let view = target_view_json(&store, &rec);
    drop(store);
    emit_shares_changed_and_push(&state);
    ok_json(view)
}

async fn handle_delete_target(
    State(state): State<Arc<DaemonState>>,
    AxumPath(profile_id): AxumPath<String>,
) -> Response {
    let deleted = {
        let store = state.store.lock().unwrap();
        match store.delete_share_driver_profile(&profile_id) {
            Ok(d) => {
                if d {
                    let _ = store.mark_share_config_locally_mutated(Some((&profile_id, now_epoch_ms())));
                }
                d
            }
            Err(e) => return core_err_to_response(e),
        }
    };
    if deleted {
        emit_shares_changed_and_push(&state);
    }
    ok_json(serde_json::json!({ "deleted": deleted, "profile_id": profile_id }))
}

async fn handle_export_target_code(
    State(state): State<Arc<DaemonState>>,
    AxumPath(profile_id): AxumPath<String>,
) -> Response {
    let store = state.store.lock().unwrap();
    let profile = match resolve_target(&store, Some(&profile_id)) {
        Ok(p) => p,
        Err(e) => return core_err_to_response(e),
    };
    let tok = match load_target_token(&store, &profile.profile_id) {
        Ok(Some(t)) => t,
        Ok(None) => {
            return core_err_to_response(CoreError::new(
                ErrorCode::InvalidArgument,
                "missing Cloudflare Share publish token (SHARE_PUBLISH_TOKEN)",
                "Save a publish token before exporting a setup code",
            ))
        }
        Err(e) => return core_err_to_response(e),
    };
    let cfg = match load_target_config(&profile) {
        Ok(c) => c,
        Err(e) => return core_err_to_response(e),
    };
    let code = ShareSetupCodeV1 {
        v: 1,
        profile_id: profile.profile_id,
        label: profile.label,
        endpoint: cfg.endpoint,
        storage_backend: cfg.storage_backend,
        api_token: tok.as_str().to_string(),
    };
    match encode_share_setup_code(&code) {
        Ok(setup_code) => ok_json(serde_json::json!({ "setup_code": setup_code })),
        Err(e) => core_err_to_response(e),
    }
}

#[derive(Deserialize)]
struct ImportCodeBody {
    setup_code: String,
}

async fn handle_import_target_code(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<ImportCodeBody>,
) -> Response {
    let code = match decode_share_setup_code(&body.setup_code) {
        Ok(c) => c,
        Err(e) => return core_err_to_response(e),
    };
    let pid = match normalize_share_profile_id(&code.profile_id) {
        Ok(p) => p,
        Err(e) => return core_err_to_response(e),
    };
    let clean_endpoint = match validate_share_endpoint(&code.endpoint) {
        Ok(e) => e,
        Err(e) => return core_err_to_response(e),
    };
    let cfg = ShareTargetConfig {
        endpoint: clean_endpoint,
        storage_backend: code.storage_backend,
    };
    let rec = ShareDriverProfileRecord {
        profile_id: pid.clone(),
        driver_kind: ShareDriverKind::CloudflareShare,
        label: if code.label.trim().is_empty() {
            pid.clone()
        } else {
            code.label.trim().to_string()
        },
        config_json: serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string()),
        is_default: true,
        updated_at_ms: now_epoch_ms(),
    };
    let view = {
        let store = state.store.lock().unwrap();
        if let Err(e) = store.upsert_share_driver_profile(&rec) {
            return core_err_to_response(e);
        }
        if let Err(e) = save_target_token(&store, &pid, &code.api_token) {
            return core_err_to_response(e);
        }
        let _ = store.mark_share_config_locally_mutated(None);
        target_view_json(&store, &rec)
    };
    emit_shares_changed_and_push(&state);
    ok_json(view)
}

async fn handle_test_target(
    State(state): State<Arc<DaemonState>>,
    AxumPath(profile_id): AxumPath<String>,
) -> Response {
    let (profile, tok) = {
        let store = state.store.lock().unwrap();
        let profile = match resolve_target(&store, Some(&profile_id)) {
            Ok(p) => p,
            Err(e) => return core_err_to_response(e),
        };
        let tok = match load_target_token(&store, &profile.profile_id) {
            Ok(t) => t,
            Err(e) => return core_err_to_response(e),
        };
        (profile, tok)
    };
    match probe_cloudflare_share_health(&profile, tok.as_deref().map(String::as_str)).await {
        Ok(res) => ok_json(res),
        Err(e) => core_err_to_response(e),
    }
}
