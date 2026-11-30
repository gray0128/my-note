//! Local Daemon M6 device lifecycle & two-step confirmation REST endpoints
//! (`docs/interface-contracts.md` §3.2 `/v1/local/devices*`, D11 `M6-1`).
//!
//! Security & privacy invariants:
//! - NEVER exposes plaintext `device_token` over `/v1/local/devices*`.
//! - `add` / `refresh` / `revoke` / `cancel_ticket` / `rename` require a 60-second single-use
//!   `confirm_nonce` cryptographically bound to the active `HttpOnly` browser session cookie
//!   (missing/expired/replayed/cross-session nonce -> `428 UI_CONFIRMATION_REQUIRED`).
//! - `pairing_code` and pure-local CSP-safe `<svg>` QR (`qr_svg`, zero `style=`, zero external URLs)
//!   are returned ONCE in memory from `commit` and NEVER logged or persisted to SQLite.

use super::*;
use crate::sync_client::{
    decode_pairing_code, ensure_clip_key_with_mutex, hex_encode, refresh_clip_key_from_remote_with_mutex,
    render_svg_qr, sha256_hex, RelayClient,
};
use mynote_core::crypto::RecoveryKeypair;
use mynote_core::ids::{DeviceId, SmkKid, Ulid};
use mynote_core::model::DeviceScope;
use std::str::FromStr;
use zeroize::Zeroizing;

const DEVICE_CONFIRM_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub struct PendingDeviceAction {
    pub action: String,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub scope: Option<String>,
    pub reason: Option<String>,
    pub confirm_self: bool,
    pub session_token: String,
    pub created_at: Instant,
}

impl DaemonState {
    pub fn issue_device_confirm_nonce(&self, pending: PendingDeviceAction) -> Result<String, CoreError> {
        let mut raw = [0u8; 24];
        getrandom::fill(&mut raw)
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, format!("CSPRNG failed: {e}"), "Retry"))?;
        let nonce = hex_encode(&raw);
        let mut guard = self.device_confirm_nonces.lock().unwrap();
        let now = Instant::now();
        guard.retain(|_, item| now.duration_since(item.created_at) <= DEVICE_CONFIRM_TTL);
        guard.insert(nonce.clone(), pending);
        Ok(nonce)
    }

    pub fn consume_device_confirm_nonce(
        &self,
        nonce: &str,
        session_token: &str,
    ) -> Option<PendingDeviceAction> {
        let mut guard = self.device_confirm_nonces.lock().unwrap();
        let now = Instant::now();
        guard.retain(|_, item| now.duration_since(item.created_at) <= DEVICE_CONFIRM_TTL);
        let matches_session = guard.get(nonce).is_some_and(|item| {
            let a = item.session_token.as_bytes();
            let b = session_token.as_bytes();
            !a.is_empty()
                && a.len() == b.len()
                && a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
        });
        if !matches_session {
            return None;
        }
        guard.remove(nonce)
    }
}

fn now_ms_u64() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1)
        .max(1)
}

pub(crate) fn compute_recommended_followup(
    cancelled_pending_claim: bool,
    reason: Option<&str>,
    target_scope: Option<&str>,
) -> &'static str {
    if cancelled_pending_claim {
        return "none";
    }
    if reason != Some("lost_or_stolen") {
        return "none";
    }
    match target_scope {
        Some("clip-write") => "clip_rotate",
        Some("read") => "keyring_rotate",
        Some("read+clip") | Some("read-write") | None | Some(_) => "both",
    }
}

fn validate_device_name(raw: Option<&str>) -> Result<String, CoreError> {
    let trimmed = raw.unwrap_or("").trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "device_name must be 1..=64 characters",
            "Provide a non-empty device name up to 64 characters",
        ));
    }
    Ok(trimmed.to_string())
}

fn default_daemon_device_name(explicit: Option<&str>) -> Result<String, CoreError> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return validate_device_name(Some(raw));
    }
    let fallback = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "desktop".to_string());
    let trimmed = fallback.trim();
    if trimmed.is_empty() {
        Ok("desktop".to_string())
    } else {
        Ok(trimmed.chars().take(64).collect())
    }
}

