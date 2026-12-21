//! Explicit, verified, detached out-of-process upgrader (`D13` / `ADR-09`).
//!
//! Security & non-destructive invariants:
//! - Zero background silent updates or GitHub polling.
//! - Compile-time-pinned Ed25519 signature (`MYNOTE_RELEASE_SIGNING_PUBKEY_B64`) over
//!   `SHA256SUMS.txt` is strictly enforced whenever configured (zero downgrade fallback).
//! - Release script SHA-256 must match `SHA256SUMS.txt` exactly before writing/executing.
//! - Package-manager-owned paths (Homebrew Cellar, read-only system/AUR paths, Cargo `target/`)
//!   refuse direct binary replacement and return the exact manager upgrade command.
//! - `mynote version` and `mynote upgrade --check` never create `mynote.db`.

#[path = "upgrade_stage.rs"]
mod upgrade_stage;

pub use upgrade_stage::{
    build_upgrade_http_client, handle_upgrade_cli, handle_version, resolve_latest_tag_remote,
    spawn_detached_staged_upgrade, stage_verified_installer, StagedUpgrade,
};

use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::is_valid_semver;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_RELEASES_BASE_URL: &str = "https://github.com/gray0128/my-note/releases";
pub const DEFAULT_RELEASES_API_LATEST: &str = "https://api.github.com/repos/gray0128/my-note/releases/latest";

pub(crate) const ALLOWED_REDIRECT_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "api.github.com",
];
const ACTIVE_JOB_STALE_MS: i64 = 5 * 60 * 1000;
const STATUS_FILE_NAME: &str = "upgrade-status.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallManagement {
    DirectUserInstall,
    HomebrewFormula,
    HomebrewCask,
    ArchAurPackage,
    ReadOnlySystemPath,
    DevCargoBuild,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerificationMode {
    #[serde(rename = "ed25519_sha256")]
    Ed25519AndSha256,
    #[serde(rename = "https_sha256")]
    HttpsSha256Only,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallEnvironment {
    pub current_version: String,
    pub platform: String,
    pub arch: String,
    pub exe_path: String,
    pub bin_dir: String,
    pub management: InstallManagement,
    pub can_self_upgrade: bool,
    pub cannot_upgrade_reason: Option<String>,
    pub recommended_command: String,
    pub macos_app_present: bool,
    pub verification_mode: VerificationMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpgradeJobPhase {
    Idle,
    Preparing,
    Downloading,
    Verifying,
    Installing,
    Restarting,
    Succeeded,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeJobStatus {
    pub job_id: String,
    pub phase: UpgradeJobPhase,
    pub from_version: String,
    pub target_version: String,
    pub started_at_ms: i64,
    pub updated_at_ms: i64,
    pub finished_at_ms: Option<i64>,
    pub pid: Option<u32>,
    pub message: String,
    pub log_path: Option<String>,
    pub error: Option<String>,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn platform_upgrade_command(platform: &str) -> &'static str {
    match platform {
        "windows" => {
            r#"powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\upgrade.ps1""#
        }
        _ => "curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh",
    }
}

pub fn release_notes_url(version: Option<&str>) -> String {
    if let Some(raw) = version.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok((_, tag)) = normalize_release_tag(raw) {
            return format!("{DEFAULT_RELEASES_BASE_URL}/tag/{tag}");
        }
    }
    format!("{DEFAULT_RELEASES_BASE_URL}/latest")
}

pub fn compiled_signing_pubkey_b64() -> Option<&'static str> {
    option_env!("MYNOTE_RELEASE_SIGNING_PUBKEY_B64")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn active_verification_mode(pubkey_b64: Option<&str>) -> VerificationMode {
    if pubkey_b64.is_some_and(|s| !s.trim().is_empty()) {
        VerificationMode::Ed25519AndSha256
    } else {
        VerificationMode::HttpsSha256Only
    }
}

pub fn normalize_release_tag(raw: &str) -> Result<(String, String), CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid release version '{raw}'"),
            "Provide a valid SemVer release tag such as v0.7.17",
        ));
    }
    let bare = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if !is_valid_semver(bare) {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid SemVer version '{raw}'"),
            "Provide a valid SemVer release tag such as v0.7.17",
        ));
    }
    let bare_no_build = bare.split('+').next().unwrap_or(bare);
    Ok((bare_no_build.to_string(), format!("v{bare_no_build}")))
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    let norm = host.trim().to_ascii_lowercase();
    norm == "localhost" || norm == "127.0.0.1" || norm == "[::1]" || norm == "::1"
}

