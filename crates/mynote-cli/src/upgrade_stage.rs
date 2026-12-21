//! HTTP download, installer staging, detached spawning, and CLI handlers for `mynote upgrade`.

use super::{
    active_verification_mode, compiled_signing_pubkey_b64, inspect_install_environment, is_loopback_host,
    normalize_release_tag, now_ms, parse_sha256sums_strict, platform_upgrade_command, read_upgrade_status,
    release_notes_url, sha256_hex_bytes, upgrade_status_path, validate_base_url,
    verify_ed25519_sums_signature, write_upgrade_status, UpgradeJobPhase, UpgradeJobStatus, VerificationMode,
    ALLOWED_REDIRECT_HOSTS, DEFAULT_RELEASES_API_LATEST, DEFAULT_RELEASES_BASE_URL,
};
use crate::cli::UpgradeArgs;
use crate::local_ipc::{try_send_ipc, LocalIpcRequest};
use crate::output::{emit_error, emit_json, CliMeta, OutputMode};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::semver_cmp;
use mynote_store::LocalStore;
use std::cmp::Ordering;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct StagedUpgrade {
    pub job_id: String,
    pub target_version: String,
    pub target_tag: String,
    pub verification_mode: VerificationMode,
    pub stage_dir: PathBuf,
    pub script_path: PathBuf,
    pub wrapper_path: PathBuf,
    pub status_path: PathBuf,
    pub log_path: PathBuf,
    pub no_service_restart: bool,
}

pub fn build_upgrade_http_client(base_url: &str) -> Result<reqwest::Client, CoreError> {
    let base_parsed = url::Url::parse(base_url).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid upgrade base URL: {e}"),
            "Use an https:// URL or a loopback http:// URL",
        )
    })?;
    let base_is_loopback =
        base_parsed.scheme() == "http" && base_parsed.host_str().is_some_and(is_loopback_host);
    let loopback_host = base_parsed.host_str().map(|s| s.to_ascii_lowercase());
    let loopback_port = base_parsed.port_or_known_default();

    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects while downloading release assets");
        }
        let next_url = attempt.url().clone();
        let next_host = next_url.host_str().unwrap_or_default().to_ascii_lowercase();
        if base_is_loopback {
            if next_url.scheme() == "http"
                && loopback_host.as_deref() == Some(next_host.as_str())
                && next_url.port_or_known_default() == loopback_port
            {
                return attempt.follow();
            }
            return attempt.error(format!("refusing redirect outside loopback origin: {next_url}"));
        }
        if next_url.scheme() == "https" && ALLOWED_REDIRECT_HOSTS.contains(&next_host.as_str()) {
            attempt.follow()
        } else {
            attempt.error(format!("refusing redirect to untrusted host: {next_host}"))
        }
    });

    reqwest::Client::builder()
        .redirect(policy)
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("mynote/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed building HTTP client for upgrade: {e}"),
                "Retry or upgrade manually via deploy/install.sh",
            )
        })
}

fn extract_tag_from_url(url_str: &str) -> Option<String> {
    let idx = url_str.find("/tag/v").or_else(|| url_str.find("/tag/V"))?;
    let rest = &url_str[idx + "/tag/".len()..];
    let end = rest.find(['?', '#', '/']).unwrap_or(rest.len());
    normalize_release_tag(&rest[..end]).ok().map(|(_, tag)| tag)
}