/// `GET /v1/local/devices` (`docs/interface-contracts.md` §3.2):
/// Proxies cloud `GET /v1/devices` and merges local context without EVER exposing `device_token`.
pub(super) async fn handle_list_devices(State(state): State<Arc<DaemonState>>) -> Response {
    let local_ctx = {
        let store = state.store.lock().unwrap();
        let current_device_id = store.device_id().to_string();
        let space_id = store.space_id();
        let space_locator = store.space_locator();
        let has_owner_pk = store.space_owner_pk_hex().is_some();
        let sync_url = store
            .get_local_meta("sync_url")
            .or_else(|| store.get_local_meta("last_sync_url"));
        let sync_state = store.sync_state_label().to_string();
        let revoked_at_ms = store.device_revoked_at_ms();
        let unclaimed_fresh = store.is_unclaimed_fresh();
        let latest_client_version = store.remote_latest_version();
        let min_client_version = store.remote_min_version();
        let update_available = store.is_update_available();
        let upgrade_required = store.is_upgrade_required().is_some();
        let creds_res = if revoked_at_ms.is_some() {
            Ok(None)
        } else {
            store.load_credentials()
        };
        (
            current_device_id,
            space_id,
            space_locator,
            has_owner_pk,
            sync_url,
            sync_state,
            revoked_at_ms,
            unclaimed_fresh,
            latest_client_version,
            min_client_version,
            update_available,
            upgrade_required,
            creds_res,
        )
    };

    let (
        current_device_id,
        space_id,
        space_locator,
        has_owner_pk,
        sync_url,
        sync_state,
        revoked_at_ms,
        unclaimed_fresh,
        latest_client_version,
        min_client_version,
        update_available,
        upgrade_required,
        creds_res,
    ) = local_ctx;

    let creds_opt = match creds_res {
        Ok(c) => c,
        Err(e) => return core_err_to_response(e),
    };

    if let Some(rev_ms) = revoked_at_ms {
        return core_err_to_response(
            CoreError::new(
                ErrorCode::DeviceRevoked,
                "this device token has been revoked",
                "Local notes remain intact; re-pair or bootstrap a new device token to resume sync",
            )
            .with_details(serde_json::json!({
                "current_device_id": current_device_id,
                "space_id": space_id,
                "space_locator": space_locator,
                "has_owner_pk": has_owner_pk,
                "sync_url": sync_url,
                "sync_state": "device_revoked",
                "device_revoked_at_ms": rev_ms,
                "unclaimed_fresh": unclaimed_fresh,
                "platform": std::env::consts::OS,
                "latest_client_version": latest_client_version,
                "min_client_version": min_client_version,
                "update_available": update_available,
                "upgrade_required": upgrade_required,
            })),
        );
    }

    let Some(creds) = creds_opt else {
        return core_err_to_response(
            CoreError::new(
                ErrorCode::SyncOffline,
                "sync relay is not configured on this device",
                "Run 'mynote device bootstrap --url <https://...>' or 'mynote device claim'",
            )
            .with_details(serde_json::json!({
                "current_device_id": current_device_id,
                "space_id": space_id,
                "space_locator": space_locator,
                "has_owner_pk": has_owner_pk,
                "sync_url": sync_url,
                "sync_state": sync_state,
                "unclaimed_fresh": unclaimed_fresh,
                "platform": std::env::consts::OS,
                "latest_client_version": latest_client_version,
                "min_client_version": min_client_version,
                "update_available": update_available,
                "upgrade_required": upgrade_required,
            })),
        );
    };

    let client = match RelayClient::from_credentials(&creds) {
        Ok(c) => c,
        Err(e) => return core_err_to_response(e),
    };

    match client.list_devices_with_quota().await {
        Ok(mut resp) => {
            for d in &mut resp.devices {
                d.is_current = d.device_id == current_device_id;
            }
            let (refreshed_sync_state, ref_latest, ref_min, ref_update_avail, ref_upgrade_req) = {
                let store = state.store.lock().unwrap();
                client.flush_hints_to_store(&store);
                if client.recorded_hints().upgrade_required_min_version.is_none() {
                    let _ = store.clear_upgrade_required();
                }
                (
                    store.sync_state_label().to_string(),
                    store.remote_latest_version(),
                    store.remote_min_version(),
                    store.is_update_available(),
                    store.is_upgrade_required().is_some(),
                )
            };
            ok_json(serde_json::json!({
                "current_device_id": current_device_id,
                "space_id": space_id,
                "space_locator": space_locator,
                "has_owner_pk": has_owner_pk,
                "sync_url": creds.sync_url,
                "sync_state": refreshed_sync_state,
                "unclaimed_fresh": unclaimed_fresh,
                "platform": std::env::consts::OS,
                "latest_client_version": ref_latest,
                "min_client_version": ref_min,
                "update_available": ref_update_avail,
                "upgrade_required": ref_upgrade_req,
                "devices": resp.devices,
                "space_quota": resp.space_quota,
            }))
        }
        Err(mut e) => {
            state.handle_relay_error(&e, Some(&client));
            if e.code() == ErrorCode::ClientUpgradeRequired {
                let (ref_min, ref_latest, ref_update_avail, ref_upgrade_req) = {
                    let store = state.store.lock().unwrap();
                    (
                        store.is_upgrade_required().or_else(|| store.remote_min_version()),
                        store.remote_latest_version(),
                        store.is_update_available(),
                        store.is_upgrade_required().is_some(),
                    )
                };
                let mut det = e
                    .details()
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
                det.insert("current_device_id".into(), serde_json::json!(current_device_id));
                det.insert("space_id".into(), serde_json::json!(space_id));
                det.insert("space_locator".into(), serde_json::json!(space_locator));
                det.insert("has_owner_pk".into(), serde_json::json!(has_owner_pk));
                det.insert("sync_url".into(), serde_json::json!(creds.sync_url));
                det.insert("sync_state".into(), serde_json::json!("upgrade_required"));
                det.insert("unclaimed_fresh".into(), serde_json::json!(unclaimed_fresh));
                det.insert("platform".into(), serde_json::json!(std::env::consts::OS));
                det.insert("latest_client_version".into(), serde_json::json!(ref_latest));
                det.insert("min_client_version".into(), serde_json::json!(ref_min));
                det.insert("update_available".into(), serde_json::json!(ref_update_avail));
                det.insert("upgrade_required".into(), serde_json::json!(ref_upgrade_req));
                e = e.with_details(serde_json::Value::Object(det));
            }
            core_err_to_response(e)
        }
    }
}

#[derive(Deserialize)]
pub(super) struct DeviceActionPrepareBody {
    action: String,
    device_id: Option<String>,
    device_name: Option<String>,
    scope: Option<String>,
    reason: Option<String>,
    #[serde(default)]
    confirm_self: bool,
}