pub fn validate_base_url(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let parsed = url::Url::parse(trimmed).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid upgrade base URL '{raw}': {e}"),
            "Use an https:// URL or a loopback http:// URL",
        )
    })?;
    let host = parsed.host_str().unwrap_or_default();
    let allowed = match parsed.scheme() {
        "https" => !host.is_empty(),
        "http" => is_loopback_host(host),
        _ => false,
    };
    if !allowed {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("refusing insecure upgrade base URL '{raw}'"),
            "Only https:// URLs or loopback http:// URLs are permitted",
        ));
    }
    Ok(trimmed.to_string())
}

pub fn parse_sha256sums_strict(sums_text: &str, asset_name: &str) -> Result<String, CoreError> {
    let mut found = Vec::new();
    for raw_line in sums_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(hash_raw), Some(file_raw)) = (parts.next(), parts.next()) else {
            continue;
        };
        let stripped = file_raw.strip_prefix('*').unwrap_or(file_raw);
        let file_norm = stripped.strip_prefix("./").unwrap_or(stripped);
        if file_norm == asset_name {
            let hash_lc = hash_raw.to_ascii_lowercase();
            if hash_lc.len() != 64 || !hash_lc.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("malformed SHA-256 digest for '{asset_name}' in SHA256SUMS.txt"),
                    "Aborting upgrade; existing installation was not modified",
                ));
            }
            found.push(hash_lc);
        }
    }
    if found.len() != 1 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!(
                "expected exactly 1 SHA-256 entry for '{asset_name}' in SHA256SUMS.txt, found {}",
                found.len()
            ),
            "Aborting upgrade; existing installation was not modified",
        ));
    }
    Ok(found.remove(0))
}

pub(crate) fn sha256_hex_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn decode_b64_exact<const N: usize>(raw: &str, label: &str) -> Result<[u8; N], CoreError> {
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("invalid base64 in {label}: {e}"),
                "Aborting upgrade; existing installation was not modified",
            )
        })?;
    if decoded.len() != N {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!("{label} must decode to {N} bytes, got {}", decoded.len()),
            "Aborting upgrade; existing installation was not modified",
        ));
    }
    let mut out = [0u8; N];
    out.copy_from_slice(&decoded);
    Ok(out)
}

pub fn verify_ed25519_sums_signature(
    sums_bytes: &[u8],
    sig_text: &str,
    pubkey_b64: &str,
) -> Result<(), CoreError> {
    let pk_bytes: [u8; 32] = decode_b64_exact(pubkey_b64, "release signing public key")?;
    let sig_bytes: [u8; 64] = decode_b64_exact(sig_text, "SHA256SUMS.txt.sig")?;
    let vk = VerifyingKey::from_bytes(&pk_bytes).map_err(|_| {
        CoreError::new(
            ErrorCode::IntegrityError,
            "invalid Ed25519 release signing public key",
            "Aborting upgrade; existing installation was not modified",
        )
    })?;
    let sig = Signature::from_bytes(&sig_bytes);
    vk.verify_strict(sums_bytes, &sig).map_err(|_| {
        CoreError::new(
            ErrorCode::IntegrityError,
            "Ed25519 signature verification failed for SHA256SUMS.txt",
            "Aborting upgrade; release manifest may be tampered with",
        )
    })
}