pub async fn resolve_latest_tag_remote(
    client: &reqwest::Client,
    base_url: &str,
) -> Result<String, CoreError> {
    let latest_url = format!("{}/latest", base_url.trim_end_matches('/'));
    if let Ok(resp) = client.head(&latest_url).send().await {
        if let Some(tag) = extract_tag_from_url(resp.url().as_str()) {
            return Ok(tag);
        }
        if matches!(
            resp.status(),
            reqwest::StatusCode::METHOD_NOT_ALLOWED | reqwest::StatusCode::NOT_IMPLEMENTED
        ) {
            if let Ok(get_resp) = client.get(&latest_url).send().await {
                if let Some(tag) = extract_tag_from_url(get_resp.url().as_str()) {
                    return Ok(tag);
                }
            }
        }
    }
    if base_url.trim_end_matches('/') == DEFAULT_RELEASES_BASE_URL {
        if let Ok(resp) = client.get(DEFAULT_RELEASES_API_LATEST).send().await {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<serde_json::Value>().await {
                    if let Some(tag_str) = val.get("tag_name").and_then(|v| v.as_str()) {
                        return normalize_release_tag(tag_str).map(|(_, tag)| tag);
                    }
                }
            }
        }
    }
    Err(CoreError::new(
        ErrorCode::SyncOffline,
        format!("failed resolving latest release tag from '{base_url}'"),
        "Pass --version vX.Y.Z explicitly or check network connectivity",
    ))
}

async fn download_bytes(client: &reqwest::Client, url: &str, label: &str) -> Result<Vec<u8>, CoreError> {
    let resp = client.get(url).send().await.map_err(|e| {
        CoreError::new(
            ErrorCode::SyncOffline,
            format!("failed downloading {label}: {e}"),
            "Check network connectivity and retry",
        )
    })?;
    if !resp.status().is_success() {
        let code = if resp.status() == reqwest::StatusCode::NOT_FOUND {
            ErrorCode::IntegrityError
        } else {
            ErrorCode::SyncOffline
        };
        return Err(CoreError::new(
            code,
            format!("downloading {label} returned HTTP {}", resp.status().as_u16()),
            "Ensure the release asset exists and try again",
        ));
    }
    let bytes = resp.bytes().await.map_err(|e| {
        CoreError::new(
            ErrorCode::SyncOffline,
            format!("failed reading {label} body: {e}"),
            "Retry upgrade",
        )
    })?;
    if bytes.is_empty() {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!("downloaded {label} is empty"),
            "Aborting upgrade; existing installation was not modified",
        ));
    }
    Ok(bytes.to_vec())
}

fn new_job_id() -> String {
    let mut raw = [0u8; 6];
    let _ = getrandom::fill(&mut raw);
    let mut hex = String::with_capacity(12);
    for b in raw {
        hex.push_str(&format!("{b:02x}"));
    }
    format!("upg-{hex}")
}

#[cfg(unix)]
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

#[cfg(windows)]
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

