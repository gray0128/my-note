//! Local Daemon explicit upgrade endpoints (`D13` / `ADR-09`).
//!
//! Security invariants:
//! - Never accepts a caller-supplied `base_url` over HTTP.
//! - `POST /v1/local/upgrade/commit` requires a 60-second single-use `confirm_nonce`
//!   bound to the caller's `HttpOnly` session cookie (`428 UI_CONFIRMATION_REQUIRED`).
//! - Downloads and verifies `SHA256SUMS.txt` (plus optional compile-time-pinned Ed25519
//!   signature) BEFORE spawning the detached out-of-process installer.

use super::*;
use crate::upgrade::{
    compiled_signing_pubkey_b64, inspect_install_environment, is_job_active, normalize_release_tag, now_ms,
    read_upgrade_status, release_notes_url, spawn_detached_staged_upgrade, stage_verified_installer,
    upgrade_status_path, UpgradeJobPhase, VerificationMode, DEFAULT_RELEASES_BASE_URL,
};
use mynote_core::semver_cmp;
use std::cmp::Ordering;
use std::path::PathBuf;

const UPGRADE_CONFIRM_TTL: Duration = Duration::from_secs(60);
const SUCCEEDED_JOB_DISPLAY_TTL_MS: i64 = 10 * 60 * 1000;

#[derive(Clone, Debug)]
pub struct PendingUpgradeAction {
    pub target_version: String,
    pub target_tag: String,
    pub bin_dir: PathBuf,
    pub macos_app_present: bool,
    pub verification_mode: VerificationMode,
    pub session_token: String,
    pub created_at: Instant,
}

#[derive(Default)]
pub struct DaemonUpgradeRuntime {
    pub nonces: Mutex<HashMap<String, PendingUpgradeAction>>,
}

impl DaemonState {
    /// Enforce D13 `426 CLIENT_UPGRADE_REQUIRED` desktop circuit-breaker (`ADR-09`, D13):
    /// Persists `upgrade_required_min_version` in `local_meta` while NEVER erasing `device_token`,
    /// halts Cloud WS reconnects via `creds_tx`, pauses background sync/clip loops, and broadcasts
    /// `sync_status` (`state: "upgrade_required"`) + `alert` (`code: "CLIENT_UPGRADE_REQUIRED"`).
    pub fn handle_upgrade_required(&self, min_ver: Option<&str>, latest_ver: Option<&str>, message: &str) {
        let (eff_min, eff_latest) = {
            let store = self.store.lock().unwrap();
            let _ = store.record_remote_version_hints(min_ver, latest_ver);
            let _ = store.mark_upgrade_required(min_ver);
            (
                store.is_upgrade_required().or_else(|| store.remote_min_version()),
                store.remote_latest_version(),
            )
        };
        if self.creds_tx.borrow().is_some() {
            let _ = self.creds_tx.send(None);
        }
        self.broadcast_sync_and_trash();
        self.broadcast_json(serde_json::json!({
            "type": "alert",
            "code": "CLIENT_UPGRADE_REQUIRED",
            "details": {
                "message": message,
                "min_version": eff_min,
                "latest_version": eff_latest,
            }
        }));
    }

    pub fn issue_upgrade_confirm_nonce(&self, pending: PendingUpgradeAction) -> Result<String, CoreError> {
        let mut raw = [0u8; 24];
        getrandom::fill(&mut raw)
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, format!("CSPRNG failed: {e}"), "Retry"))?;
        let nonce = hex_encode(&raw);
        let mut guard = self.upgrade.nonces.lock().unwrap();
        let now = Instant::now();
        guard.retain(|_, item| now.duration_since(item.created_at) <= UPGRADE_CONFIRM_TTL);
        guard.insert(nonce.clone(), pending);
        Ok(nonce)
    }

    pub fn consume_upgrade_confirm_nonce(
        &self,
        nonce: &str,
        session_token: &str,
    ) -> Option<PendingUpgradeAction> {
        let mut guard = self.upgrade.nonces.lock().unwrap();
        let now = Instant::now();
        guard.retain(|_, item| now.duration_since(item.created_at) <= UPGRADE_CONFIRM_TTL);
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

pub(super) fn upgrade_routes() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/v1/local/upgrade/status", get(handle_upgrade_status))
        .route("/v1/local/upgrade/prepare", post(handle_upgrade_prepare))
        .route("/v1/local/upgrade/commit", post(handle_upgrade_commit))
}

