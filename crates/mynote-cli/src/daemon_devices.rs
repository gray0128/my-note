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
use crate::sync_client::{ensure_clip_key_with_mutex, hex_encode, render_svg_qr, RelayClient};
use mynote_core::ids::DeviceId;
use mynote_core::model::DeviceScope;
use std::str::FromStr;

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

/// `GET /v1/local/devices` (`docs/interface-contracts.md` §3.2):
/// Proxies cloud `GET /v1/devices` and merges local context without EVER exposing `device_token`.
pub(super) async fn handle_list_devices(State(state): State<Arc<DaemonState>>) -> Response {
    let local_ctx = {
        let store = state.store.lock().unwrap();
        let current_device_id = store.device_id().to_string();
        let space_id = store
            .get_local_meta("space_id")
            .unwrap_or_else(|| "primary".to_string());
        let space_locator = store.get_local_meta("space_locator");
        let sync_url = store
            .get_local_meta("sync_url")
            .or_else(|| store.get_local_meta("last_sync_url"));
        let sync_state = store.sync_state_label().to_string();
        let revoked_at_ms = store.device_revoked_at_ms();
        let unclaimed_fresh = store.is_unclaimed_fresh();
        let creds_res = if revoked_at_ms.is_some() {
            Ok(None)
        } else {
            store.load_credentials()
        };
        (
            current_device_id,
            space_id,
            space_locator,
            sync_url,
            sync_state,
            revoked_at_ms,
            unclaimed_fresh,
            creds_res,
        )
    };

    let (
        current_device_id,
        space_id,
        space_locator,
        sync_url,
        sync_state,
        revoked_at_ms,
        unclaimed_fresh,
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
                "sync_url": sync_url,
                "sync_state": "device_revoked",
                "device_revoked_at_ms": rev_ms,
                "unclaimed_fresh": unclaimed_fresh,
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
                "sync_url": sync_url,
                "sync_state": sync_state,
                "unclaimed_fresh": unclaimed_fresh,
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
                if d.device_id == current_device_id {
                    d.is_current = true;
                }
            }
            let refreshed_sync_state = state.store.lock().unwrap().sync_state_label().to_string();
            ok_json(serde_json::json!({
                "current_device_id": current_device_id,
                "space_id": space_id,
                "space_locator": space_locator,
                "sync_url": creds.sync_url,
                "sync_state": refreshed_sync_state,
                "unclaimed_fresh": unclaimed_fresh,
                "devices": resp.devices,
                "space_quota": resp.space_quota,
            }))
        }
        Err(e) => {
            if e.code() == ErrorCode::DeviceRevoked {
                state.handle_device_revoked(e.message());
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

    let validated: Result<(PendingDeviceAction, serde_json::Value), CoreError> = (|| match action.as_str() {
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
        other => Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("unsupported device action '{other}'"),
            "Use 'add', 'refresh', 'revoke', 'cancel_ticket', or 'rename'",
        )),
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
                    "clip-write" | "read+clip" => {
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
        Ok(val) => ok_json(val),
        Err(e) => {
            if e.code() == ErrorCode::DeviceRevoked {
                state.handle_device_revoked(e.message());
            }
            core_err_to_response(e)
        }
    }
}
