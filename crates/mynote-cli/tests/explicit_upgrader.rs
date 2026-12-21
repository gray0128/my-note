//! Integration tests for explicit verified out-of-process upgrades (`mynote upgrade` + Daemon API).

use axum::extract::Path as AxumPath;
use axum::http::{HeaderValue, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, head};
use axum::Router;
#[cfg(unix)]
use mynote_cli::daemon::{start_daemon, DaemonConfig};
use mynote_cli::upgrade::{
    classify_install_environment, normalize_release_tag, parse_sha256sums_strict, stage_verified_installer,
    validate_base_url, verify_ed25519_sums_signature, InstallManagement, VerificationMode,
};
use mynote_core::error::ErrorCode;
use reqwest::header::LOCATION;
#[cfg(unix)]
use reqwest::header::{COOKIE, HOST, ORIGIN};
#[cfg(unix)]
use serde_json::json;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
#[cfg(unix)]
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mynote")
}

fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = std::env::temp_dir().join(format!("mynote_upg_test_{tag}_{ts}"));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn sign_with_python_helper(data: &[u8]) -> (String, String) {
    let dir = temp_dir("pysign");
    let py_bin = if cfg!(windows) { "python" } else { "python3" };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/sign-release.py");
    let keygen_out = Command::new(py_bin)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .arg(&script)
        .arg("--keygen")
        .output()
        .expect("run sign-release.py --keygen");
    assert!(keygen_out.status.success(), "keygen failed");
    let txt = String::from_utf8_lossy(&keygen_out.stdout);
    let mut priv_b64 = String::new();
    let mut pub_b64 = String::new();
    for line in txt.lines() {
        if let Some(v) = line.strip_prefix("RELEASE_SIGNING_PRIVATE_KEY_B64=") {
            priv_b64 = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("RELEASE_SIGNING_PUBLIC_KEY_B64=") {
            pub_b64 = v.trim().to_string();
        }
    }
    let data_path = dir.join("SHA256SUMS.txt");
    let sig_path = dir.join("SHA256SUMS.txt.sig");
    std::fs::write(&data_path, data).unwrap();
    let sign_out = Command::new(py_bin)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .arg(&script)
        .args([
            "--sign",
            data_path.to_str().unwrap(),
            "--out",
            sig_path.to_str().unwrap(),
            "--expect-pubkey-b64",
            &pub_b64,
        ])
        .env("RELEASE_SIGNING_PRIVATE_KEY_B64", &priv_b64)
        .output()
        .expect("run sign-release.py --sign");
    assert!(
        sign_out.status.success(),
        "sign failed: {}",
        String::from_utf8_lossy(&sign_out.stderr)
    );
    let sig_b64 = std::fs::read_to_string(&sig_path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (pub_b64, sig_b64)
}

#[derive(Clone, Default)]
struct MockReleaseAssets {
    latest_tag: String,
    assets: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

async fn spawn_mock_release_server(mock: MockReleaseAssets) -> String {
    let latest_tag = mock.latest_tag.clone();
    let m1 = mock.clone();
    let m2 = mock.clone();
    let app = Router::new()
        .route(
            "/latest",
            head({
                let tag = latest_tag.clone();
                move || {
                    let tag = tag.clone();
                    async move {
                        let mut resp = StatusCode::FOUND.into_response();
                        resp.headers_mut()
                            .insert(LOCATION, HeaderValue::from_str(&format!("/tag/{tag}")).unwrap());
                        resp
                    }
                }
            })
            .get({
                let tag = latest_tag.clone();
                move || {
                    let tag = tag.clone();
                    async move {
                        let mut resp = StatusCode::FOUND.into_response();
                        resp.headers_mut()
                            .insert(LOCATION, HeaderValue::from_str(&format!("/tag/{tag}")).unwrap());
                        resp
                    }
                }
            }),
        )
        .route(
            "/tag/{tag}",
            head(|| async { StatusCode::OK }).get(|| async { StatusCode::OK }),
        )
        .route(
            "/download/{tag}/{name}",
            get(move |AxumPath((tag, name)): AxumPath<(String, String)>| {
                let assets = m1.assets.clone();
                let _ = &m2;
                async move {
                    let key = format!("{tag}/{name}");
                    if let Some(bytes) = assets.lock().unwrap().get(&key).cloned() {
                        (StatusCode::OK, bytes).into_response()
                    } else {
                        StatusCode::NOT_FOUND.into_response()
                    }
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{port}")
}

#[test]
fn classify_install_environments_and_validators() {
    let dummy = temp_dir("env");
    let brew = classify_install_environment(
        "0.7.17",
        "macos",
        "aarch64",
        Path::new("/opt/homebrew/bin/mynote"),
        Path::new("/opt/homebrew/Cellar/mynote/0.7.17/bin/mynote"),
        None,
        false,
        true,
        true,
        true,
        None,
    );
    assert_eq!(brew.management, InstallManagement::HomebrewFormula);
    assert!(!brew.can_self_upgrade);
    assert!(brew.recommended_command.contains("brew upgrade"));

    let cask = classify_install_environment(
        "0.7.17",
        "macos",
        "aarch64",
        Path::new("/Applications/MyNote.app/Contents/MacOS/MyNote"),
        Path::new("/Applications/MyNote.app/Contents/MacOS/MyNote"),
        None,
        false,
        true,
        true,
        true,
        None,
    );
    assert_eq!(cask.management, InstallManagement::HomebrewCask);
    assert!(!cask.can_self_upgrade);

    let dev = classify_install_environment(
        "0.7.17",
        "macos",
        "aarch64",
        Path::new("/repo/target/release/mynote"),
        Path::new("/repo/target/release/mynote"),
        None,
        false,
        false,
        false,
        false,
        None,
    );
    assert_eq!(dev.management, InstallManagement::DevCargoBuild);
    assert!(!dev.can_self_upgrade);

    let aur = classify_install_environment(
        "0.7.17",
        "linux",
        "x86_64",
        Path::new("/usr/bin/mynote"),
        Path::new("/usr/bin/mynote"),
        None,
        true,
        false,
        false,
        false,
        None,
    );
    assert_eq!(aur.management, InstallManagement::ArchAurPackage);
    assert!(!aur.can_self_upgrade);
    assert_eq!(aur.recommended_command, "yay -Syu mynote-bin");

    let direct = classify_install_environment(
        "0.7.17",
        "macos",
        "aarch64",
        &dummy.join("mynote"),
        &dummy.join("mynote"),
        Some(&dummy),
        false,
        false,
        false,
        false,
        Some("AAAA"),
    );
    assert_eq!(direct.management, InstallManagement::DirectUserInstall);
    assert!(direct.can_self_upgrade);
    assert_eq!(direct.verification_mode, VerificationMode::Ed25519AndSha256);

    assert!(normalize_release_tag("../v1.0.0").is_err());
    assert!(normalize_release_tag("v0.8.0").is_ok());
    assert!(validate_base_url("http://evil.example.com").is_err());
    assert!(validate_base_url("http://127.0.0.1:8080").is_ok());
    assert!(validate_base_url("https://github.com/gray0128/my-note/releases").is_ok());
    assert!(parse_sha256sums_strict("deadbeef  install.sh\n", "install.sh").is_err());
    let _ = std::fs::remove_dir_all(&dummy);
}

#[test]
fn ed25519_python_to_rust_interop_and_tamper_rejection() {
    let manifest = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  install.sh\n";
    let (pub_b64, sig_b64) = sign_with_python_helper(manifest);
    assert!(verify_ed25519_sums_signature(manifest, &sig_b64, &pub_b64).is_ok());
    let mut tampered = manifest.to_vec();
    tampered[0] = b'f';
    assert_eq!(
        verify_ed25519_sums_signature(&tampered, &sig_b64, &pub_b64)
            .unwrap_err()
            .code(),
        ErrorCode::IntegrityError
    );
    assert_eq!(
        verify_ed25519_sums_signature(manifest, "AAAA", &pub_b64)
            .unwrap_err()
            .code(),
        ErrorCode::IntegrityError
    );
}

#[test]
fn cli_upgrade_check_does_not_init_db_and_exec_plugin_is_blocked() {
    let data = temp_dir("nodb");
    let out = Command::new(bin())
        .args([
            "--data-dir",
            data.to_str().unwrap(),
            "upgrade",
            "--check",
            "--json",
            "--base-url",
            "http://127.0.0.1:1",
        ])
        .output()
        .expect("run mynote upgrade --check");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("valid json");
    assert_eq!(parsed["ok"], true);
    assert!(
        !data.join("mynote.db").exists(),
        "upgrade --check must never create mynote.db"
    );

    // SEC-10: exec plugin must be blocked from invoking mynote upgrade
    let blocked = Command::new(bin())
        .args([
            "--data-dir",
            data.to_str().unwrap(),
            "upgrade",
            "--check",
            "--json",
        ])
        .env("MYNOTE_EXEC_PLUGIN_ID", "calc")
        .env("MYNOTE_EXEC_SCOPES", "block.read")
        .output()
        .expect("run blocked upgrade");
    assert!(
        !blocked.status.success(),
        "exec plugin must not run mynote upgrade"
    );
    let _ = std::fs::remove_dir_all(&data);
}

#[tokio::test]
async fn stage_verified_installer_enforces_ed25519_sha256_and_anti_downgrade() {
    let script_body = b"#!/bin/sh\necho ok\n";
    let script_name = if cfg!(windows) {
        "upgrade.ps1"
    } else {
        "install.sh"
    };
    let script_hash = sha256_hex(script_body);
    let sums = format!("{script_hash}  {script_name}\n");
    let (pub_b64, sig_b64) = sign_with_python_helper(sums.as_bytes());

    let mut map = HashMap::new();
    map.insert("v0.9.0/SHA256SUMS.txt".to_string(), sums.as_bytes().to_vec());
    map.insert(
        "v0.9.0/SHA256SUMS.txt.sig".to_string(),
        sig_b64.as_bytes().to_vec(),
    );
    map.insert(format!("v0.9.0/{script_name}"), script_body.to_vec());

    let base_url = spawn_mock_release_server(MockReleaseAssets {
        latest_tag: "v0.9.0".to_string(),
        assets: Arc::new(Mutex::new(map.clone())),
    })
    .await;

    let tmp = temp_dir("stage");
    let bin_dir = tmp.join("bin");
    let data_dir = tmp.join("data");
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();

    // Anti-downgrade guard rejects equal or older versions
    let eq_err = stage_verified_installer(
        &base_url, "v0.7.17", "0.7.17", &bin_dir, &data_dir, false, true, false, false, false, None,
    )
    .await
    .err()
    .expect("equal version refused");
    assert_eq!(eq_err.code(), ErrorCode::InvalidArgument);

    // Valid Ed25519 + SHA-256 succeeds
    let staged = stage_verified_installer(
        &base_url,
        "v0.9.0",
        "0.7.17",
        &bin_dir,
        &data_dir,
        false,
        true,
        false,
        false,
        false,
        Some(&pub_b64),
    )
    .await
    .expect("valid signed upgrade stages");
    assert_eq!(staged.verification_mode, VerificationMode::Ed25519AndSha256);
    assert!(staged.script_path.is_file());
    let _ = std::fs::remove_dir_all(&staged.stage_dir);

    // Missing .sig MUST fail hard when pubkey is configured (no fallback!)
    let mut no_sig_map = map.clone();
    no_sig_map.remove("v0.9.0/SHA256SUMS.txt.sig");
    let no_sig_url = spawn_mock_release_server(MockReleaseAssets {
        latest_tag: "v0.9.0".to_string(),
        assets: Arc::new(Mutex::new(no_sig_map)),
    })
    .await;
    let err = stage_verified_installer(
        &no_sig_url,
        "v0.9.0",
        "0.7.17",
        &bin_dir,
        &data_dir,
        false,
        true,
        false,
        false,
        false,
        Some(&pub_b64),
    )
    .await
    .err()
    .expect("missing sig must fail");
    assert_eq!(err.code(), ErrorCode::IntegrityError);

    // Tampered script bytes MUST fail SHA-256 verification
    let mut bad_script_map = map;
    bad_script_map.insert(
        format!("v0.9.0/{script_name}"),
        b"#!/bin/sh\necho EVIL\n".to_vec(),
    );
    let bad_url = spawn_mock_release_server(MockReleaseAssets {
        latest_tag: "v0.9.0".to_string(),
        assets: Arc::new(Mutex::new(bad_script_map)),
    })
    .await;
    let err = stage_verified_installer(
        &bad_url,
        "v0.9.0",
        "0.7.17",
        &bin_dir,
        &data_dir,
        false,
        true,
        false,
        false,
        false,
        Some(&pub_b64),
    )
    .await
    .err()
    .expect("tampered script must fail");
    assert_eq!(err.code(), ErrorCode::IntegrityError);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn daemon_upgrade_prepare_commit_nonce_and_detached_install() {
    let tmp = temp_dir("daemon_upg");
    let bin_dir = tmp.join("bin");
    let data_dir = tmp.join("data");
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(bin_dir.join("mynote"), b"old-binary").unwrap();

    let mock_install_sh = r#"#!/bin/sh
set -eu
BIN_DIR=""
DATA_DIR=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --bin-dir) BIN_DIR="$2"; shift 2 ;;
    --data-dir) DATA_DIR="$2"; shift 2 ;;
    *) shift ;;
  esac
done
mkdir -p "$DATA_DIR/backups"
cp "$BIN_DIR/mynote" "$DATA_DIR/backups/mynote.prev"
printf '#!/bin/sh\necho "mynote 0.9.9"\n' > "$BIN_DIR/mynote"
chmod 755 "$BIN_DIR/mynote"
"#;
    let script_hash = sha256_hex(mock_install_sh.as_bytes());
    let sums = format!("{script_hash}  install.sh\n");
    let mut assets = HashMap::new();
    assets.insert("v0.9.9/SHA256SUMS.txt".to_string(), sums.into_bytes());
    assets.insert(
        "v0.9.9/install.sh".to_string(),
        mock_install_sh.as_bytes().to_vec(),
    );
    let base_url = spawn_mock_release_server(MockReleaseAssets {
        latest_tag: "v0.9.9".to_string(),
        assets: Arc::new(Mutex::new(assets)),
    })
    .await;

    std::env::set_var("MYNOTE_UPGRADE_BIN_DIR", &bin_dir);
    std::env::set_var("MYNOTE_UPGRADE_BASE_URL", &base_url);
    std::env::set_var("MYNOTE_UPGRADE_NO_RESTART", "1");

    let daemon = start_daemon(DaemonConfig {
        data_dir: data_dir.clone(),
        port: 0,
        enable_cloud_sync: false,
    })
    .await
    .expect("start daemon");
    let host_hdr = format!("localhost:{}", daemon.port);
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // Authenticate session 1 and session 2
    let get_cookie = || {
        let ticket_url = daemon.state.issue_open_ticket().unwrap();
        let c = client.clone();
        let h = host_hdr.clone();
        async move {
            let r = c.get(ticket_url).header(HOST, h).send().await.unwrap();
            let raw = r
                .headers()
                .get("set-cookie")
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            raw.split(';').next().unwrap().to_string()
        }
    };
    let cookie1 = get_cookie().await;
    let cookie2 = get_cookie().await;

    // 1. Status endpoint reports can_self_upgrade = true on writable MYNOTE_UPGRADE_BIN_DIR
    let st_resp: Value = client
        .get(format!("http://{host_hdr}/v1/local/upgrade/status"))
        .header(HOST, &host_hdr)
        .header(COOKIE, &cookie1)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_resp["ok"], true);
    assert_eq!(st_resp["data"]["can_self_upgrade"], true);

    let origin_hdr = format!("http://{host_hdr}");
    // 2. Commit without Origin -> 403 SEC-05 CSRF guard
    let no_origin = client
        .post(format!("http://{host_hdr}/v1/local/upgrade/commit"))
        .header(HOST, &host_hdr)
        .header(COOKIE, &cookie1)
        .json(&json!({ "confirm_nonce": "bogus" }))
        .send()
        .await
        .unwrap();
    assert_eq!(no_origin.status(), StatusCode::FORBIDDEN);

    // 2b. Commit with missing/bogus nonce -> 428 UI_CONFIRMATION_REQUIRED
    let bad_commit = client
        .post(format!("http://{host_hdr}/v1/local/upgrade/commit"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie1)
        .json(&json!({ "confirm_nonce": "bogus" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_commit.status(), StatusCode::PRECONDITION_REQUIRED);

    // 3. Prepare returns nonce; cross-session commit MUST fail with 428
    let prep_resp: Value = client
        .post(format!("http://{host_hdr}/v1/local/upgrade/prepare"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie1)
        .json(&json!({ "target_version": "0.9.9" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prep_resp["ok"], true);
    let nonce = prep_resp["data"]["confirm_nonce"].as_str().unwrap().to_string();

    let cross_sess = client
        .post(format!("http://{host_hdr}/v1/local/upgrade/commit"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie2)
        .json(&json!({ "confirm_nonce": &nonce }))
        .send()
        .await
        .unwrap();
    assert_eq!(cross_sess.status(), StatusCode::PRECONDITION_REQUIRED);

    // 4. Valid session commit launches detached mock installer
    let ok_commit = client
        .post(format!("http://{host_hdr}/v1/local/upgrade/commit"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie1)
        .json(&json!({ "confirm_nonce": &nonce }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_commit.status(), StatusCode::OK);

    // 5. Replaying same nonce -> 428
    let replay = client
        .post(format!("http://{host_hdr}/v1/local/upgrade/commit"))
        .header(HOST, &host_hdr)
        .header(ORIGIN, &origin_hdr)
        .header(COOKIE, &cookie1)
        .json(&json!({ "confirm_nonce": &nonce }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::PRECONDITION_REQUIRED);

    // Wait for detached installer to finish
    let mut succeeded = false;
    for _ in 0..50 {
        if let Some(job) = mynote_cli::upgrade::read_upgrade_status(&data_dir) {
            if job.phase == mynote_cli::upgrade::UpgradeJobPhase::Succeeded {
                succeeded = true;
                break;
            }
            if job.phase == mynote_cli::upgrade::UpgradeJobPhase::Failed {
                panic!("detached upgrade failed: {job:?}");
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(succeeded, "detached upgrade did not transition to succeeded");
    assert_eq!(
        std::fs::read(data_dir.join("backups/mynote.prev")).unwrap(),
        b"old-binary"
    );
    assert!(data_dir.join("mynote.db").is_file());
    let new_ver = Command::new(bin_dir.join("mynote")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&new_ver.stdout).trim(), "mynote 0.9.9");

    daemon.shutdown();
    std::env::remove_var("MYNOTE_UPGRADE_BIN_DIR");
    std::env::remove_var("MYNOTE_UPGRADE_BASE_URL");
    std::env::remove_var("MYNOTE_UPGRADE_NO_RESTART");
    let _ = std::fs::remove_dir_all(&tmp);
}