fn is_dir_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe = dir.join(format!(".mynote-write-probe-{}-{}", std::process::id(), now_ms()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn resolve_macos_apps_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("MYNOTE_APPLICATIONS_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    PathBuf::from("/Applications")
}

/// Pure classifier for unit/integration tests and runtime inspection.
#[allow(clippy::too_many_arguments)]
pub fn classify_install_environment(
    current_version: &str,
    platform: &str,
    arch: &str,
    raw_exe: &Path,
    canonical_exe: &Path,
    bin_dir_override: Option<&Path>,
    arch_linux_release_exists: bool,
    macos_app_present: bool,
    macos_apps_dir_writable: bool,
    homebrew_cask_present: bool,
    pubkey_b64: Option<&str>,
) -> InstallEnvironment {
    let verification_mode = active_verification_mode(pubkey_b64);
    let fallback_cmd = platform_upgrade_command(platform).to_string();
    let exe_str = canonical_exe.to_string_lossy();
    let raw_str = raw_exe.to_string_lossy();
    let effective_bin_dir = bin_dir_override
        .map(PathBuf::from)
        .or_else(|| raw_exe.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));

    let make_env = |bin_dir: &Path,
                    management: InstallManagement,
                    can: bool,
                    reason: Option<String>,
                    recommended_command: String| InstallEnvironment {
        current_version: current_version.to_string(),
        platform: platform.to_string(),
        arch: arch.to_string(),
        exe_path: raw_exe.display().to_string(),
        bin_dir: bin_dir.display().to_string(),
        management,
        can_self_upgrade: can,
        cannot_upgrade_reason: reason,
        recommended_command,
        macos_app_present,
        verification_mode,
    };

    if let Some(ov) = bin_dir_override {
        let writable = is_dir_writable(ov);
        let mac_ok = !macos_app_present || macos_apps_dir_writable;
        let (mgmt, can, reason) = if !writable {
            (
                InstallManagement::ReadOnlySystemPath,
                false,
                Some(format!("target directory '{}' is not writable", ov.display())),
            )
        } else if !mac_ok {
            (
                InstallManagement::DirectUserInstall,
                false,
                Some("'/Applications' is not writable for updating MyNote.app".to_string()),
            )
        } else {
            (InstallManagement::DirectUserInstall, true, None)
        };
        return make_env(ov, mgmt, can, reason, fallback_cmd);
    }

    if exe_str.contains("/Cellar/")
        || exe_str.contains("/homebrew/Cellar/")
        || exe_str.contains("/linuxbrew/Cellar/")
    {
        let cmd = if homebrew_cask_present {
            "brew upgrade gray0128/tap/mynote && brew upgrade --cask gray0128/tap/mynote-app"
        } else {
            "brew upgrade gray0128/tap/mynote"
        };
        return make_env(
            &effective_bin_dir,
            InstallManagement::HomebrewFormula,
            false,
            Some("Installed via Homebrew; upgrade with Homebrew to keep Cellar links consistent.".into()),
            cmd.into(),
        );
    }

    if platform == "macos" && homebrew_cask_present && raw_str.contains("/Applications/") {
        return make_env(
            &effective_bin_dir,
            InstallManagement::HomebrewCask,
            false,
            Some("MyNote.app is managed by Homebrew Cask; upgrade via Homebrew.".into()),
            "brew upgrade --cask gray0128/tap/mynote-app".into(),
        );
    }

    if exe_str.contains("/target/debug/") || exe_str.contains("/target/release/") {
        return make_env(
            &effective_bin_dir,
            InstallManagement::DevCargoBuild,
            false,
            Some("Running from a local Cargo build directory; rebuild or install a release binary.".into()),
            fallback_cmd,
        );
    }

    if platform == "linux"
        && (exe_str.starts_with("/usr/bin/") || raw_str.starts_with("/usr/bin/"))
        && arch_linux_release_exists
    {
        return make_env(
            &effective_bin_dir,
            InstallManagement::ArchAurPackage,
            false,
            Some("Installed under /usr/bin on Arch Linux (AUR mynote-bin); upgrade via pacman/AUR.".into()),
            "yay -Syu mynote-bin".into(),
        );
    }

    if !is_dir_writable(&effective_bin_dir) {
        return make_env(
            &effective_bin_dir,
            InstallManagement::ReadOnlySystemPath,
            false,
            Some(format!(
                "Install directory '{}' is not writable by the current user.",
                effective_bin_dir.display()
            )),
            fallback_cmd,
        );
    }

    if platform == "macos" && macos_app_present && !macos_apps_dir_writable {
        return make_env(
            &effective_bin_dir,
            InstallManagement::ReadOnlySystemPath,
            false,
            Some("MyNote.app exists in a non-writable Applications directory.".into()),
            fallback_cmd,
        );
    }

    make_env(
        &effective_bin_dir,
        InstallManagement::DirectUserInstall,
        true,
        None,
        fallback_cmd,
    )
}

pub fn inspect_install_environment(bin_dir_override: Option<&Path>) -> InstallEnvironment {
    let env_bin_override = std::env::var("MYNOTE_UPGRADE_BIN_DIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let effective_override = bin_dir_override.or(env_bin_override.as_deref());
    let raw_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("mynote"));
    let canonical_exe = std::fs::canonicalize(&raw_exe).unwrap_or_else(|_| raw_exe.clone());
    let platform = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let arch_release = cfg!(target_os = "linux") && Path::new("/etc/arch-release").is_file();
    let (macos_app_present, macos_apps_dir_writable, cask_present) = if platform == "macos" {
        let apps_dir = resolve_macos_apps_dir();
        let cask = Path::new("/opt/homebrew/Caskroom/mynote-app").is_dir()
            || Path::new("/usr/local/Caskroom/mynote-app").is_dir();
        (
            apps_dir.join("MyNote.app").is_dir(),
            is_dir_writable(&apps_dir),
            cask,
        )
    } else {
        (false, false, false)
    };
    classify_install_environment(
        env!("CARGO_PKG_VERSION"),
        platform,
        arch,
        &raw_exe,
        &canonical_exe,
        effective_override,
        arch_release,
        macos_app_present,
        macos_apps_dir_writable,
        cask_present,
        compiled_signing_pubkey_b64(),
    )
}

pub fn upgrade_status_path(data_dir: &Path) -> PathBuf {
    if data_dir.join("mynote.db").is_file() || data_dir.is_dir() {
        data_dir.join(STATUS_FILE_NAME)
    } else {
        std::env::temp_dir().join(format!("mynote-{STATUS_FILE_NAME}"))
    }
}

pub fn read_upgrade_status(data_dir: &Path) -> Option<UpgradeJobStatus> {
    let raw = std::fs::read_to_string(data_dir.join(STATUS_FILE_NAME)).ok()?;
    serde_json::from_str::<UpgradeJobStatus>(&raw).ok()
}

pub fn write_upgrade_status(path: &Path, status: &UpgradeJobStatus) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed creating status dir '{}': {e}", parent.display()),
                "Check directory permissions",
            )
        })?;
    }
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    let payload = serde_json::to_string_pretty(status)
        .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "Retry upgrade"))?;
    std::fs::write(&tmp, payload.as_bytes()).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed writing upgrade status '{}': {e}", tmp.display()),
            "Check directory permissions",
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed replacing upgrade status '{}': {e}", path.display()),
            "Check directory permissions",
        )
    })
}

pub fn is_job_active(job: &UpgradeJobStatus) -> bool {
    let active_phase = matches!(
        job.phase,
        UpgradeJobPhase::Preparing
            | UpgradeJobPhase::Downloading
            | UpgradeJobPhase::Verifying
            | UpgradeJobPhase::Installing
            | UpgradeJobPhase::Restarting
    );
    active_phase && now_ms().saturating_sub(job.updated_at_ms) < ACTIVE_JOB_STALE_MS
}