/// `POST /v1/local/devices/actions/prepare` (`docs/interface-contracts.md` §3.2):
/// Issues a 60s single-use `confirm_nonce` bound to the caller's `HttpOnly` session cookie.
pub(super) async fn handle_device_actions_prepare(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(body): Json<DeviceActionPrepareBody>,
) -> Response {
    let session_token = extract_session_cookie_from_headers(&headers).unwrap_or_default();
    if session_token.is_empty() {
        return core_err_to_response(CoreError::new(
            ErrorCode::AuthRequired,
            "missing local session cookie",
            "Open the desktop UI via 'mynote open'",
        ));
    }

    let current_device_id = state.store.lock().unwrap().device_id().to_string();
    let action = body.action.trim().to_string();

    let validated: Result<(PendingDeviceAction, serde_json::Value), CoreError> = (|| {
        match action.as_str() {
        "add" => {
            let name = validate_device_name(body.device_name.as_deref())?;
            let scope_raw = body.scope.as_deref().unwrap_or("read-write").trim();
            let parsed_scope = DeviceScope::from_str(scope_raw)?;
            let scope_str = parsed_scope.as_str().to_string();
            let summary = serde_json::json!({
                "action": "add",
                "device_name": name,
                "scope": scope_str,
                "description": format!("Create a 10-minute one-time pairing ticket for '{}' ({})", name, scope_str),
            });
            Ok((
                PendingDeviceAction {
                    action,
                    device_id: None,
                    device_name: Some(name),
                    scope: Some(scope_str),
                    reason: None,
                    confirm_self: false,
                    session_token,
                    created_at: Instant::now(),
                },
                summary,
            ))
        }
        "refresh" => {
            let dev_id_raw = body.device_id.as_deref().unwrap_or("").trim();
            let dev_id = DeviceId::parse(dev_id_raw)?.to_string();
            let scope_opt = match body.scope.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(s) => Some(DeviceScope::from_str(s)?.as_str().to_string()),
                None => None,
            };
            let summary = serde_json::json!({
                "action": "refresh",
                "device_id": dev_id,
                "scope": scope_opt,
                "description": format!("Generate a 10-minute key refresh QR code for device {}", dev_id),
            });
            Ok((
                PendingDeviceAction {
                    action,
                    device_id: Some(dev_id),
                    device_name: None,
                    scope: scope_opt,
                    reason: None,
                    confirm_self: false,
                    session_token,
                    created_at: Instant::now(),
                },
                summary,
            ))
        }
        "revoke" => {
            let dev_id_raw = body.device_id.as_deref().unwrap_or("").trim();
            let dev_id = DeviceId::parse(dev_id_raw)?.to_string();
            let reason = body.reason.as_deref().unwrap_or("retire").trim().to_string();
            if reason != "retire" && reason != "lost_or_stolen" {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("invalid revoke reason '{reason}'"),
                    "Use 'retire' or 'lost_or_stolen'",
                ));
            }
            let is_self = dev_id == current_device_id;
            if is_self && !body.confirm_self {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "revoking the current desktop device requires confirm_self: true",
                    "Explicitly confirm self-revocation (another active read-write desktop must exist)",
                ));
            }
            let summary = serde_json::json!({
                "action": "revoke",
                "device_id": dev_id,
                "reason": reason,
                "is_self": is_self,
                "confirm_self": body.confirm_self,
                "description": format!("Revoke cloud sync access for device {} (reason: {})", dev_id, reason),
            });
            Ok((
                PendingDeviceAction {
                    action,
                    device_id: Some(dev_id),
                    device_name: None,
                    scope: body.scope.as_deref().map(|s| s.trim().to_string()),
                    reason: Some(reason),
                    confirm_self: body.confirm_self,
                    session_token,
                    created_at: Instant::now(),
                },
                summary,
            ))
        }
        "cancel_ticket" => {
            let dev_id_raw = body.device_id.as_deref().unwrap_or("").trim();
            let dev_id = DeviceId::parse(dev_id_raw)?.to_string();
            let summary = serde_json::json!({
                "action": "cancel_ticket",
                "device_id": dev_id,
                "description": format!("Cancel unclaimed pairing ticket for {}", dev_id),
            });
            Ok((
                PendingDeviceAction {
                    action,
                    device_id: Some(dev_id),
                    device_name: None,
                    scope: None,
                    reason: None,
                    confirm_self: false,
                    session_token,
                    created_at: Instant::now(),
                },
                summary,
            ))
        }
        "rename" => {
            let dev_id_raw = body.device_id.as_deref().unwrap_or("").trim();
            let dev_id = DeviceId::parse(dev_id_raw)?.to_string();
            let name = validate_device_name(body.device_name.as_deref())?;
            let summary = serde_json::json!({
                "action": "rename",
                "device_id": dev_id,
                "device_name": name,
                "description": format!("Rename device {} to '{}'", dev_id, name),
            });
            Ok((
                PendingDeviceAction {
                    action,
                    device_id: Some(dev_id),
                    device_name: Some(name),
                    scope: None,
                    reason: None,
                    confirm_self: false,
                    session_token,
                    created_at: Instant::now(),
                },
                summary,
            ))
        }
        "space_create" => {
            let name = default_daemon_device_name(body.device_name.as_deref())?;
            let summary = serde_json::json!({
                "action": "space_create",
                "device_name": name,
                "description": format!("Bind this local vault to a new cloud space as '{}'", name),
            });
            Ok((
                PendingDeviceAction {
                    action,
                    device_id: None,
                    device_name: Some(name),
                    scope: Some("read-write".to_string()),
                    reason: None,
                    confirm_self: false,
                    session_token,
                    created_at: Instant::now(),
                },
                summary,
            ))
        }
        "space_claim" => {
            let summary = serde_json::json!({
                "action": "space_claim",
                "description": "Join an existing cloud space using a one-time pairing code (UnclaimedFresh required)",
            });
            Ok((
                PendingDeviceAction {
                    action,
                    device_id: None,
                    device_name: None,
                    scope: None,
                    reason: None,
                    confirm_self: false,
                    session_token,
                    created_at: Instant::now(),
                },
                summary,
            ))
        }
        "space_recover" => {
            let name = default_daemon_device_name(body.device_name.as_deref())?;
            let summary = serde_json::json!({
                "action": "space_recover",
                "device_name": name,
                "confirm_self": body.confirm_self,
                "description": format!("Recover an invited cloud space on '{}' using 24 words + locator", name),
            });
            Ok((
                PendingDeviceAction {
                    action,
                    device_id: None,
                    device_name: Some(name),
                    scope: Some("read-write".to_string()),
                    reason: None,
                    confirm_self: body.confirm_self,
                    session_token,
                    created_at: Instant::now(),
                },
                summary,
            ))
        }
        other => Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("unsupported device action '{other}'"),
            "Use 'add', 'refresh', 'revoke', 'cancel_ticket', 'rename', 'space_create', 'space_claim', or 'space_recover'",
        )),
    }
    })();

    let (pending, summary) = match validated {
        Ok(v) => v,
        Err(e) => return core_err_to_response(e),
    };

    let expires_in_ms = DEVICE_CONFIRM_TTL.as_millis() as i64;
    let expires_at_ms = (now_ms_u64() as i64).saturating_add(expires_in_ms);
    match state.issue_device_confirm_nonce(pending) {
        Ok(nonce) => ok_json(serde_json::json!({
            "confirm_nonce": nonce,
            "expires_in_ms": expires_in_ms,
            "expires_at_ms": expires_at_ms,
            "summary": summary,
        })),
        Err(e) => core_err_to_response(e),
    }
}