#[allow(clippy::too_many_arguments)]
pub async fn stage_verified_installer(
    base_url_raw: &str,
    target_version_raw: &str,
    current_version: &str,
    bin_dir: &Path,
    data_dir: &Path,
    with_macos_app: bool,
    no_service_restart: bool,
    relaunch_desktop: bool,
    activate_after_upgrade: bool,
    allow_downgrade: bool,
    pubkey_b64: Option<&str>,
) -> Result<StagedUpgrade, CoreError> {
    let base_url = validate_base_url(base_url_raw)?;
    let (target_ver, target_tag) = normalize_release_tag(target_version_raw)?;
    if !allow_downgrade {
        match semver_cmp(&target_ver, current_version) {
            Some(Ordering::Greater) => {}
            Some(Ordering::Equal) => {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("target version v{target_ver} matches current version v{current_version}"),
                    "Pass --force in CLI to reinstall the same version",
                ));
            }
            Some(Ordering::Less) => {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("refusing downgrade from v{current_version} to v{target_ver} without --force"),
                    "Select a newer release version",
                ));
            }
            None => {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("cannot compare versions '{target_ver}' and '{current_version}'"),
                    "Ensure both versions are valid SemVer",
                ));
            }
        }
    }

    let client = build_upgrade_http_client(&base_url)?;
    let sums_url = format!("{base_url}/download/{target_tag}/SHA256SUMS.txt");
    let sums_bytes = download_bytes(&client, &sums_url, "SHA256SUMS.txt").await?;
    let sums_text = std::str::from_utf8(&sums_bytes).map_err(|_| {
        CoreError::new(
            ErrorCode::IntegrityError,
            "SHA256SUMS.txt is not valid UTF-8",
            "Aborting upgrade; existing installation was not modified",
        )
    })?;

    let effective_pk = pubkey_b64.map(str::trim).filter(|s| !s.is_empty());
    let verification_mode = active_verification_mode(effective_pk);
    if let Some(pk) = effective_pk {
        let sig_url = format!("{base_url}/download/{target_tag}/SHA256SUMS.txt.sig");
        let sig_bytes = download_bytes(&client, &sig_url, "SHA256SUMS.txt.sig").await?;
        let sig_text = std::str::from_utf8(&sig_bytes).map_err(|_| {
            CoreError::new(
                ErrorCode::IntegrityError,
                "SHA256SUMS.txt.sig is not valid UTF-8",
                "Aborting upgrade; existing installation was not modified",
            )
        })?;
        verify_ed25519_sums_signature(&sums_bytes, sig_text, pk)?;
    }

    let script_name = if cfg!(windows) {
        "upgrade.ps1"
    } else {
        "install.sh"
    };
    let expected_sha = parse_sha256sums_strict(sums_text, script_name)?;
    let script_url = format!("{base_url}/download/{target_tag}/{script_name}");
    let script_bytes = download_bytes(&client, &script_url, script_name).await?;
    let actual_sha = sha256_hex_bytes(&script_bytes);
    if actual_sha != expected_sha {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!("SHA-256 mismatch for {script_name}: expected {expected_sha}, got {actual_sha}"),
            "Aborting upgrade; existing installation was not modified",
        ));
    }

    let job_id = new_job_id();
    let stage_dir = std::env::temp_dir().join(format!("mynote-upgrade-{job_id}"));
    std::fs::create_dir_all(&stage_dir).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed creating staging dir '{}': {e}", stage_dir.display()),
            "Check temp directory permissions",
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&stage_dir, std::fs::Permissions::from_mode(0o700));
    }
    let script_path = stage_dir.join(script_name);
    std::fs::write(&script_path, &script_bytes).map_err(|e| {
        let _ = std::fs::remove_dir_all(&stage_dir);
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed writing staged script: {e}"),
            "Check temp directory permissions",
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o700));
    }

    let status_path = upgrade_status_path(data_dir);
    let log_dir = status_path.parent().unwrap_or(&stage_dir);
    let log_path = log_dir.join(format!("upgrade-{job_id}.log"));
    let started_ms = now_ms();

    let wrapper_path = write_wrapper_script(
        &stage_dir,
        &script_path,
        &status_path,
        &log_path,
        &job_id,
        current_version,
        &target_ver,
        &target_tag,
        &base_url,
        bin_dir,
        data_dir,
        with_macos_app,
        no_service_restart,
        relaunch_desktop,
        activate_after_upgrade,
        started_ms,
    )?;

    Ok(StagedUpgrade {
        job_id,
        target_version: target_ver,
        target_tag,
        verification_mode,
        stage_dir,
        script_path,
        wrapper_path,
        status_path,
        log_path,
        no_service_restart,
    })
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn write_wrapper_script(
    stage_dir: &Path,
    script_path: &Path,
    status_path: &Path,
    log_path: &Path,
    job_id: &str,
    from_ver: &str,
    target_ver: &str,
    target_tag: &str,
    base_url: &str,
    bin_dir: &Path,
    data_dir: &Path,
    with_macos_app: bool,
    no_service_restart: bool,
    relaunch_desktop: bool,
    activate_after_upgrade: bool,
    started_ms: i64,
) -> Result<PathBuf, CoreError> {
    use std::os::unix::fs::PermissionsExt;
    let wrapper = stage_dir.join("run-upgrade.sh");
    let mut cmd_parts = vec![
        "sh".to_string(),
        sh_quote(&script_path.to_string_lossy()),
        "--version".to_string(),
        sh_quote(target_tag),
        "--base-url".to_string(),
        sh_quote(base_url),
        "--bin-dir".to_string(),
        sh_quote(&bin_dir.to_string_lossy()),
        "--data-dir".to_string(),
        sh_quote(&data_dir.to_string_lossy()),
    ];
    if with_macos_app && cfg!(target_os = "macos") {
        cmd_parts.push("--with-macos-app".to_string());
    }
    if no_service_restart {
        cmd_parts.push("--no-service-restart".to_string());
    }
    let j_job = serde_json::to_string(job_id).unwrap_or_else(|_| "\"\"".into());
    let j_from = serde_json::to_string(from_ver).unwrap_or_else(|_| "\"\"".into());
    let j_to = serde_json::to_string(target_ver).unwrap_or_else(|_| "\"\"".into());
    let j_log = serde_json::to_string(&log_path.to_string_lossy()).unwrap_or_else(|_| "\"\"".into());
    let body = format!(
        "#!/bin/sh\nset -u\numask 077\n\
         STAGE_DIR={stage}\nSTATUS_PATH={status}\nLOG_PATH={log}\n\
         trap 'rm -rf \"$STAGE_DIR\"' EXIT\n\
         write_status() {{\n\
           now_ms=\"$(date +%s)000\"; tmp=\"${{STATUS_PATH}}.tmp.$$\"\n\
           printf '{{\"job_id\":%s,\"phase\":\"%s\",\"from_version\":%s,\"target_version\":%s,\"started_at_ms\":{started},\"updated_at_ms\":%s,\"finished_at_ms\":%s,\"pid\":%s,\"message\":\"%s\",\"log_path\":%s,\"error\":%s}}\\n' \\\n\
             {j_job_sh} \"$1\" {j_from_sh} {j_to_sh} \"$now_ms\" \"$4\" \"$$\" \"$2\" {j_log_sh} \"$3\" > \"$tmp\"\n\
           chmod 600 \"$tmp\" 2>/dev/null || true; mv -f \"$tmp\" \"$STATUS_PATH\"\n\
         }}\n\
         mkdir -p \"$(dirname \"$STATUS_PATH\")\" \"$(dirname \"$LOG_PATH\")\"\n\
         touch \"$LOG_PATH\" && chmod 600 \"$LOG_PATH\" 2>/dev/null || true\n\
         write_status installing \"Installing v{target_ver}...\" null null\n\
         MYNOTE_RELAUNCH_DESKTOP={relaunch} MYNOTE_ACTIVATE_AFTER_UPGRADE={activate} {install_cmd} >> \"$LOG_PATH\" 2>&1\n\
         rc=$?; fin_ms=\"$(date +%s)000\"\n\
         if [ \"$rc\" -eq 0 ]; then\n\
           write_status succeeded \"Upgraded to v{target_ver}\" null \"$fin_ms\"\n\
         else\n\
           write_status failed \"Upgrade failed (exit $rc)\" \"\\\"installer exited with code $rc\\\"\" \"$fin_ms\"\n\
         fi\nexit \"$rc\"\n",
        stage = sh_quote(&stage_dir.to_string_lossy()),
        status = sh_quote(&status_path.to_string_lossy()),
        log = sh_quote(&log_path.to_string_lossy()),
        started = started_ms,
        j_job_sh = sh_quote(&j_job),
        j_from_sh = sh_quote(&j_from),
        j_to_sh = sh_quote(&j_to),
        j_log_sh = sh_quote(&j_log),
        relaunch = if relaunch_desktop { "1" } else { "0" },
        activate = if activate_after_upgrade { "1" } else { "0" },
        install_cmd = cmd_parts.join(" "),
    );
    std::fs::write(&wrapper, body.as_bytes()).map_err(|e| {
        let _ = std::fs::remove_dir_all(stage_dir);
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed writing upgrade wrapper: {e}"),
            "Check temp directory permissions",
        )
    })?;
    let _ = std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700));
    Ok(wrapper)
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn write_wrapper_script(
    stage_dir: &Path,
    script_path: &Path,
    status_path: &Path,
    log_path: &Path,
    job_id: &str,
    from_ver: &str,
    target_ver: &str,
    target_tag: &str,
    base_url: &str,
    bin_dir: &Path,
    data_dir: &Path,
    _with_macos_app: bool,
    no_service_restart: bool,
    relaunch_desktop: bool,
    _activate_after_upgrade: bool,
    started_ms: i64,
) -> Result<PathBuf, CoreError> {
    let wrapper = stage_dir.join("run-upgrade.ps1");
    let restart_flag = if no_service_restart { " -NoRestart" } else { "" };
    let body = format!(
        "$ErrorActionPreference = 'Continue'\n$stageDir = {stage}\n$statusPath = {status}\n$logPath = {log}\n\
         function Write-UpgradeStatus($phase, $msg, $errVal, $finVal) {{\n\
           $now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()\n\
           $obj = @{{ job_id = {job_ps}; phase = $phase; from_version = {from_ps}; target_version = {to_ps}; \
             started_at_ms = {started}; updated_at_ms = $now; finished_at_ms = $finVal; pid = $PID; \
             message = $msg; log_path = $logPath; error = $errVal }}\n\
           $tmp = \"$statusPath.tmp.$PID\"\n\
           $obj | ConvertTo-Json -Compress | Set-Content -LiteralPath $tmp -Encoding UTF8\n\
           Move-Item -LiteralPath $tmp -Destination $statusPath -Force\n\
         }}\n\
         try {{\n\
           Write-UpgradeStatus 'installing' 'Installing v{target_ver}...' $null $null\n\
           $env:MYNOTE_RELAUNCH_DESKTOP = '{relaunch}'\n\
           & {script} -Version {tag_ps} -BaseUrl {base_ps} -InstallDir {bin_ps} -DataDir {data_ps}{restart_flag} *>> $logPath\n\
           $rc = $LASTEXITCODE; $fin = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()\n\
           if ($rc -eq 0 -or $null -eq $rc) {{ Write-UpgradeStatus 'succeeded' 'Upgraded to v{target_ver}' $null $fin }}\n\
           else {{ Write-UpgradeStatus 'failed' \"Upgrade failed (exit $rc)\" \"installer exited with code $rc\" $fin }}\n\
         }} catch {{\n\
           $fin = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()\n\
           Write-UpgradeStatus 'failed' 'Upgrade failed' $_.Exception.Message $fin\n\
         }} finally {{ Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue }}\n",
        stage = ps_quote(&stage_dir.to_string_lossy()),
        status = ps_quote(&status_path.to_string_lossy()),
        log = ps_quote(&log_path.to_string_lossy()),
        job_ps = ps_quote(job_id),
        from_ps = ps_quote(from_ver),
        to_ps = ps_quote(target_ver),
        started = started_ms,
        relaunch = if relaunch_desktop { "1" } else { "0" },
        script = ps_quote(&script_path.to_string_lossy()),
        tag_ps = ps_quote(target_tag),
        base_ps = ps_quote(base_url),
        bin_ps = ps_quote(&bin_dir.to_string_lossy()),
        data_ps = ps_quote(&data_dir.to_string_lossy()),
        restart_flag = restart_flag,
    );
    std::fs::write(&wrapper, body.as_bytes()).map_err(|e| {
        let _ = std::fs::remove_dir_all(stage_dir);
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed writing upgrade wrapper: {e}"),
            "Check temp directory permissions",
        )
    })?;
    Ok(wrapper)
}