async fn handle_upgrade_status(State(state): State<Arc<DaemonState>>) -> Response {
    let (data_dir, latest_client_version, min_client_version, update_available, upgrade_required) = {
        let store = state.store.lock().unwrap();
        (
            store.data_dir().to_path_buf(),
            store.remote_latest_version(),
            store.remote_min_version().or_else(|| store.is_upgrade_required()),
            store.is_update_available(),
            store.is_upgrade_required().is_some(),
        )
    };
    let env_info = inspect_install_environment(None);
    let job = read_upgrade_status(&data_dir).filter(|j| {
        if j.phase != UpgradeJobPhase::Succeeded {
            return true;
        }
        let cur_v = env_info.current_version.trim_start_matches('v');
        let tgt_v = j.target_version.trim_start_matches('v');
        let version_matches = semver_cmp(cur_v, tgt_v) == Some(Ordering::Equal);
        let age_ms = now_ms().saturating_sub(j.finished_at_ms.unwrap_or(j.updated_at_ms));
        let stale = !version_matches
            || (!update_available && !upgrade_required && age_ms > SUCCEEDED_JOB_DISPLAY_TTL_MS);
        if stale {
            let _ = std::fs::remove_file(upgrade_status_path(&data_dir));
            return false;
        }
        true
    });
    let release_url = release_notes_url(latest_client_version.as_deref());
    ok_json(serde_json::json!({
        "current_version": env_info.current_version,
        "latest_client_version": latest_client_version,
        "min_client_version": min_client_version,
        "update_available": update_available,
        "upgrade_required": upgrade_required,
        "platform": env_info.platform,
        "arch": env_info.arch,
        "exe_path": env_info.exe_path,
        "bin_dir": env_info.bin_dir,
        "management": env_info.management,
        "can_self_upgrade": env_info.can_self_upgrade,
        "cannot_upgrade_reason": env_info.cannot_upgrade_reason,
        "recommended_command": env_info.recommended_command,
        "macos_app_present": env_info.macos_app_present,
        "verification_mode": env_info.verification_mode,
        "release_url": release_url,
        "job": job,
    }))
}

#[derive(Deserialize)]
struct UpgradePrepareBody {
    #[serde(default)]
    target_version: Option<String>,
}