#[derive(Deserialize)]
pub(super) struct DeviceActionCommitBody {
    confirm_nonce: String,
}

/// `POST /v1/local/devices/actions/commit` (`docs/interface-contracts.md` §3.2):
/// Enforces single-use session-bound `confirm_nonce` (`428` on missing/expired/invalid).
pub(super) async fn handle_device_actions_commit(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(body): Json<DeviceActionCommitBody>,
) -> Response {
    let session = extract_session_cookie_from_headers(&headers).unwrap_or_default();
    let Some(pending) = state.consume_device_confirm_nonce(&body.confirm_nonce, &session) else {
        return core_err_to_response(CoreError::new(
            ErrorCode::UiConfirmationRequired,
            "missing, expired, or already-used device confirmation nonce",
            "Call POST /v1/local/devices/actions/prepare and confirm inside the desktop UI",
        ));
    };

    let (is_revoked, creds_res, current_device_id) = {
        let store = state.store.lock().unwrap();
        let rev = store.is_device_revoked();
        let c = if rev { Ok(None) } else { store.load_credentials() };
        (rev, c, store.device_id().to_string())
    };
    if is_revoked {
        return core_err_to_response(CoreError::new(
            ErrorCode::DeviceRevoked,
            "this device token has been revoked",
            "Re-pair or bootstrap a new device token to manage devices",
        ));
    }
    let creds_opt = match creds_res {
        Ok(c) => c,
        Err(e) => return core_err_to_response(e),
    };
    let Some(creds) = creds_opt else {
        return core_err_to_response(CoreError::new(
            ErrorCode::SyncOffline,
            "device management requires a configured cloud sync relay",
            "Run 'mynote device bootstrap --url <https://...>' first",
        ));
    };
    let client = match RelayClient::from_credentials(&creds) {
        Ok(c) => c,
        Err(e) => return core_err_to_response(e),
    };

    let res: Result<serde_json::Value, CoreError> = match pending.action.as_str() {
        "add" => {
            async {
                let name = pending.device_name.as_deref().unwrap_or("device");
                let scope_str = pending.scope.as_deref().unwrap_or("read-write");
                let parsed_scope = DeviceScope::from_str(scope_str)?;
                let clip_key_opt = match parsed_scope {
                    DeviceScope::ClipWrite | DeviceScope::ReadClip => {
                        let (ck, key, _gen) = ensure_clip_key_with_mutex(&state.store, &client).await?;
                        Some((ck, key))
                    }
                    DeviceScope::ReadWrite => state
                        .store
                        .lock()
                        .unwrap()
                        .unwrap_local_clip_key()?
                        .map(|(ck, key, _)| (ck, key)),
                    DeviceScope::Read => None,
                };
                let smks = match parsed_scope {
                    DeviceScope::ClipWrite => Vec::new(),
                    _ => state.store.lock().unwrap().current_smks_for_pairing(),
                };
                let ticket = client
                    .create_pairing_ticket(name, parsed_scope.as_str(), smks, clip_key_opt)
                    .await?;
                let qr_svg = render_svg_qr(&ticket.pairing_code)?;
                Ok(serde_json::json!({
                    "action": "add",
                    "device_id": ticket.device_id,
                    "scope": ticket.scope,
                    "expires_at_ms": ticket.expires_at_ms,
                    "pairing_code": ticket.pairing_code,
                    "qr_svg": qr_svg,
                }))
            }
            .await
        }

        "refresh" => {
            async {
                let target_id = pending.device_id.as_deref().unwrap_or_default();
                let remote_devs = client.list_devices().await?;
                let target_scope = remote_devs
                    .iter()
                    .find(|d| d.device_id == target_id)
                    .map(|d| d.scope.clone())
                    .or_else(|| pending.scope.clone())
                    .unwrap_or_else(|| "read-write".to_string());
                let clip_key_opt = match target_scope.as_str() {
                    "clip-write" | "read+clip" | "read-write" => {
                        let (ck, key, _gen) = ensure_clip_key_with_mutex(&state.store, &client).await?;
                        Some((ck, key))
                    }
                    "read" => None,
                    _ => state
                        .store
                        .lock()
                        .unwrap()
                        .unwrap_local_clip_key()?
                        .map(|(ck, key, _)| (ck, key)),
                };
                let smks = if target_scope == "clip-write" {
                    Vec::new()
                } else {
                    state.store.lock().unwrap().current_smks_for_pairing()
                };
                let ticket = client
                    .create_refresh_ticket_with_clip(target_id, &target_scope, smks, clip_key_opt)
                    .await?;
                let qr_svg = render_svg_qr(&ticket.pairing_code)?;
                Ok(serde_json::json!({
                    "action": "refresh",
                    "device_id": ticket.device_id,
                    "scope": target_scope,
                    "expires_at_ms": ticket.expires_at_ms,
                    "pairing_code": ticket.pairing_code,
                    "qr_svg": qr_svg,
                }))
            }
            .await
        }

        "revoke" | "cancel_ticket" => {
            async {
                let target_id = pending.device_id.as_deref().unwrap_or_default();
                let target_scope = match pending.scope.clone() {
                    Some(s) => Some(s),
                    None => client
                        .list_devices()
                        .await
                        .ok()
                        .and_then(|devs| devs.into_iter().find(|d| d.device_id == target_id))
                        .map(|d| d.scope),
                };
                let receipt = client
                    .revoke_device_with_options(target_id, pending.confirm_self)
                    .await?;
                let recommended_followup = compute_recommended_followup(
                    pending.action == "cancel_ticket" || receipt.cancelled_pending_claim,
                    pending.reason.as_deref(),
                    target_scope.as_deref(),
                );
                if !receipt.cancelled_pending_claim && receipt.device_id == current_device_id {
                    state.handle_device_revoked("this desktop device was revoked");
                }
                Ok(serde_json::json!({
                    "action": pending.action,
                    "device_id": receipt.device_id,
                    "cancelled_pending_claim": receipt.cancelled_pending_claim,
                    "revoked_at_ms": receipt.revoked_at_ms,
                    "recommended_followup": recommended_followup,
                }))
            }
            .await
        }

        "rename" => {
            async {
                let target_id = pending.device_id.as_deref().unwrap_or_default();
                let new_name = pending.device_name.as_deref().unwrap_or_default();
                let updated = client.rename_device(target_id, new_name).await?;
                Ok(serde_json::json!({
                    "action": "rename",
                    "device_id": target_id,
                    "device_name": updated,
                }))
            }
            .await
        }

        _ => Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "unknown prepared device action",
            "Re-prepare the action in the desktop UI",
        )),
    };

    match res {
        Ok(val) => {
            let store = state.store.lock().unwrap();
            client.flush_hints_to_store(&store);
            drop(store);
            ok_json(val)
        }
        Err(e) => {
            state.handle_relay_error(&e, Some(&client));
            core_err_to_response(e)
        }
    }
}