pub fn spawn_detached_staged_upgrade(
    staged: &StagedUpgrade,
    from_version: &str,
) -> Result<UpgradeJobStatus, CoreError> {
    let ts = now_ms();
    let mut job = UpgradeJobStatus {
        job_id: staged.job_id.clone(),
        phase: UpgradeJobPhase::Installing,
        from_version: from_version.to_string(),
        target_version: staged.target_version.clone(),
        started_at_ms: ts,
        updated_at_ms: ts,
        finished_at_ms: None,
        pid: None,
        message: format!("Installing v{}...", staged.target_version),
        log_path: Some(staged.log_path.display().to_string()),
        error: None,
    };
    write_upgrade_status(&staged.status_path, &job)?;

    #[cfg(unix)]
    let child = {
        use std::os::unix::process::CommandExt;
        let use_systemd_scope = cfg!(target_os = "linux")
            && !staged.no_service_restart
            && Command::new("systemctl")
                .args(["--user", "is-active", "--quiet", "mynote-daemon.service"])
                .status()
                .is_ok_and(|s| s.success())
            && Command::new("systemd-run")
                .arg("--version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        let mut cmd = if use_systemd_scope {
            let mut c = Command::new("systemd-run");
            c.args([
                "--user",
                "--scope",
                "--unit",
                &format!("mynote-upgrade-{}", staged.job_id),
                "--quiet",
                "/bin/sh",
            ])
            .arg(&staged.wrapper_path);
            c
        } else {
            let mut c = Command::new("/bin/sh");
            c.arg(&staged.wrapper_path);
            c
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        cmd.spawn()
    };

    #[cfg(windows)]
    let child = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        Command::new("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&staged.wrapper_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
            .spawn()
    };

    let spawned = child.map_err(|e| {
        let fail_ts = now_ms();
        job.phase = UpgradeJobPhase::Failed;
        job.updated_at_ms = fail_ts;
        job.finished_at_ms = Some(fail_ts);
        job.message = "Failed launching detached upgrader".to_string();
        job.error = Some(e.to_string());
        let _ = write_upgrade_status(&staged.status_path, &job);
        let _ = std::fs::remove_dir_all(&staged.stage_dir);
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed launching detached upgrader: {e}"),
            "Run the upgrade command manually in your terminal",
        )
    })?;

    job.pid = Some(spawned.id());
    let _ = write_upgrade_status(&staged.status_path, &job);
    Ok(job)
}