async fn handle_upgrade_prepare(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    body: Option<Json<UpgradePrepareBody>>,
) -> Response {
    let session_token = extract_session_cookie_from_headers(&headers).unwrap_or_default();
    let (data_dir, hinted_latest) = {
        let store = state.store.lock().unwrap();
        (store.data_dir().to_path_buf(), store.remote_latest_version())
    };
    let env_info = inspect_install_environment(None);
    if !env_info.can_self_upgrade {
        return core_err_to_response(
            CoreError::new(
                ErrorCode::InvalidArgument,
                env_info
                    .cannot_upgrade_reason
                    .clone()
                    .unwrap_or_else(|| "this installation cannot self-upgrade".to_string()),
                env_info.recommended_command.clone(),
            )
            .with_details(serde_json::json!({
                "management": env_info.management,
                "recommended_command": env_info.recommended_command,
            })),
        );
    }

    if let Some(active) = read_upgrade_status(&data_dir).filter(is_job_active) {
        return core_err_to_response(CoreError::new(
            ErrorCode::ConflictPresent,
            format!(
                "an upgrade job ({}) to v{} is already running",
                active.job_id, active.target_version
            ),
            "Wait for the active upgrade to finish before starting another",
        ));
    }

    let raw_target = body
        .and_then(|Json(b)| b.target_version)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or(hinted_latest);
    let Some(target_candidate) = raw_target else {
        return core_err_to_response(CoreError::new(
            ErrorCode::InvalidArgument,
            "no target release version is available",
            "Sync once to receive X-MyNote-Latest-Version or run 'mynote upgrade' in terminal",
        ));
    };

    let (target_version, target_tag) = match normalize_release_tag(&target_candidate) {
        Ok(v) => v,
        Err(e) => return core_err_to_response(e),
    };
    if semver_cmp(&target_version, &env_info.current_version) != Some(Ordering::Greater) {
        return core_err_to_response(CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "target version v{target_version} is not newer than current version v{}",
                env_info.current_version
            ),
            "Only forward upgrades are permitted from the desktop UI",
        ));
    }

    let summary = format!(
        "Upgrade v{} -> v{} in {} ({:?})",
        env_info.current_version, target_version, env_info.bin_dir, env_info.verification_mode
    );
    let pending = PendingUpgradeAction {
        target_version: target_version.clone(),
        target_tag,
        bin_dir: PathBuf::from(&env_info.bin_dir),
        macos_app_present: env_info.macos_app_present,
        verification_mode: env_info.verification_mode,
        session_token,
        created_at: Instant::now(),
    };
    let nonce = match state.issue_upgrade_confirm_nonce(pending) {
        Ok(n) => n,
        Err(e) => return core_err_to_response(e),
    };
    let expires_in_ms = UPGRADE_CONFIRM_TTL.as_millis() as i64;
    ok_json(serde_json::json!({
        "confirm_nonce": nonce,
        "expires_in_ms": expires_in_ms,
        "expires_at_ms": now_ms().saturating_add(expires_in_ms),
        "current_version": env_info.current_version,
        "target_version": target_version,
        "verification_mode": env_info.verification_mode,
        "bin_dir": env_info.bin_dir,
        "will_restart_daemon": true,
        "will_restart_desktop": true,
        "summary": summary,
    }))
}

#[derive(Deserialize)]
struct UpgradeCommitBody {
    confirm_nonce: String,
}

async fn handle_upgrade_commit(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(body): Json<UpgradeCommitBody>,
) -> Response {
    let session = extract_session_cookie_from_headers(&headers).unwrap_or_default();
    let Some(pending) = state.consume_upgrade_confirm_nonce(&body.confirm_nonce, &session) else {
        return core_err_to_response(CoreError::new(
            ErrorCode::UiConfirmationRequired,
            "missing, expired, or already-used upgrade confirmation nonce",
            "Call POST /v1/local/upgrade/prepare and confirm inside the desktop UI",
        ));
    };

    let data_dir = {
        let store = state.store.lock().unwrap();
        store.data_dir().to_path_buf()
    };
    let base_url = std::env::var("MYNOTE_UPGRADE_BASE_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_RELEASES_BASE_URL.to_string());
    let no_restart = std::env::var("MYNOTE_UPGRADE_NO_RESTART")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let staged = match stage_verified_installer(
        &base_url,
        &pending.target_tag,
        env!("CARGO_PKG_VERSION"),
        &pending.bin_dir,
        &data_dir,
        pending.macos_app_present,
        no_restart,
        true,
        true,
        false,
        compiled_signing_pubkey_b64(),
    )
    .await
    {
        Ok(s) => s,
        Err(e) => return core_err_to_response(e),
    };

    let job = match spawn_detached_staged_upgrade(&staged, env!("CARGO_PKG_VERSION")) {
        Ok(j) => j,
        Err(e) => return core_err_to_response(e),
    };

    state.broadcast_json(serde_json::json!({
        "type": "upgrade_status",
        "job": job,
    }));

    ok_json(job)
}