#[derive(Deserialize)]
pub(super) struct LocalSpaceCreateBody {
    confirm_nonce: String,
    invite_code: String,
    device_name: Option<String>,
}

/// `POST /v1/local/space/create` (`docs/interface-contracts.md` §3.2, `F-MT-01`):
/// Binds the current unbound local store (including any offline blocks already written!) to an
/// invited cloud space using its persisted `space_owner_pk` and hot-starts cloud sync via `creds_tx`.
pub(super) async fn handle_space_create(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(body): Json<LocalSpaceCreateBody>,
) -> Response {
    let session = extract_session_cookie_from_headers(&headers).unwrap_or_default();
    let Some(pending) = state.consume_device_confirm_nonce(&body.confirm_nonce, &session) else {
        return core_err_to_response(CoreError::new(
            ErrorCode::UiConfirmationRequired,
            "missing, expired, or already-used space confirmation nonce",
            "Call POST /v1/local/devices/actions/prepare with action='space_create' first",
        ));
    };
    if pending.action != "space_create" {
        return core_err_to_response(CoreError::new(
            ErrorCode::UiConfirmationRequired,
            "confirmation nonce was not prepared for 'space_create'",
            "Call POST /v1/local/devices/actions/prepare with action='space_create'",
        ));
    }

    let dev_name =
        match default_daemon_device_name(body.device_name.as_deref().or(pending.device_name.as_deref())) {
            Ok(n) => n,
            Err(e) => return core_err_to_response(e),
        };
    let invite_code = Zeroizing::new(body.invite_code);

    let _sf = state.sync_lock.lock().await;
    let _cf = state.clip_sync_lock.lock().await;

    let (already_bound, device_id, owner_pk_opt) = {
        let store = state.store.lock().unwrap();
        let bound = store.get_local_meta("sync_url").is_some()
            || store.is_device_revoked()
            || store.load_credentials().ok().flatten().is_some();
        (bound, store.device_id().clone(), store.space_owner_pk_hex())
    };
    if already_bound {
        return api_err_response(
            StatusCode::CONFLICT,
            &CoreError::new(
                ErrorCode::InvalidArgument,
                "this local vault is already bound to a cloud sync space",
                "Open Devices & Sync to inspect or manage the current space",
            ),
        );
    }
    let Some(owner_pk_hex) = owner_pk_opt else {
        return core_err_to_response(CoreError::new(
            ErrorCode::KeyMissing,
            "local vault is missing space_owner_pk",
            "Run 'mynote recovery drill' once with your 24-word recovery bundle to backfill space_owner_pk",
        ));
    };

    let (receipt, creds) =
        match RelayClient::create_space(&invite_code, &device_id, &dev_name, &owner_pk_hex).await {
            Ok(v) => v,
            Err(e) => return core_err_to_response(e),
        };
    drop(invite_code);

    let recovery_words_once = {
        let mut store = state.store.lock().unwrap();
        if let Err(e) = store.bind_invited_space(&receipt.space_id, &receipt.space_locator, &creds) {
            return core_err_to_response(e);
        }
        store.initial_recovery_words.take().map(Zeroizing::new)
    };

    drop(_cf);
    drop(_sf);

    if state.enable_cloud_sync {
        let _ = state.creds_tx.send(Some(creds.clone()));
    }
    let _ = state.run_cloud_sync_now().await;
    let _ = state.pull_cloud_clips(false).await;
    state.spawn_clip_blob_prefetch();
    state.broadcast_buffers_snapshot(Vec::new());
    state.broadcast_sync_and_trash();

    #[derive(serde::Serialize)]
    struct LocalSpaceCreatePayload<'a> {
        space_id: &'a str,
        space_locator: &'a str,
        device_id: &'a str,
        scope: &'a str,
        epoch: &'a str,
        sync_url: &'a str,
        space_quota: &'a Option<crate::sync_client::SpaceQuotaDto>,
        #[serde(skip_serializing_if = "Option::is_none")]
        recovery_words: Option<&'a str>,
    }
    #[derive(serde::Serialize)]
    struct Envelope<'a> {
        ok: bool,
        data: LocalSpaceCreatePayload<'a>,
        error: Option<()>,
    }

    let env = Envelope {
        ok: true,
        data: LocalSpaceCreatePayload {
            space_id: &receipt.space_id,
            space_locator: &receipt.space_locator,
            device_id: &receipt.device_id,
            scope: &receipt.scope,
            epoch: &receipt.epoch,
            sync_url: &receipt.sync_url,
            space_quota: &receipt.space_quota,
            recovery_words: recovery_words_once.as_deref().map(String::as_str),
        },
        error: None,
    };
    let body_bytes = match serde_json::to_vec(&env) {
        Ok(b) => b,
        Err(e) => {
            return core_err_to_response(CoreError::new(
                ErrorCode::IntegrityError,
                e.to_string(),
                "encode space create response",
            ));
        }
    };
    drop(recovery_words_once);
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        body_bytes,
    )
        .into_response()
}