pub fn handle_version(data_dir: &Path, mode: OutputMode, started: Instant) -> i32 {
    let version = env!("CARGO_PKG_VERSION");
    let platform = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let ro = LocalStore::read_version_hints_if_initialized(data_dir, version);
    let daemon_version = try_send_ipc(data_dir, &LocalIpcRequest::Ping, Duration::from_secs(2))
        .ok()
        .flatten()
        .and_then(|r| r.version);
    let daemon_version_mismatch = daemon_version.as_deref().is_some_and(|dv| dv != version);
    let min_client_version = ro
        .remote_min_version
        .clone()
        .or_else(|| ro.upgrade_required_min_version.clone());
    let latest_client_version = ro.remote_latest_version.clone();
    let upgrade_required = ro.upgrade_required_min_version.is_some();
    let update_available = upgrade_required
        || latest_client_version
            .as_deref()
            .is_some_and(|lat| semver_cmp(lat, version) == Some(Ordering::Greater));
    let upgrade_command = platform_upgrade_command(platform);

    let meta = CliMeta {
        local_op_count_pending: ro.pending_ops,
        sync_state: ro.sync_state,
        redacted_locked_count: ro.redacted_locked_count,
        duration_ms: started.elapsed().as_millis() as u64,
    };

    match mode {
        OutputMode::Json | OutputMode::Jsonl => emit_json(
            serde_json::json!({
                "version": version,
                "platform": platform,
                "arch": arch,
                "daemon_version": daemon_version,
                "daemon_version_mismatch": daemon_version_mismatch,
                "latest_client_version": latest_client_version,
                "min_client_version": min_client_version,
                "update_available": update_available,
                "upgrade_required": upgrade_required,
                "upgrade_command": upgrade_command,
            }),
            meta,
        ),
        OutputMode::Human => {
            println!("mynote {version} ({platform}/{arch})");
            match &daemon_version {
                Some(dv) if daemon_version_mismatch => {
                    println!("daemon: {dv} (version mismatch; restart daemon)");
                }
                Some(dv) => println!("daemon: {dv}"),
                None => println!("daemon: not running"),
            }
            if let Some(ref latest) = latest_client_version {
                println!("latest_client_version: {latest} (update_available={update_available})");
            }
            if let Some(ref min_v) = min_client_version {
                println!("min_client_version: {min_v} (upgrade_required={upgrade_required})");
            }
            if upgrade_required || update_available || daemon_version_mismatch {
                println!("upgrade: {upgrade_command}");
            }
        }
    }
    0
}