#[derive(Deserialize)]
pub(super) struct LocalSpaceClaimBody {
    confirm_nonce: String,
    pairing_code: String,
}

/// `POST /v1/local/space/claim` (`docs/interface-contracts.md` §3.2, `F-MT-01`, `SEC-MT-04` ②):
/// Strictly enforces `UnclaimedFresh == true` (409 `INVALID_ARGUMENT` if local notes exist),
/// creates `backups/pre-join-<ts>.db` via `VACUUM INTO`, atomically swaps the store in-process,
/// and hot-starts cloud sync via `creds_tx`.
pub(super) async fn handle_space_claim(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(body): Json<LocalSpaceClaimBody>,
) -> Response {
    let session = extract_session_cookie_from_headers(&headers).unwrap_or_default();
    let Some(pending) = state.consume_device_confirm_nonce(&body.confirm_nonce, &session) else {
        return core_err_to_response(CoreError::new(
            ErrorCode::UiConfirmationRequired,
            "missing, expired, or already-used space confirmation nonce",
            "Call POST /v1/local/devices/actions/prepare with action='space_claim' first",
        ));
    };
    if pending.action != "space_claim" {
        return core_err_to_response(CoreError::new(
            ErrorCode::UiConfirmationRequired,
            "confirmation nonce was not prepared for 'space_claim'",
            "Call POST /v1/local/devices/actions/prepare with action='space_claim'",
        ));
    }

    let pairing_code = Zeroizing::new(body.pairing_code);
    if let Err(e) = decode_pairing_code(&pairing_code) {
        return core_err_to_response(e);
    }

    let _sf = state.sync_lock.lock().await;
    let _cf = state.clip_sync_lock.lock().await;

    let (is_fresh, data_dir) = {
        let store = state.store.lock().unwrap();
        (store.is_unclaimed_fresh(), store.data_dir().to_path_buf())
    };
    if !is_fresh {
        return api_err_response(
            StatusCode::CONFLICT,
            &CoreError::new(
                ErrorCode::InvalidArgument,
                "local store already contains notes or sync configuration; refusing to overwrite",
                "Export your local notes or start with a fresh data directory before joining another space",
            ),
        );
    }

    let claimed = match RelayClient::claim_pairing_payload(&pairing_code).await {
        Ok(c) => c,
        Err(e) => return core_err_to_response(e),
    };
    drop(pairing_code);

    if claimed.kind != "add" || claimed.scope != "read-write" {
        if let Some(tok) = claimed.payload.device_token.as_deref() {
            RelayClient::best_effort_cleanup_uninstalled_claim(
                &claimed.payload.sync_url,
                &claimed.code_sync_url,
                claimed.payload.device_id.as_str(),
                tok,
                &data_dir,
            )
            .await;
        }
        return core_err_to_response(CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "desktop space onboarding requires an 'add' pairing ticket with 'read-write' scope (got kind='{}', scope='{}')",
                claimed.kind, claimed.scope
            ),
            "Generate a new 'read-write' desktop pairing ticket on an active desktop",
        ));
    }

    let Some(token) = claimed.payload.device_token.as_deref() else {
        return core_err_to_response(CoreError::new(
            ErrorCode::IntegrityError,
            "pairing payload missing device_token",
            "Generate a fresh pairing code",
        ));
    };

    let swap_res = {
        let mut store = state.store.lock().unwrap();
        let res = store.replace_unclaimed_for_claim(
            now_ms_u64(),
            claimed.payload.device_id.clone(),
            &claimed.payload.smks,
            &claimed.payload.sync_url,
            token,
            &claimed.scope,
        );
        res.and_then(|backup_path| {
            let creds = store.load_credentials()?.ok_or_else(|| {
                CoreError::new(ErrorCode::IntegrityError, "missing saved credentials", "Retry")
            })?;
            Ok((backup_path, creds, store.space_id(), store.space_locator()))
        })
    };

    let (backup_path, new_creds, space_id, space_locator) = match swap_res {
        Ok(v) => v,
        Err(e) => {
            RelayClient::best_effort_cleanup_uninstalled_claim(
                &claimed.payload.sync_url,
                &claimed.code_sync_url,
                claimed.payload.device_id.as_str(),
                token,
                &data_dir,
            )
            .await;
            if e.code() == ErrorCode::InvalidArgument {
                return api_err_response(StatusCode::CONFLICT, &e);
            }
            return core_err_to_response(e);
        }
    };

    drop(_cf);
    drop(_sf);

    if state.enable_cloud_sync {
        let _ = state.creds_tx.send(Some(new_creds.clone()));
    }
    let _ = state.run_cloud_sync_now().await;
    if let Ok(c) = RelayClient::from_credentials(&new_creds) {
        let _ = refresh_clip_key_from_remote_with_mutex(&state.store, &c).await;
    }
    let _ = state.pull_cloud_clips(false).await;
    state.spawn_clip_blob_prefetch();
    state.broadcast_buffers_snapshot(Vec::new());
    state.broadcast_sync_and_trash();

    let backup_file = backup_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(ToString::to_string);
    ok_json(serde_json::json!({
        "device_id": claimed.payload.device_id.as_str(),
        "scope": claimed.scope,
        "space_id": space_id,
        "space_locator": space_locator,
        "sync_url": new_creds.sync_url,
        "smk_generations": claimed.payload.smks.len(),
        "backup_file": backup_file,
    }))
}

#[derive(Deserialize)]
pub(super) struct LocalSpaceRecoverBody {
    confirm_nonce: String,
    space_locator: String,
    recovery_words: String,
    device_name: Option<String>,
    #[serde(default)]
    revoke_existing: bool,
}

/// `POST /v1/local/space/recover` (`docs/interface-contracts.md` §3.2, `F-MT-01`):
/// Strictly enforces `UnclaimedFresh == true` (409 `INVALID_ARGUMENT` if local notes exist),
/// executes Ed25519 challenge-response in `Zeroizing` memory, creates `backups/pre-join-<ts>.db`,
/// atomically swaps the store in-process, and hot-starts cloud sync via `creds_tx`.
pub(super) async fn handle_space_recover(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(body): Json<LocalSpaceRecoverBody>,
) -> Response {
    let words = Zeroizing::new(body.recovery_words);
    let session = extract_session_cookie_from_headers(&headers).unwrap_or_default();
    let Some(pending) = state.consume_device_confirm_nonce(&body.confirm_nonce, &session) else {
        return core_err_to_response(CoreError::new(
            ErrorCode::UiConfirmationRequired,
            "missing, expired, or already-used space confirmation nonce",
            "Call POST /v1/local/devices/actions/prepare with action='space_recover' first",
        ));
    };
    if pending.action != "space_recover" {
        return core_err_to_response(CoreError::new(
            ErrorCode::UiConfirmationRequired,
            "confirmation nonce was not prepared for 'space_recover'",
            "Call POST /v1/local/devices/actions/prepare with action='space_recover'",
        ));
    }

    let locator = match mynote_core::space::decode_space_locator(&body.space_locator) {
        Ok(l) => l,
        Err(e) => return core_err_to_response(e),
    };
    let dev_name =
        match default_daemon_device_name(body.device_name.as_deref().or(pending.device_name.as_deref())) {
            Ok(n) => n,
            Err(e) => return core_err_to_response(e),
        };
    let kp = match RecoveryKeypair::from_mnemonic_words(&words) {
        Ok(k) => k,
        Err(e) => return core_err_to_response(e),
    };
    let signer = match mynote_core::space::SpaceOwnerSigner::from_mnemonic_words(&words) {
        Ok(s) => s,
        Err(e) => return core_err_to_response(e),
    };
    drop(words);

    let _sf = state.sync_lock.lock().await;
    let _cf = state.clip_sync_lock.lock().await;

    if !state.store.lock().unwrap().is_unclaimed_fresh() {
        return api_err_response(
            StatusCode::CONFLICT,
            &CoreError::new(
                ErrorCode::InvalidArgument,
                "local store already contains notes or sync configuration; refusing space recovery overwrite",
                "Export your local notes or start with a fresh data directory for space recovery",
            ),
        );
    }

    let mut dev_rnd = [0u8; 10];
    let mut tok_rnd = Zeroizing::new([0u8; 32]);
    if let Err(e) = getrandom::fill(&mut dev_rnd).and_then(|()| getrandom::fill(tok_rnd.as_mut())) {
        return core_err_to_response(CoreError::new(
            ErrorCode::IntegrityError,
            format!("OS CSPRNG failure: {e}"),
            "Check system entropy",
        ));
    }
    let new_device_id = DeviceId::from_random_bytes(dev_rnd);
    let space_enum = mynote_core::space::SpaceId::Invited(locator.space_id.clone());
    let device_token = mynote_core::space::format_device_token(&space_enum, &tok_rnd);
    let token_hash = sha256_hex(&device_token);
    let revoke_existing = body.revoke_existing || pending.confirm_self;

    let chal = match RelayClient::request_space_recover_challenge(&locator.u, &locator.space_id).await {
        Ok(c) => c,
        Err(e) => return core_err_to_response(e),
    };
    let sig = signer.sign_recover_challenge(
        locator.space_id.as_str(),
        &chal.challenge_id,
        &chal.challenge_nonce_hex,
        new_device_id.as_str(),
        &token_hash,
        revoke_existing,
    );
    drop(signer);

    let boot = match RelayClient::recover_space_bootstrap(
        &locator.u,
        &locator.space_id,
        &chal.challenge_id,
        &new_device_id,
        &dev_name,
        &token_hash,
        revoke_existing,
        &sig,
    )
    .await
    {
        Ok(b) => b,
        Err(e) => return core_err_to_response(e),
    };

    let client = match RelayClient::new(&boot.sync_url, Some(device_token.clone())) {
        Ok(c) => c,
        Err(e) => return core_err_to_response(e),
    };
    let (_records, _marks, remote_keyring, remote_vh) = match client.fetch_remote_keys().await {
        Ok(v) => v,
        Err(e) => return core_err_to_response(e),
    };
    let remote_clip = client.fetch_remote_clip_key().await.ok().flatten();

    type UnsealedRecoveryKeyring = (u32, Vec<u8>, Vec<(SmkKid, Zeroizing<[u8; 32]>)>, SmkKid);
    let unsealed_res: Result<UnsealedRecoveryKeyring, CoreError> = (|| match remote_keyring {
        Some((gen, blob)) => {
            let kr: mynote_core::crypto::RecoveryKeyringV1 = rmp_serde::from_slice(&blob).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("corrupt remote RecoveryKeyringV1: {e}"),
                    "Check relay key_material",
                )
            })?;
            let unsealed = kp.unseal_all_smks(&kr)?;
            Ok((gen, blob, unsealed, kr.current_smk_kid))
        }
        None => {
            let now = now_ms_u64();
            let mut r10 = [0u8; 10];
            let mut r32 = Zeroizing::new([0u8; 32]);
            let mut eph = [0u8; 32];
            let mut nonce = [0u8; 24];
            getrandom::fill(&mut r10)
                .and_then(|()| getrandom::fill(r32.as_mut()))
                .and_then(|()| getrandom::fill(&mut eph))
                .and_then(|()| getrandom::fill(&mut nonce))
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, format!("CSPRNG: {e}"), "Retry"))?;
            let smk1_kid = SmkKid::from_ulid(Ulid::from_parts(now, r10));
            let sealed1 = mynote_core::crypto::seal_mnrs(
                &kp.recovery_pk,
                mynote_core::crypto::MNRS_KIND_SMK,
                smk1_kid.as_bytes(),
                &r32,
                eph,
                nonce,
            )?;
            let kr = mynote_core::crypto::RecoveryKeyringV1 {
                v: 1,
                recovery_kid: kp.recovery_kid,
                recovery_pk: kp.recovery_pk,
                keyring_gen: 1,
                current_smk_kid: smk1_kid,
                smk_entries: vec![sealed1],
            };
            let blob = rmp_serde::to_vec_named(&kr)
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "encode keyring"))?;
            Ok((1u32, blob, vec![(smk1_kid, r32)], smk1_kid))
        }
    })();

    let (kr_gen, kr_blob, unsealed_smks, current_smk_kid) = match unsealed_res {
        Ok(v) => v,
        Err(e) => return core_err_to_response(e),
    };
    let canonical_locator = match mynote_core::space::encode_space_locator(&boot.sync_url, &locator.space_id)
    {
        Ok(l) => l,
        Err(e) => return core_err_to_response(e),
    };
    let owner_pk_hex = kp.owner_pk_hex();
    let vh_ref = remote_vh.as_ref().map(|(g, b)| (*g, b.as_slice()));
    let ck_ref = remote_clip.as_ref().map(|(g, b)| (*g, b.as_slice()));

    let swap_res = {
        let mut store = state.store.lock().unwrap();
        let res = store.replace_unclaimed_for_space_recovery(
            now_ms_u64(),
            mynote_store::SpaceRecoveryInitInput {
                device_id: new_device_id,
                space_id: &boot.space_id,
                space_locator: &canonical_locator,
                owner_pk_hex: &owner_pk_hex,
                sync_url: &boot.sync_url,
                device_token: &device_token,
                keyring_gen: kr_gen,
                keyring_blob: &kr_blob,
                vault_header: vh_ref,
                clip_key_material: ck_ref,
                unsealed_smks: &unsealed_smks,
                current_smk_kid,
            },
        );
        res.and_then(|backup_path| {
            let creds = store.load_credentials()?.ok_or_else(|| {
                CoreError::new(ErrorCode::IntegrityError, "missing saved credentials", "Retry")
            })?;
            Ok((backup_path, creds))
        })
    };

    let (backup_path, new_creds) = match swap_res {
        Ok(v) => v,
        Err(e) => {
            if e.code() == ErrorCode::InvalidArgument {
                return api_err_response(StatusCode::CONFLICT, &e);
            }
            return core_err_to_response(e);
        }
    };

    drop(_cf);
    drop(_sf);

    if state.enable_cloud_sync {
        let _ = state.creds_tx.send(Some(new_creds));
    }
    let _ = state.run_cloud_sync_now().await;
    let _ = state.pull_cloud_clips(false).await;
    state.spawn_clip_blob_prefetch();
    state.broadcast_buffers_snapshot(Vec::new());
    state.broadcast_sync_and_trash();

    let backup_file = backup_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(ToString::to_string);
    ok_json(serde_json::json!({
        "space_id": boot.space_id,
        "space_locator": canonical_locator,
        "device_id": boot.device_id,
        "scope": boot.scope,
        "epoch": boot.epoch,
        "sync_url": boot.sync_url,
        "unsealed_generations": unsealed_smks.len(),
        "backup_file": backup_file,
    }))
}