fn empty_meta(started: Instant) -> CliMeta {
    CliMeta {
        local_op_count_pending: 0,
        sync_state: "unconfigured".to_string(),
        redacted_locked_count: 0,
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

pub fn handle_upgrade_cli(
    data_dir: &Path,
    args: &UpgradeArgs,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    if args.status {
        let job = read_upgrade_status(data_dir);
        return match mode {
            OutputMode::Json | OutputMode::Jsonl => {
                emit_json(serde_json::json!({ "job": job }), empty_meta(started));
                0
            }
            OutputMode::Human => {
                match job {
                    Some(j) => println!(
                        "{} {:?}: v{} -> v{} ({})",
                        j.job_id, j.phase, j.from_version, j.target_version, j.message
                    ),
                    None => println!("no upgrade job recorded"),
                }
                0
            }
        };
    }

    let env_info = inspect_install_environment(args.bin_dir.as_deref());
    let ro = LocalStore::read_version_hints_if_initialized(data_dir, &env_info.current_version);
    let env_base = std::env::var("MYNOTE_UPGRADE_BASE_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let effective_base = args
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(env_base.as_deref())
        .unwrap_or(DEFAULT_RELEASES_BASE_URL);

    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            return emit_error(
                &CoreError::new(ErrorCode::IntegrityError, e.to_string(), "Retry"),
                mode,
                empty_meta(started),
                quiet,
            );
        }
    };

    if args.check {
        let remote_latest = validate_base_url(effective_base).ok().and_then(|base| {
            rt.block_on(async {
                let c = build_upgrade_http_client(&base).ok()?;
                resolve_latest_tag_remote(&c, &base).await.ok()
            })
        });
        let latest = remote_latest
            .map(|t| t.trim_start_matches('v').to_string())
            .or_else(|| ro.remote_latest_version.clone());
        let update_available = ro.upgrade_required_min_version.is_some()
            || latest
                .as_deref()
                .is_some_and(|l| semver_cmp(l, &env_info.current_version) == Some(Ordering::Greater));
        match mode {
            OutputMode::Json | OutputMode::Jsonl => emit_json(
                serde_json::json!({
                    "current_version": env_info.current_version,
                    "latest_client_version": latest,
                    "min_client_version": ro.remote_min_version.or(ro.upgrade_required_min_version.clone()),
                    "update_available": update_available,
                    "upgrade_required": ro.upgrade_required_min_version.is_some(),
                    "release_url": release_notes_url(latest.as_deref()),
                    "environment": env_info,
                    "last_job": read_upgrade_status(data_dir),
                }),
                empty_meta(started),
            ),
            OutputMode::Human => {
                println!(
                    "current: v{} ({}/{})",
                    env_info.current_version, env_info.platform, env_info.arch
                );
                if let Some(ref l) = latest {
                    println!("latest:  v{l} (update_available={update_available})");
                }
                println!("verification: {:?}", env_info.verification_mode);
                println!("can_self_upgrade: {}", env_info.can_self_upgrade);
                if let Some(ref reason) = env_info.cannot_upgrade_reason {
                    println!("note: {reason}");
                }
                println!("command: {}", env_info.recommended_command);
            }
        }
        return 0;
    }

    if !env_info.can_self_upgrade && !args.dry_run {
        let err = CoreError::new(
            ErrorCode::InvalidArgument,
            env_info
                .cannot_upgrade_reason
                .clone()
                .unwrap_or_else(|| "this installation cannot self-upgrade".into()),
            env_info.recommended_command.clone(),
        )
        .with_details(serde_json::json!({
            "management": env_info.management,
            "recommended_command": env_info.recommended_command,
        }));
        return emit_error(&err, mode, empty_meta(started), quiet);
    }

    let base_url = match validate_base_url(effective_base) {
        Ok(u) => u,
        Err(e) => return emit_error(&e, mode, empty_meta(started), quiet),
    };
    let target_tag = match &args.version {
        Some(v) => match normalize_release_tag(v) {
            Ok((_, tag)) => tag,
            Err(e) => return emit_error(&e, mode, empty_meta(started), quiet),
        },
        None => match rt.block_on(async {
            let c = build_upgrade_http_client(&base_url)?;
            resolve_latest_tag_remote(&c, &base_url).await
        }) {
            Ok(t) => t,
            Err(e) => return emit_error(&e, mode, empty_meta(started), quiet),
        },
    };
    let target_ver = target_tag.trim_start_matches('v').to_string();

    if args.dry_run {
        let plan = serde_json::json!({
            "dry_run": true,
            "current_version": env_info.current_version,
            "target_version": target_ver,
            "target_tag": target_tag,
            "base_url": base_url,
            "bin_dir": env_info.bin_dir,
            "data_dir": data_dir.display().to_string(),
            "verification_mode": env_info.verification_mode,
            "can_self_upgrade": env_info.can_self_upgrade,
            "with_macos_app": args.with_macos_app || env_info.macos_app_present,
            "restart_services": !args.no_service_restart,
        });
        match mode {
            OutputMode::Json | OutputMode::Jsonl => emit_json(plan, empty_meta(started)),
            OutputMode::Human => println!(
                "dry-run upgrade: v{} -> v{} (bin_dir={}, verification={:?})",
                env_info.current_version, target_ver, env_info.bin_dir, env_info.verification_mode
            ),
        }
        return 0;
    }

    if !args.yes {
        if non_interactive || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return emit_error(
                &CoreError::new(
                    ErrorCode::InvalidArgument,
                    "explicit confirmation required to run mynote upgrade non-interactively",
                    "Re-run with --yes (or run interactively in a TTY)",
                ),
                mode,
                empty_meta(started),
                quiet,
            );
        }
        print!(
            "Upgrade my-note from v{} to v{} ({:?}) in {}? [y/N]: ",
            env_info.current_version, target_ver, env_info.verification_mode, env_info.bin_dir
        );
        let _ = io::stdout().flush();
        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_err() {
            return 2;
        }
        let ans = line.trim().to_ascii_lowercase();
        if ans != "y" && ans != "yes" {
            println!("Upgrade cancelled.");
            return 0;
        }
    }

    let bin_dir = PathBuf::from(&env_info.bin_dir);
    let staged = match rt.block_on(stage_verified_installer(
        &base_url,
        &target_tag,
        &env_info.current_version,
        &bin_dir,
        data_dir,
        args.with_macos_app || env_info.macos_app_present,
        args.no_service_restart,
        false,
        false,
        args.force,
        compiled_signing_pubkey_b64(),
    )) {
        Ok(s) => s,
        Err(e) => return emit_error(&e, mode, empty_meta(started), quiet),
    };

    match spawn_detached_staged_upgrade(&staged, &env_info.current_version) {
        Ok(job) => {
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(serde_json::json!({ "job": job }), empty_meta(started));
                }
                OutputMode::Human => println!(
                    "Started verified out-of-process upgrade {} (v{} -> v{}, log: {})",
                    job.job_id,
                    job.from_version,
                    job.target_version,
                    job.log_path.as_deref().unwrap_or("-")
                ),
            }
            0
        }
        Err(e) => emit_error(&e, mode, empty_meta(started), quiet),
    }
}
