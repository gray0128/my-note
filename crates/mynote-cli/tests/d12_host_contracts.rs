//! D12 minimal host support contract suite (`docs/official-plugins-spec.md` §2.1–§2.3 & §4.3 row 2,
//! `docs/interface-contracts.md` §2.3, §2.4 & §3.2, Issue #110):
//! 1. §2.1 `MYNOTE_BIN` (explicit override validation, `\\?\` verbatim prefix stripping, Cargo test
//!    binary parent/sibling resolution, and non-`$PATH` binary execution) + read-only `MYNOTE_DEVICE_ID`
//!    injection (absent before `mynote.db` init with zero file creation, present after init across CLI & Daemon);
//! 2. §2.2 `resolve_or_create_plugin_buffer`: atomic on-demand named buffer creation with zero duplicate tabs,
//!    strict `/v1/local/ws` `buffers_changed` BEFORE `blocks_changed` broadcast order across both
//!    `PluginResult::InsertBlock` (`POST /invoke` & `reactor`) and `exec` subprocess callbacks
//!    (`MYNOTE_BIN add --buf` & `MYNOTE_BIN clip promote --buf` with `MYNOTE_EXEC_PLUGIN_ID` + `ExecScope::BlockInsert`),
//!    `NOT_FOUND` on non-existent 26-char ULIDs, `PLUGIN_EXECUTION_FAILED` on `exec` `mynote buf create`,
//!    and `NOT_FOUND` on normal CLI/REST calls without `MYNOTE_EXEC_PLUGIN_ID` (even with `--actor plugin:...`);
//! 3. §2.3 `<data_dir>/plugin_options.json` (`0600` / Windows Protected NTFS DACL) + OS credential store
//!    `PluginOptionKind::Secret` via `mynote ext config` & `GET / PUT /v1/local/plugins/:id/options`,
//!    `configured_secrets: string[]` on `PluginSummaryDto`, zero plaintext secret echo anywhere,
//!    three-tier precedence (`manifest default < persisted + OS secret < caller_args`) across WASM & `exec`,
//!    and Tier 2 `module.wasm` secret isolation.

use axum::http::header::{COOKIE, HOST, ORIGIN};
use axum::http::HeaderValue;
use futures_util::StreamExt;
use mynote_cli::daemon::{start_daemon_with_plugins_dir, DaemonConfig, RunningDaemon};
use mynote_cli::exec_host::{resolve_mynote_bin_with, ENV_MYNOTE_BIN, ENV_MYNOTE_DEVICE_ID};
use mynote_core::error::ErrorCode;
use mynote_store::{ClipItemRow, LocalStore};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(1);

fn temp_test_dir(prefix: &str) -> PathBuf {
    let id = NEXT_TEST_ID.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("mn-d12-{prefix}-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn install_json_inspect_plugin(plugins_dir: &Path) {
    let src = repo_root().join("plugins").join("json-inspect");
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

fn run_cli_with_bin(
    bin: &Path,
    data_dir: &Path,
    plugins_dir: &Path,
    args: &[&str],
    stdin_bytes: Option<&[u8]>,
    extra_env: &[(&str, &str)],
) -> Output {
    let home = data_dir.join("home");
    let xdg_cfg = data_dir.join("xdg_cfg");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&xdg_cfg).unwrap();

    let mut cmd = Command::new(bin);
    cmd.args(args)
        .env("MYNOTE_DATA_DIR", data_dir)
        .env("MYNOTE_PLUGINS_DIR", plugins_dir)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("NO_PROXY", "*")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for &(k, v) in extra_env {
        cmd.env(k, v);
    }
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().expect("spawn mynote binary");
    if let Some(input) = stdin_bytes {
        use std::io::Write;
        if let Some(mut sin) = child.stdin.take() {
            sin.write_all(input).unwrap();
        }
    }
    child.wait_with_output().unwrap()
}

fn run_cli_isolated(
    data_dir: &Path,
    plugins_dir: &Path,
    args: &[&str],
    stdin_bytes: Option<&[u8]>,
    extra_env: &[(&str, &str)],
) -> Output {
    run_cli_with_bin(
        Path::new(env!("CARGO_BIN_EXE_mynote")),
        data_dir,
        plugins_dir,
        args,
        stdin_bytes,
        extra_env,
    )
}

fn parse_json_stdout(out: &Output) -> Value {
    let s = std::str::from_utf8(&out.stdout).expect("valid UTF-8 stdout");
    assert!(
        s.ends_with('\n'),
        "expected trailing newline in --json stdout: {s:?}"
    );
    let trimmed = &s[..s.len() - 1];
    assert!(
        !trimmed.contains('\n'),
        "expected single-line JSON envelope: {s:?}"
    );
    serde_json::from_str(trimmed).expect("valid JSON envelope")
}

async fn authenticate_daemon_http(
    daemon: &RunningDaemon,
) -> (reqwest::Client, String, String, String, String) {
    let port = daemon.port;
    let base = format!("http://127.0.0.1:{port}");
    let host_hdr = format!("localhost:{port}");
    let origin_hdr = format!("http://localhost:{port}");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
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
    (client, base, host_hdr, origin_hdr, session_cookie)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d12_mynote_bin_and_device_id_injection() {
    let compiled_mynote = PathBuf::from(env!("CARGO_BIN_EXE_mynote"));

    // 1. Unit-level `resolve_mynote_bin_with`: override validation, verbatim prefix stripping, & deps/ parent probing
    assert_eq!(
        resolve_mynote_bin_with(Some("/opt/custom/mynote-bin"), Some(&compiled_mynote)).unwrap(),
        PathBuf::from("/opt/custom/mynote-bin")
    );
    for forbidden in [
        "evil.bat",
        "EVIL.CMD",
        "sneaky.bat. ",
        "cmd",
        "cmd.exe",
        "   ",
        "/tmp/bad\nbin",
        "/tmp/bad\0bin",
    ] {
        let err = resolve_mynote_bin_with(Some(forbidden), Some(&compiled_mynote)).unwrap_err();
        assert_eq!(
            err.code(),
            ErrorCode::PluginInvalidManifest,
            "expected PluginInvalidManifest for override {forbidden:?}"
        );
    }

    assert_eq!(
        resolve_mynote_bin_with(None, Some(Path::new(r"\\?\C:\Program Files\MyNote\mynote.exe"))).unwrap(),
        PathBuf::from(r"C:\Program Files\MyNote\mynote.exe")
    );

    let deps_test_exe = std::env::current_exe().unwrap();
    let resolved_from_test = resolve_mynote_bin_with(None, Some(&deps_test_exe)).unwrap();
    assert!(
        resolved_from_test.is_file(),
        "resolve_mynote_bin_with on test binary must locate compiled mynote: {resolved_from_test:?}"
    );
    assert_eq!(
        fs::canonicalize(&resolved_from_test).unwrap(),
        fs::canonicalize(&compiled_mynote).unwrap()
    );

    // Also verify Rust 1.100+ 5-level `target/debug/build/<pkg>/<hash>/out/<test>` layout directly:
    let layout_root = temp_test_dir("cargo1100-layout");
    let fake_debug_dir = layout_root.join("target").join("debug");
    let fake_out_dir = fake_debug_dir
        .join("build")
        .join("mynote-cli")
        .join("a55053d5d047b66e")
        .join("out");
    fs::create_dir_all(&fake_out_dir).unwrap();
    let fake_bin_name = if cfg!(windows) { "mynote.exe" } else { "mynote" };
    let fake_mynote = fake_debug_dir.join(fake_bin_name);
    fs::copy(&compiled_mynote, &fake_mynote).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fake_mynote, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let fake_test_exe = fake_out_dir.join(if cfg!(windows) {
        "d12_host_contracts.exe"
    } else {
        "d12_host_contracts"
    });
    fs::write(&fake_test_exe, b"stub").unwrap();
    let resolved_deep = resolve_mynote_bin_with(None, Some(&fake_test_exe)).unwrap();
    assert_eq!(
        fs::canonicalize(&resolved_deep).unwrap(),
        fs::canonicalize(&fake_mynote).unwrap()
    );
    let _ = fs::remove_dir_all(&layout_root);

    // 2. Copy `mynote` into an isolated directory NOT in `$PATH` and strip target dir from `$PATH`
    let root = temp_test_dir("env-bin-dev");
    let uninitialized_data_dir = root.join("uninit_data");
    let data_dir = root.join("data");
    let plugins_dir = root.join("plugins");
    let isolated_bin_dir = root.join("off_path_bin");
    fs::create_dir_all(&plugins_dir).unwrap();
    fs::create_dir_all(&isolated_bin_dir).unwrap();

    let copied_bin_name = if cfg!(windows) { "mynote.exe" } else { "mynote" };
    let copied_bin = isolated_bin_dir.join(copied_bin_name);
    fs::copy(&compiled_mynote, &copied_bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&copied_bin, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let probe_dir = plugins_dir.join("env-probe");
    fs::create_dir_all(&probe_dir).unwrap();
    fs::write(
        probe_dir.join("main.py"),
        r#"import json, os, subprocess, sys
req = json.loads(sys.stdin.read())
action = req.get("action", "inspect-env")
mynote_bin = os.environ.get("MYNOTE_BIN", "")
device_id = os.environ.get("MYNOTE_DEVICE_ID")

if action == "callback-ls":
    res = subprocess.run([mynote_bin, "ls", "--json"], capture_output=True, text=True)
    if res.returncode != 0:
        sys.stderr.write(res.stderr)
        sys.exit(31)
    env_j = json.loads(res.stdout)
    count = len(env_j["data"])
    items = [
        {"key": "mynote_bin", "value": mynote_bin},
        {"key": "device_id", "value": device_id or "NONE"},
        {"key": "ls_count", "value": str(count)},
    ]
    sys.stdout.write(json.dumps({"kind": "view", "title": "Callback", "view": {"kind": "kv", "items": items}}) + "\n")
else:
    items = [
        {"key": "mynote_bin", "value": mynote_bin},
        {"key": "device_id", "value": device_id or "NONE"},
    ]
    sys.stdout.write(json.dumps({"kind": "view", "title": "Env", "view": {"kind": "kv", "items": items}}) + "\n")
"#,
    )
    .unwrap();
    fs::write(
        probe_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "env-probe"
name = "Env Probe"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
scopes = ["block:read"]

[entry]
launcher = "python"
script = "main.py"

[[contributes.commands]]
id = "inspect-env"
title = "Inspect Env"

[[contributes.commands]]
id = "callback-ls"
title = "Callback Ls"
"#,
    )
    .unwrap();

    // Build a sanitized PATH that excludes both Cargo's target directory and `isolated_bin_dir`
    let cargo_bin_dir = compiled_mynote.parent().unwrap();
    let orig_path = std::env::var_os("PATH").unwrap_or_default();
    let filtered_paths: Vec<PathBuf> = std::env::split_paths(&orig_path)
        .filter(|p| p != cargo_bin_dir && p != &isolated_bin_dir)
        .collect();
    let stripped_path = std::env::join_paths(filtered_paths)
        .unwrap()
        .to_string_lossy()
        .to_string();

    // 2a. Uninitialized `data_dir` (`mynote.db` does NOT exist): `MYNOTE_BIN` points to `copied_bin`,
    // `MYNOTE_DEVICE_ID` is NOT set, and ZERO SQLite files are created!
    let uninit_out = run_cli_with_bin(
        &copied_bin,
        &uninitialized_data_dir,
        &plugins_dir,
        &["ext", "run", "env-probe", "--command", "inspect-env", "--json"],
        None,
        &[("PATH", &stripped_path)],
    );
    assert_eq!(
        uninit_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&uninit_out.stderr)
    );
    let uninit_json = parse_json_stdout(&uninit_out);
    let uninit_items = uninit_json["data"]["result"]["view"]["items"].as_array().unwrap();
    let injected_bin_str = uninit_items[0]["value"].as_str().unwrap();
    assert_eq!(
        fs::canonicalize(injected_bin_str).unwrap(),
        fs::canonicalize(&copied_bin).unwrap(),
        "MYNOTE_BIN must resolve to the off-PATH copied mynote binary"
    );
    assert_eq!(
        uninit_items[1]["value"].as_str(),
        Some("NONE"),
        "MYNOTE_DEVICE_ID must not be injected when mynote.db does not exist"
    );
    assert!(
        !uninitialized_data_dir.join("mynote.db").exists(),
        "probing device_id must never create mynote.db in an uninitialized directory"
    );

    // 2b. Initialize `data_dir`, then invoke `callback-ls` off-$PATH: `MYNOTE_DEVICE_ID` matches `store.device_id()`
    // and child script invokes `os.environ["MYNOTE_BIN"]` directly without `$PATH`!
    let expected_device_id = {
        let mut store = LocalStore::open(&data_dir).unwrap();
        store
            .add_block("scratch", "first note", Some("text"), None, "human", None)
            .unwrap();
        store.device_id().to_string()
    };
    assert!(expected_device_id.starts_with("dev_"));

    let init_out = run_cli_with_bin(
        &copied_bin,
        &data_dir,
        &plugins_dir,
        &["ext", "run", "env-probe", "--command", "callback-ls", "--json"],
        None,
        &[("PATH", &stripped_path)],
    );
    assert_eq!(
        init_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let init_json = parse_json_stdout(&init_out);
    let init_items = init_json["data"]["result"]["view"]["items"].as_array().unwrap();
    assert_eq!(init_items[1]["value"].as_str(), Some(expected_device_id.as_str()));
    assert_eq!(init_items[2]["value"].as_str(), Some("1"));

    // 2c. Explicit `MYNOTE_BIN` override on CLI is preserved verbatim after validation
    let custom_override = copied_bin.to_string_lossy().to_string();
    let override_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "env-probe", "--command", "inspect-env", "--json"],
        None,
        &[(ENV_MYNOTE_BIN, &custom_override)],
    );
    assert_eq!(override_out.status.code(), Some(0));
    let override_json = parse_json_stdout(&override_out);
    assert_eq!(
        override_json["data"]["result"]["view"]["items"][0]["value"].as_str(),
        Some(custom_override.as_str())
    );

    // 2d. Daemon `POST /v1/local/plugins/env-probe/invoke` injects `MYNOTE_BIN` and `MYNOTE_DEVICE_ID`
    // matching `GET /v1/local/bootstrap` `device_id`
    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir.clone(),
    )
    .await
    .unwrap();
    let (client, base, host_hdr, origin_hdr, cookie) = authenticate_daemon_http(&daemon).await;

    let boot_json: Value = client
        .get(format!("{base}/v1/local/bootstrap"))
        .header("Host", &host_hdr)
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        boot_json["data"]["device_id"].as_str(),
        Some(expected_device_id.as_str())
    );

    let inv_json: Value = client
        .post(format!("{base}/v1/local/plugins/env-probe/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "command",
            "action_or_command_id": "inspect-env",
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(inv_json["ok"], true);
    let daemon_items = inv_json["data"]["result"]["view"]["items"].as_array().unwrap();
    assert!(
        Path::new(daemon_items[0]["value"].as_str().unwrap()).is_file(),
        "Daemon MYNOTE_BIN must point to an existing executable"
    );
    assert_eq!(
        daemon_items[1]["value"].as_str(),
        Some(expected_device_id.as_str()),
        "{ENV_MYNOTE_DEVICE_ID} in Daemon must match bootstrap device_id"
    );

    daemon.shutdown();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d12_plugin_buffer_auto_creation_ws_order_and_negative_boundaries() {
    let root = temp_test_dir("plugin-buf");
    let data_dir = root.join("data");
    let plugins_dir = root.join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();

    // Seed local store + one text clipboard item for `clip promote` testing
    let seeded_clip_id = "01JDF9CLIP0000000000000001";
    {
        let store = LocalStore::open(&data_dir).unwrap();
        store
            .upsert_clip_item(&ClipItemRow {
                clip_id: seeded_clip_id.to_string(),
                clip_kid: "01JDF9CKID0000000000000001".to_string(),
                device_id: store.device_id().to_string(),
                kind: "text".to_string(),
                mime: "text/plain".to_string(),
                source_mode: "explicit".to_string(),
                created_at_ms: 1_795_600_000_000,
                expires_at_ms: 1_798_192_000_000,
                text_preview: Some("@inbox triaged mobile note".to_string()),
                has_blob: false,
                blob_bytes: None,
                blob_sha256: None,
                width: None,
                height: None,
                thumb_mime: None,
                thumb_blob: None,
                local_blob_path: None,
            })
            .unwrap();
    }

    // Install `board-helper` (`exec`, `scopes = ["block:read", "block:insert", "clip:read"]`)
    let helper_dir = plugins_dir.join("board-helper");
    fs::create_dir_all(&helper_dir).unwrap();
    fs::write(
        helper_dir.join("main.py"),
        r#"import json, os, subprocess, sys
req = json.loads(sys.stdin.read())
act = req.get("action", "")
args = req.get("args", {})
bin_path = os.environ["MYNOTE_BIN"]
target_buf = args.get("buf", "handoff")

if act == "decl-insert":
    sys.stdout.write(json.dumps({
        "kind": "insert_block",
        "buffer": target_buf,
        "lang": "markdown",
        "content": args.get("text", "decl-block")
    }) + "\n")
elif act == "init-board":
    # Two CLI `add --buf` calls + one declarative `InsertBlock` into cold-start `target_buf`
    r1 = subprocess.run(
        [bin_path, "add", "overview-1", "--buf", target_buf, "--lang", "markdown", "--json"],
        capture_output=True, text=True
    )
    if r1.returncode != 0:
        sys.stderr.write(r1.stderr or r1.stdout)
        sys.exit(40 + r1.returncode)
    b1 = json.loads(r1.stdout)["data"]["block_id"]

    r2 = subprocess.run(
        [bin_path, "add", "task-2", "--buf", target_buf, "--lang", "markdown", "--after", b1, "--json"],
        capture_output=True, text=True
    )
    if r2.returncode != 0:
        sys.stderr.write(r2.stderr or r2.stdout)
        sys.exit(50 + r2.returncode)
    b2 = json.loads(r2.stdout)["data"]["block_id"]

    sys.stdout.write(json.dumps({
        "kind": "insert_block",
        "buffer": target_buf,
        "after_block_id": b2,
        "lang": "json",
        "content": "{\"schema\":\"mynote-agent-board/v1\"}"
    }) + "\n")
elif act == "promote-clip":
    clip_id = args["clip_id"]
    rp = subprocess.run(
        [bin_path, "clip", "promote", clip_id, "--buf", target_buf, "--json"],
        capture_output=True, text=True
    )
    if rp.returncode != 0:
        sys.stderr.write(rp.stderr or rp.stdout)
        sys.exit(60 + rp.returncode)
    blk_id = json.loads(rp.stdout)["data"]["block_id"]
    sys.stdout.write(json.dumps({"kind": "toast", "level": "success", "message": blk_id}) + "\n")
elif act == "try-buf-create":
    rb = subprocess.run(
        [bin_path, "buf", "create", "illegal-direct-buf", "--json"],
        capture_output=True, text=True
    )
    j = json.loads(rb.stdout)
    items = [
        {"key": "exit_code", "value": str(rb.returncode)},
        {"key": "error_code", "value": j["error"]["code"]},
    ]
    sys.stdout.write(json.dumps({"kind": "view", "title": "BufGuard", "view": {"kind": "kv", "items": items}}) + "\n")
else:
    sys.stdout.write(json.dumps({"kind": "noop"}) + "\n")
"#,
    )
    .unwrap();
    fs::write(
        helper_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "board-helper"
name = "Board Helper"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
scopes = ["block:read", "block:insert", "clip:read"]

[entry]
launcher = "python"
script = "main.py"

[[contributes.commands]]
id = "decl-insert"
title = "Declarative Insert"

[[contributes.commands]]
id = "init-board"
title = "Init Multi-Block Board"

[[contributes.commands]]
id = "promote-clip"
title = "Promote Clip Into Named Buffer"

[[contributes.commands]]
id = "try-buf-create"
title = "Attempt Forbidden Buf Create"
"#,
    )
    .unwrap();

    // 1. Offline CLI negative checks BEFORE starting Daemon:
    // Normal `mynote add --buf` and `mynote clip promote --buf` WITHOUT `MYNOTE_EXEC_PLUGIN_ID`
    // (even with `--actor plugin:board-helper` or `MYNOTE_ACTOR=plugin:board-helper`) MUST return exit 3 `NOT_FOUND`!
    for (args, env_vars) in [
        (
            vec!["add", "nope", "--buf", "missing-human-buf", "--json"],
            vec![],
        ),
        (
            vec![
                "--actor",
                "plugin:board-helper",
                "add",
                "nope",
                "--buf",
                "missing-spoof-buf",
                "--json",
            ],
            vec![],
        ),
        (
            vec!["add", "nope", "--buf", "missing-env-actor-buf", "--json"],
            vec![("MYNOTE_ACTOR", "plugin:board-helper")],
        ),
        (
            vec![
                "--actor",
                "plugin:board-helper",
                "clip",
                "promote",
                seeded_clip_id,
                "--buf",
                "missing-promote-buf",
                "--json",
            ],
            vec![],
        ),
    ] {
        let out = run_cli_isolated(&data_dir, &plugins_dir, &args, None, &env_vars);
        assert_eq!(
            out.status.code(),
            Some(3),
            "expected exit 3 NOT_FOUND for {args:?}"
        );
        let j = parse_json_stdout(&out);
        assert_eq!(j["error"]["code"], "NOT_FOUND");
    }

    // 2. Offline CLI `mynote ext run` auto-creates named buffers via both `MYNOTE_BIN add --buf` + `InsertBlock`
    //    AND `MYNOTE_BIN clip promote --buf`, with zero duplicate buffer tabs!
    let offline_init = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "board-helper",
            "--command",
            "init-board",
            "--arg",
            "buf=offline-handoff",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(
        offline_init.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&offline_init.stderr)
    );

    let offline_promote = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "board-helper",
            "--command",
            "promote-clip",
            "--arg",
            "buf=offline-inbox",
            "--arg",
            &format!("clip_id={seeded_clip_id}"),
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(
        offline_promote.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&offline_promote.stderr)
    );

    // Direct `mynote buf create` inside `exec` plugin must still be rejected with exit 7 `PLUGIN_EXECUTION_FAILED`!
    let buf_guard_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "board-helper",
            "--command",
            "try-buf-create",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(buf_guard_out.status.code(), Some(0));
    let buf_guard_j = parse_json_stdout(&buf_guard_out);
    let bg_items = buf_guard_j["data"]["result"]["view"]["items"].as_array().unwrap();
    assert_eq!(bg_items[0]["value"], "7");
    assert_eq!(bg_items[1]["value"], "PLUGIN_EXECUTION_FAILED");

    {
        let store = LocalStore::open(&data_dir).unwrap();
        let bufs = store.list_buffers().unwrap();
        let handoff_bufs: Vec<_> = bufs.iter().filter(|b| b.name == "offline-handoff").collect();
        assert_eq!(
            handoff_bufs.len(),
            1,
            "must create exactly 1 'offline-handoff' buffer"
        );
        let handoff_blocks = store.list_blocks(Some(&handoff_bufs[0].id), 20).unwrap();
        assert_eq!(handoff_blocks.len(), 3);
        assert!(handoff_blocks.iter().all(|b| b.actor == "plugin:board-helper"));

        let inbox_bufs: Vec<_> = bufs.iter().filter(|b| b.name == "offline-inbox").collect();
        assert_eq!(inbox_bufs.len(), 1);
        let inbox_blocks = store.list_blocks(Some(&inbox_bufs[0].id), 20).unwrap();
        assert_eq!(inbox_blocks.len(), 1);
        assert_eq!(inbox_blocks[0].actor, "plugin:board-helper");

        assert!(!bufs.iter().any(|b| b.name == "illegal-direct-buf"));
    }

    // 3. Start Daemon + connect `/v1/local/ws` to verify `buffers_changed` arrives strictly BEFORE `blocks_changed`!
    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir.clone(),
    )
    .await
    .unwrap();
    let (client, base, host_hdr, origin_hdr, cookie) = authenticate_daemon_http(&daemon).await;

    let mut ws_req = format!("ws://127.0.0.1:{}/v1/local/ws", daemon.port)
        .into_client_request()
        .unwrap();
    ws_req
        .headers_mut()
        .insert(HOST, HeaderValue::from_str(&host_hdr).unwrap());
    ws_req
        .headers_mut()
        .insert(ORIGIN, HeaderValue::from_str(&origin_hdr).unwrap());
    ws_req
        .headers_mut()
        .insert(COOKIE, HeaderValue::from_str(&cookie).unwrap());
    let (mut ws_stream, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();

    // 3a. Daemon `POST /v1/local/plugins/board-helper/invoke` (`PluginResult::InsertBlock` into new `"live-drops"`)
    let inv_resp = client
        .post(format!("{base}/v1/local/plugins/board-helper/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "command",
            "action_or_command_id": "decl-insert",
            "args": { "buf": "live-drops", "text": "drop-1" },
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(inv_resp.status().as_u16(), 200);
    let inv_j: Value = inv_resp.json().await.unwrap();
    let live_drops_buf_id = inv_j["data"]["receipt"]["buffer_id"]
        .as_str()
        .unwrap()
        .to_string();
    let live_drops_blk_id = inv_j["data"]["receipt"]["block_id"].as_str().unwrap().to_string();

    let mut saw_buffers_idx: Option<usize> = None;
    let mut saw_blocks_idx: Option<usize> = None;
    for step in 0..20 {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws_stream.next())
            .await
            .expect("WS frame timeout")
            .unwrap()
            .unwrap();
        let Message::Text(txt) = msg else {
            continue;
        };
        let frame: Value = serde_json::from_str(&txt).unwrap();
        let frame_type = frame["type"].as_str().unwrap_or("");
        if frame_type == "buffers_changed"
            && frame["upserted"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["id"] == live_drops_buf_id && b["name"] == "live-drops")
        {
            saw_buffers_idx.get_or_insert(step);
        } else if frame_type == "blocks_changed"
            && frame["upserted"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["id"] == live_drops_blk_id)
        {
            saw_blocks_idx.get_or_insert(step);
            break;
        }
    }
    let buf_i = saw_buffers_idx.expect("expected buffers_changed frame for 'live-drops'");
    let blk_i = saw_blocks_idx.expect("expected blocks_changed frame for new block");
    assert!(
        buf_i < blk_i,
        "buffers_changed (frame #{buf_i}) must be broadcast strictly before blocks_changed (frame #{blk_i})"
    );

    // 3b. Subprocess `LocalIpc` `ApplyRequest::AddBlock { create_named_buffer_if_missing: true }`
    //     via `init-board` into `"live-board"` while Daemon is online: WS broadcasts `buffers_changed`
    //     before first `blocks_changed`, and creates ZERO duplicate `"live-board"` buffers!
    let data_dir_for_cli = data_dir.clone();
    let plugins_dir_for_cli = plugins_dir.clone();
    let online_cli_out = tokio::task::spawn_blocking(move || {
        run_cli_isolated(
            &data_dir_for_cli,
            &plugins_dir_for_cli,
            &[
                "ext",
                "run",
                "board-helper",
                "--command",
                "init-board",
                "--arg",
                "buf=live-board",
                "--json",
            ],
            None,
            &[],
        )
    })
    .await
    .unwrap();
    assert_eq!(
        online_cli_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&online_cli_out.stderr)
    );

    let mut ipc_buf_idx: Option<usize> = None;
    let mut ipc_blk_idx: Option<usize> = None;
    let mut live_board_buf_id = String::new();
    for step in 0..30 {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws_stream.next())
            .await
            .expect("WS frame timeout on IPC AddBlock")
            .unwrap()
            .unwrap();
        let Message::Text(txt) = msg else {
            continue;
        };
        let frame: Value = serde_json::from_str(&txt).unwrap();
        let frame_type = frame["type"].as_str().unwrap_or("");
        if frame_type == "buffers_changed" {
            if let Some(found) = frame["upserted"]
                .as_array()
                .unwrap()
                .iter()
                .find(|b| b["name"] == "live-board")
            {
                live_board_buf_id = found["id"].as_str().unwrap().to_string();
                ipc_buf_idx.get_or_insert(step);
            }
        } else if frame_type == "blocks_changed"
            && !live_board_buf_id.is_empty()
            && frame["upserted"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["buffer_id"] == live_board_buf_id)
        {
            ipc_blk_idx.get_or_insert(step);
            break;
        }
    }
    assert!(
        ipc_buf_idx.expect("IPC buffers_changed") < ipc_blk_idx.expect("IPC blocks_changed"),
        "LocalIpc AddBlock must broadcast buffers_changed strictly before blocks_changed"
    );

    // 3c. Non-existent 26-char ULID selector & invalid selectors (>64 chars, empty, control chars) & REST POST /v1/local/blocks
    let missing_ulid = "01JDF8Y0000000000000000999";
    let ulid_resp = client
        .post(format!("{base}/v1/local/plugins/board-helper/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "command",
            "action_or_command_id": "decl-insert",
            "args": { "buf": missing_ulid },
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ulid_resp.status().as_u16(), 404);
    let ulid_j: Value = ulid_resp.json().await.unwrap();
    assert_eq!(ulid_j["error"]["code"], "NOT_FOUND");

    for bad_sel in ["   ", &"x".repeat(65), "bad\x07buf"] {
        let bad_resp = client
            .post(format!("{base}/v1/local/plugins/board-helper/invoke"))
            .header("Host", &host_hdr)
            .header("Origin", &origin_hdr)
            .header("Cookie", &cookie)
            .json(&serde_json::json!({
                "slot": "command",
                "action_or_command_id": "decl-insert",
                "args": { "buf": bad_sel },
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_resp.status().as_u16(), 400, "expected 400 for {bad_sel:?}");
        let bad_j: Value = bad_resp.json().await.unwrap();
        assert_eq!(bad_j["error"]["code"], "INVALID_ARGUMENT");
    }

    // Normal REST `POST /v1/local/blocks` with unknown buffer name MUST still return 404 `NOT_FOUND`!
    let rest_blk_resp = client
        .post(format!("{base}/v1/local/blocks"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "buffer_id": "rest-nonexistent-buf",
            "lang": "text",
            "content": "should not auto-create",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(rest_blk_resp.status().as_u16(), 404);

    // Confirm buffer counts: exactly 1 `"live-board"` with 3 blocks, and zero bogus ULID / REST buffers
    let bufs_resp: Value = client
        .get(format!("{base}/v1/local/buffers"))
        .header("Host", &host_hdr)
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let buf_arr = bufs_resp["data"].as_array().unwrap();
    assert_eq!(buf_arr.iter().filter(|b| b["name"] == "live-board").count(), 1);
    assert!(!buf_arr.iter().any(|b| b["name"] == missing_ulid));
    assert!(!buf_arr.iter().any(|b| b["name"] == "rest-nonexistent-buf"));

    let _ = ws_stream.close(None).await;
    daemon.shutdown();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d12_ext_config_daemon_options_zero_secret_echo_and_three_tier_merge() {
    let root = temp_test_dir("ext-cfg");
    let data_dir = root.join("data");
    let plugins_dir = root.join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();

    // 1. Install `json-inspect` (real zero-import Tier 2 WASM plugin) + `cfg-probe` (`exec` plugin with secret)
    install_json_inspect_plugin(&plugins_dir);

    let cfg_dir = plugins_dir.join("cfg-probe");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::write(
        cfg_dir.join("main.py"),
        r#"import hashlib, json, sys
req = json.loads(sys.stdin.read())
args = req.get("args", {})
tok = args.get("api_token", "")
tok_digest = hashlib.sha256(tok.encode("utf-8")).hexdigest()[:16] if tok else "MISSING"
items = [
    {"key": "endpoint", "value": str(args.get("endpoint"))},
    {"key": "retries", "value": str(args.get("retries"))},
    {"key": "enabled", "value": str(args.get("enabled")).lower()},
    {"key": "token_sha16", "value": tok_digest},
]
sys.stdout.write(json.dumps({"kind": "view", "title": "MergedArgs", "view": {"kind": "kv", "items": items}}) + "\n")
"#,
    )
    .unwrap();
    fs::write(
        cfg_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "cfg-probe"
name = "Config Probe"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
scopes = []

[entry]
launcher = "python"
script = "main.py"

[[options]]
key = "endpoint"
kind = "string"
default = "https://default.example"

[[options]]
key = "retries"
kind = "number"
default = 3

[[options]]
key = "enabled"
kind = "boolean"
default = false

[[options]]
key = "api_token"
kind = "secret"

[[contributes.commands]]
id = "dump"
title = "Dump Effective Args"
"#,
    )
    .unwrap();

    // 2. CLI `mynote ext config` read-only, `--set`, secret guards, `--set-secret` piped stdin, & `--unset`
    let ro_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "config", "cfg-probe", "--json"],
        None,
        &[],
    );
    assert_eq!(ro_out.status.code(), Some(0));
    let ro_j = parse_json_stdout(&ro_out);
    assert_eq!(ro_j["data"]["plugin_id"], "cfg-probe");
    assert_eq!(ro_j["data"]["values"], serde_json::json!({}));
    assert_eq!(
        ro_j["data"]["effective_values"],
        serde_json::json!({
            "endpoint": "https://default.example",
            "retries": 3,
            "enabled": false,
        })
    );
    assert_eq!(ro_j["data"]["configured_secrets"], serde_json::json!([]));

    // `--set` on a `secret` key MUST fail with exit 2 `INVALID_ARGUMENT` and write nothing!
    let bad_set_sec = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "cfg-probe",
            "--set",
            "api_token=NEVER_PERSIST_CLI_ARGV",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(bad_set_sec.status.code(), Some(2));
    assert_eq!(
        parse_json_stdout(&bad_set_sec)["error"]["code"],
        "INVALID_ARGUMENT"
    );
    assert!(!data_dir.join("plugin_options.json").exists());

    // `--set-secret key=val` MUST also fail with exit 2 `INVALID_ARGUMENT`!
    let bad_eq_sec = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "cfg-probe",
            "--set-secret",
            "api_token=NEVER_ALLOW_INLINE",
            "--json",
        ],
        Some(b"ignored\n"),
        &[],
    );
    assert_eq!(bad_eq_sec.status.code(), Some(2));
    assert_eq!(
        parse_json_stdout(&bad_eq_sec)["error"]["code"],
        "INVALID_ARGUMENT"
    );

    // Valid `--set` + `--set-secret` (stripping single trailing `\r\n`, NOT interior or second newline if absent)
    let cli_secret = "cli_SUPER_SECRET_TOKEN_777";
    let expected_cli_sha16 = {
        use sha2::{Digest, Sha256};
        let d = Sha256::digest(cli_secret.as_bytes());
        d[..8].iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let set_ok = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "cfg-probe",
            "--set",
            "endpoint=https://persisted.example",
            "--set",
            "retries=5",
            "--set",
            "enabled=true",
            "--set-secret",
            "api_token",
            "--json",
        ],
        Some(format!("{cli_secret}\r\n").as_bytes()),
        &[],
    );
    assert_eq!(
        set_ok.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&set_ok.stderr)
    );
    let set_ok_raw = String::from_utf8_lossy(&set_ok.stdout).to_string();
    assert!(
        !set_ok_raw.contains(cli_secret),
        "ext config --json MUST NEVER echo secret plaintext"
    );
    let set_ok_j = parse_json_stdout(&set_ok);
    assert_eq!(
        set_ok_j["data"]["configured_secrets"],
        serde_json::json!(["api_token"])
    );
    assert_eq!(
        set_ok_j["data"]["values"],
        serde_json::json!({
            "endpoint": "https://persisted.example",
            "retries": 5,
            "enabled": true,
        })
    );

    // Empty piped stdin (`""` and `"\r\n"`) on `--set-secret` MUST fail with exit 2 `EMPTY_STDIN_REFUSED`
    // and MUST NOT overwrite the previously stored `cli_secret`!
    for empty_input in [&b""[..], &b"\n"[..], &b"\r\n"[..]] {
        let empty_sec = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &[
                "ext",
                "config",
                "cfg-probe",
                "--set-secret",
                "api_token",
                "--json",
            ],
            Some(empty_input),
            &[],
        );
        assert_eq!(empty_sec.status.code(), Some(2));
        assert_eq!(
            parse_json_stdout(&empty_sec)["error"]["code"],
            "EMPTY_STDIN_REFUSED"
        );
    }

    // Verify zero secret plaintext in `mynote ext config` human mode, `mynote ext ls` JSON/human, & `plugin_options.json`
    for inspect_args in [
        &["ext", "config", "cfg-probe"][..],
        &["ext", "ls", "--json"][..],
        &["ext", "ls"][..],
    ] {
        let out = run_cli_isolated(&data_dir, &plugins_dir, inspect_args, None, &[]);
        assert_eq!(out.status.code(), Some(0));
        let stdout_s = String::from_utf8_lossy(&out.stdout);
        assert!(
            !stdout_s.contains(cli_secret),
            "command {inspect_args:?} leaked secret in stdout: {stdout_s}"
        );
    }
    let ls_j = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "ls", "--json"],
        None,
        &[],
    ));
    let cfg_summary = ls_j["data"]["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "cfg-probe")
        .unwrap();
    assert_eq!(
        cfg_summary["configured_secrets"],
        serde_json::json!(["api_token"])
    );
    let disk_opts = fs::read_to_string(data_dir.join("plugin_options.json")).unwrap();
    assert!(!disk_opts.contains(cli_secret));

    // 3. CLI three-tier merge on `cfg-probe` (`exec`) AND `json-inspect` (`wasm`):
    // 3a. Persisted + OS secret active
    let run_persisted = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "cfg-probe", "--json"],
        None,
        &[],
    );
    assert_eq!(run_persisted.status.code(), Some(0));
    let rp_items = parse_json_stdout(&run_persisted)["data"]["result"]["view"]["items"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(rp_items[0]["value"], "https://persisted.example");
    assert_eq!(rp_items[1]["value"], "5");
    assert_eq!(rp_items[2]["value"], "true");
    assert_eq!(rp_items[3]["value"], expected_cli_sha16);

    // 3b. Explicit `--arg` overrides persisted non-secret and OS secret for this single invocation
    let caller_secret = "caller_ONCE_SECRET_888";
    let expected_caller_sha16 = {
        use sha2::{Digest, Sha256};
        let d = Sha256::digest(caller_secret.as_bytes());
        d[..8].iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let run_override = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "cfg-probe",
            "--arg",
            "retries=99",
            "--arg",
            &format!("api_token={caller_secret}"),
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(run_override.status.code(), Some(0));
    let ro_items = parse_json_stdout(&run_override)["data"]["result"]["view"]["items"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(ro_items[1]["value"], "99");
    assert_eq!(ro_items[3]["value"], expected_caller_sha16);

    // 3c. Real `json-inspect` WASM three-tier precedence: default `indent=2` < persisted `indent=0` < `--arg indent=4`
    let wasm_default = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "json-inspect", "canonical-json", "--stdin"],
        Some(br#"{"b":1,"a":2}"#),
        &[],
    );
    assert_eq!(
        String::from_utf8_lossy(&wasm_default.stdout),
        "{\n  \"a\": 2,\n  \"b\": 1\n}"
    );

    let set_wasm_compact = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "config", "json-inspect", "--set", "indent=0", "--json"],
        None,
        &[],
    );
    assert_eq!(set_wasm_compact.status.code(), Some(0));

    let wasm_persisted = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "json-inspect", "canonical-json", "--stdin"],
        Some(br#"{"b":1,"a":2}"#),
        &[],
    );
    assert_eq!(
        String::from_utf8_lossy(&wasm_persisted.stdout),
        "{\"a\":2,\"b\":1}"
    );

    let wasm_caller = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "json-inspect",
            "canonical-json",
            "--stdin",
            "--arg",
            "indent=4",
        ],
        Some(br#"{"b":1,"a":2}"#),
        &[],
    );
    assert_eq!(
        String::from_utf8_lossy(&wasm_caller.stdout),
        "{\n    \"a\": 2,\n    \"b\": 1\n}"
    );

    // 4. Daemon REST `GET / PUT /v1/local/plugins/:id/options`, `SEC-05` checks, & Tier 2 `module.wasm` isolation
    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir.clone(),
    )
    .await
    .unwrap();
    let (client, base, host_hdr, origin_hdr, cookie) = authenticate_daemon_http(&daemon).await;

    // 4a. SEC-05: PUT without Origin -> 403; GET without Cookie -> 401
    let no_origin_put = client
        .put(format!("{base}/v1/local/plugins/cfg-probe/options"))
        .header("Host", &host_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({ "values": { "retries": 1 } }))
        .send()
        .await
        .unwrap();
    assert_eq!(no_origin_put.status().as_u16(), 403);

    let no_cookie_get = client
        .get(format!("{base}/v1/local/plugins/cfg-probe/options"))
        .header("Host", &host_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(no_cookie_get.status().as_u16(), 401);

    // 4b. Reject secret in `values` and empty string in `secrets` with 400 `INVALID_ARGUMENT`
    for bad_body in [
        serde_json::json!({ "values": { "api_token": "FORBIDDEN" } }),
        serde_json::json!({ "secrets": { "api_token": "" } }),
        serde_json::json!({ "values": { "enabled": "not-bool" } }),
    ] {
        let r = client
            .put(format!("{base}/v1/local/plugins/cfg-probe/options"))
            .header("Host", &host_hdr)
            .header("Origin", &origin_hdr)
            .header("Cookie", &cookie)
            .json(&bad_body)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 400, "expected 400 for {bad_body}");
        let j: Value = r.json().await.unwrap();
        assert_eq!(j["error"]["code"], "INVALID_ARGUMENT");
    }

    // 4c. Valid PUT updating `values`, rotating `secrets`, and unsetting `endpoint` back to manifest default
    let http_secret = "http_ROTATED_SECRET_TOKEN_999";
    let expected_http_sha16 = {
        use sha2::{Digest, Sha256};
        let d = Sha256::digest(http_secret.as_bytes());
        d[..8].iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let put_resp = client
        .put(format!("{base}/v1/local/plugins/cfg-probe/options"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "values": { "retries": 12 },
            "secrets": { "api_token": http_secret },
            "unset": ["endpoint"],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put_resp.status().as_u16(), 200);
    let put_raw = put_resp.text().await.unwrap();
    assert!(!put_raw.contains(http_secret));
    let put_j: Value = serde_json::from_str(&put_raw).unwrap();
    assert_eq!(
        put_j["data"]["effective_values"]["endpoint"],
        "https://default.example"
    );
    assert_eq!(put_j["data"]["effective_values"]["retries"], 12);
    assert_eq!(
        put_j["data"]["configured_secrets"],
        serde_json::json!(["api_token"])
    );

    // GET `/v1/local/plugins/:id/options` & GET `/v1/local/plugins` never echo `http_secret`
    let get_opt_raw = client
        .get(format!("{base}/v1/local/plugins/cfg-probe/options"))
        .header("Host", &host_hdr)
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!get_opt_raw.contains(http_secret));

    let list_raw = client
        .get(format!("{base}/v1/local/plugins"))
        .header("Host", &host_hdr)
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!list_raw.contains(http_secret));
    let list_j: Value = serde_json::from_str(&list_raw).unwrap();
    let d_summary = list_j["data"]["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "cfg-probe")
        .unwrap();
    assert_eq!(d_summary["configured_secrets"], serde_json::json!(["api_token"]));

    // Daemon `POST /v1/local/plugins/cfg-probe/invoke` merges rotated OS secret & persisted `retries=12`
    let d_inv: Value = client
        .post(format!("{base}/v1/local/plugins/cfg-probe/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({ "slot": "command", "action_or_command_id": "dump" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let d_items = d_inv["data"]["result"]["view"]["items"].as_array().unwrap();
    assert_eq!(d_items[0]["value"], "https://default.example");
    assert_eq!(d_items[1]["value"], "12");
    assert_eq!(d_items[3]["value"], expected_http_sha16);

    // Tier 2 `GET /v1/local/plugins/json-inspect/module.wasm` serves raw `.wasm` bytes only (zero secrets)
    let wasm_resp = client
        .get(format!("{base}/v1/local/plugins/json-inspect/module.wasm"))
        .header("Host", &host_hdr)
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(wasm_resp.status().as_u16(), 200);
    assert_eq!(
        wasm_resp.headers().get("content-type").unwrap(),
        "application/wasm"
    );
    let wasm_bytes = wasm_resp.bytes().await.unwrap();
    assert!(wasm_bytes.starts_with(b"\0asm"));

    // Unsetting `api_token` via PUT removes it from OS credential store and `configured_secrets`
    let unset_sec_j: Value = client
        .put(format!("{base}/v1/local/plugins/cfg-probe/options"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({ "unset": ["api_token"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unset_sec_j["data"]["configured_secrets"], serde_json::json!([]));

    daemon.shutdown();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d12_dev_toolkit_cli_ext_run_ext_config_block_codecs_and_zero_byte_fuse() {
    let root = temp_test_dir("dev-toolkit");
    let data_dir = root.join("data");
    let plugins_dir = root.join("plugins");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&plugins_dir).unwrap();

    let src = repo_root().join("plugins").join("dev-toolkit");
    let dst = plugins_dir.join("dev-toolkit");
    fs::create_dir_all(&dst).unwrap();
    for name in ["plugin.toml", "dev_toolkit.wasm"] {
        fs::copy(src.join(name), dst.join(name)).unwrap();
    }

    // 1. `mynote ext ls --json`: discovers `dev-toolkit` under 50 KiB, tier2_capable, and 2 options
    let ls_out = run_cli_isolated(&data_dir, &plugins_dir, &["ext", "ls", "--json"], None, &[]);
    assert_eq!(ls_out.status.code(), Some(0));
    let ls_j = parse_json_stdout(&ls_out);
    assert_eq!(ls_j["data"]["errors"], serde_json::json!([]));
    let dt_summary = &ls_j["data"]["plugins"][0];
    assert_eq!(dt_summary["id"], "dev-toolkit");
    assert_eq!(dt_summary["runtime"], "wasm");
    assert_eq!(dt_summary["tier2_capable"], true);
    let wasm_sz = dt_summary["wasm_size_bytes"].as_u64().unwrap();
    assert!(wasm_sz < 50 * 1024, "dev_toolkit.wasm size {wasm_sz} >= 51200");

    // 2. `mynote ext config dev-toolkit` + `mynote ext run dev-toolkit semantic-diff` three-tier precedence
    let cfg_init = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "config", "dev-toolkit", "--json"],
        None,
        &[],
    ));
    assert_eq!(cfg_init["data"]["effective_values"]["indent"], 2);
    assert_eq!(cfg_init["data"]["effective_values"]["delimiter"], "===");

    let cfg_set = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "dev-toolkit",
            "--set",
            "indent=0",
            "--set",
            "delimiter=<<<RHS>>>",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(cfg_set.status.code(), Some(0));
    let cfg_set_j = parse_json_stdout(&cfg_set);
    assert_eq!(cfg_set_j["data"]["effective_values"]["indent"], 0);
    assert_eq!(cfg_set_j["data"]["effective_values"]["delimiter"], "<<<RHS>>>");

    // Persisted `indent=0` + `delimiter=<<<RHS>>>` merge automatically on `ext run`
    let diff_persisted = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "dev-toolkit", "semantic-diff", "--stdin", "--json"],
        Some(b"{\"b\":2,\"a\":1}\n<<<RHS>>>\n{\"a\":1,\"b\":2}"),
        &[],
    );
    assert_eq!(diff_persisted.status.code(), Some(0));
    let diff_p_j = parse_json_stdout(&diff_persisted);
    assert_eq!(diff_p_j["data"]["result"]["view"]["kind"], "diff");
    assert_eq!(diff_p_j["data"]["result"]["view"]["before"], "{\"a\":1,\"b\":2}");
    assert_eq!(diff_p_j["data"]["result"]["view"]["after"], "{\"a\":1,\"b\":2}");

    // Single-call `--arg indent=4` overrides persisted `indent=0` while keeping persisted `delimiter=<<<RHS>>>`
    let diff_override = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "dev-toolkit",
            "semantic-diff",
            "--stdin",
            "--arg",
            "indent=4",
            "--json",
        ],
        Some(b"{\"b\":2,\"a\":1}\n<<<RHS>>>\n{\"a\":1,\"b\":2}"),
        &[],
    );
    assert_eq!(diff_override.status.code(), Some(0));
    let diff_o_j = parse_json_stdout(&diff_override);
    assert_eq!(
        diff_o_j["data"]["result"]["view"]["before"],
        "{\n    \"a\": 1,\n    \"b\": 2\n}"
    );

    // Unset restores `indent=2` and `delimiter="==="`
    let cfg_unset = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "dev-toolkit",
            "--unset",
            "indent",
            "--unset",
            "delimiter",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(cfg_unset.status.code(), Some(0));
    let cfg_unset_j = parse_json_stdout(&cfg_unset);
    assert_eq!(cfg_unset_j["data"]["effective_values"]["indent"], 2);
    assert_eq!(cfg_unset_j["data"]["effective_values"]["delimiter"], "===");

    // 3. `mynote ext run dev-toolkit inspect-tokens` & `inline-hints`
    let tok_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "dev-toolkit", "inspect-tokens", "--stdin", "--json"],
        Some(b"ts=1700000000\nhttps://my.example/path?q=hello%20world\n10.0.0.0/24\n0 6 * * 1-5"),
        &[],
    );
    assert_eq!(tok_out.status.code(), Some(0));
    let tok_j = parse_json_stdout(&tok_out);
    assert_eq!(tok_j["data"]["result"]["view"]["kind"], "kv");
    let kv_map: std::collections::BTreeMap<String, String> = tok_j["data"]["result"]["view"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| {
            (
                it["key"].as_str().unwrap().to_string(),
                it["value"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(kv_map.get("epoch.1700000000").unwrap(), "2023-11-14T22:13:20Z");
    assert_eq!(kv_map.get("query.q").unwrap(), "hello world");
    assert_eq!(kv_map.get("cidr.usable_hosts").unwrap(), "254");
    assert_eq!(kv_map.get("cron.expr").unwrap(), "0 6 * * 1-5");

    let hints_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "dev-toolkit",
            "inline-hints",
            "--slot",
            "inspector",
            "--stdin",
            "--json",
        ],
        Some(b"skip\n1700000000\n10.0.0.1/32"),
        &[],
    );
    assert_eq!(hints_out.status.code(), Some(0));
    let hints_j = parse_json_stdout(&hints_out);
    let anns = hints_j["data"]["result"]["annotations"].as_array().unwrap();
    assert_eq!(anns.len(), 2);
    assert_eq!(anns[0]["line"], 2);
    assert_eq!(anns[0]["copy"], "2023-11-14T22:13:20Z");
    assert_eq!(anns[1]["line"], 3);
    assert_eq!(anns[1]["copy"], "10.0.0.1 - 10.0.0.1");

    // 4. Stored-block codecs (`base64-encode` -> `base64-decode`, `url-encode` -> `url-decode`) + forced actor
    let original_text = "token=你好&scope=read+clip";
    let add_j = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", original_text, "--lang", "text", "--json"],
        None,
        &[],
    ));
    let blk_id = add_j["data"]["block_id"].as_str().unwrap().to_string();

    for (encode_act, decode_act) in [("base64-encode", "base64-decode"), ("url-encode", "url-decode")] {
        let enc_run = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &[
                "--actor",
                "user:spoof",
                "ext",
                "run",
                "dev-toolkit",
                encode_act,
                "--block",
                &blk_id,
                "--json",
            ],
            None,
            &[],
        );
        assert_eq!(enc_run.status.code(), Some(0), "{encode_act} failed");
        let enc_j = parse_json_stdout(&enc_run);
        assert_eq!(enc_j["data"]["actor"], "plugin:dev-toolkit");
        let mid = parse_json_stdout(&run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &["block", "get", &blk_id, "--json"],
            None,
            &[],
        ));
        assert_ne!(mid["data"]["content"].as_str().unwrap(), original_text);
        assert_eq!(mid["data"]["versions"][0]["actor"], "plugin:dev-toolkit");

        let dec_run = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &[
                "ext",
                "run",
                "dev-toolkit",
                decode_act,
                "--block",
                &blk_id,
                "--json",
            ],
            None,
            &[],
        );
        assert_eq!(dec_run.status.code(), Some(0), "{decode_act} failed");
        let restored = parse_json_stdout(&run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &["block", "get", &blk_id, "--json"],
            None,
            &[],
        ));
        assert_eq!(restored["data"]["content"], original_text);
    }

    // 5. Non-empty zero-byte fuse on stored block: exit 7 `PLUGIN_EXECUTION_FAILED` with ZERO database writes
    let ws_j = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", "   \t  ", "--lang", "text", "--json"],
        None,
        &[],
    ));
    let ws_blk_id = ws_j["data"]["block_id"].as_str().unwrap().to_string();
    let ws_head_before = ws_j["data"]["op_id"].as_str().unwrap().to_string();

    let fuse_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "dev-toolkit",
            "base64-decode",
            "--block",
            &ws_blk_id,
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(fuse_out.status.code(), Some(7));
    assert_eq!(
        parse_json_stdout(&fuse_out)["error"]["code"],
        "PLUGIN_EXECUTION_FAILED"
    );
    let ws_after = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["block", "get", &ws_blk_id, "--json"],
        None,
        &[],
    ));
    assert_eq!(ws_after["data"]["content"], "   \t  ");
    assert_eq!(
        ws_after["data"]["head_op_ids"],
        serde_json::json!([ws_head_before])
    );

    // 6. Daemon Tier 2 `GET /v1/local/plugins/dev-toolkit/module.wasm` & Tier 1 `POST /invoke`
    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir.clone(),
    )
    .await
    .unwrap();
    let (client, base, host_hdr, origin_hdr, cookie) = authenticate_daemon_http(&daemon).await;

    let mod_resp = client
        .get(format!("{base}/v1/local/plugins/dev-toolkit/module.wasm"))
        .header(HOST, HeaderValue::from_str(&host_hdr).unwrap())
        .header(COOKIE, HeaderValue::from_str(&cookie).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(mod_resp.status().as_u16(), 200);
    assert_eq!(
        mod_resp.headers().get("content-type").unwrap(),
        "application/wasm"
    );
    let served_wasm = mod_resp.bytes().await.unwrap();
    assert_eq!(
        served_wasm.as_ref(),
        fs::read(dst.join("dev_toolkit.wasm")).unwrap()
    );

    let inv_resp = client
        .post(format!("{base}/v1/local/plugins/dev-toolkit/invoke"))
        .header(HOST, HeaderValue::from_str(&host_hdr).unwrap())
        .header(ORIGIN, HeaderValue::from_str(&origin_hdr).unwrap())
        .header(COOKIE, HeaderValue::from_str(&cookie).unwrap())
        .json(&serde_json::json!({
            "slot": "command",
            "action_or_command_id": "semantic-diff",
            "content": "{\"y\":2,\"x\":1}",
            "args": { "indent": 0, "right": "{\"x\":1,\"y\":2}" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(inv_resp.status().as_u16(), 200);
    let inv_j: Value = inv_resp.json().await.unwrap();
    assert_eq!(inv_j["data"]["result"]["view"]["before"], "{\"x\":1,\"y\":2}");
    assert_eq!(inv_j["data"]["result"]["view"]["after"], "{\"x\":1,\"y\":2}");

    daemon.shutdown();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d12_ext_install_info_and_uninstall_cli_and_daemon() {
    let root = temp_test_dir("ext-lifecycle");
    let data_dir = root.join("data");
    let plugins_dir = root.join("plugins");
    let staging_dir = root.join("staging");
    fs::create_dir_all(&plugins_dir).unwrap();
    fs::create_dir_all(&staging_dir).unwrap();

    // 1. Source plugin with options + secret
    let src_plugin = staging_dir.join("life-probe-src");
    fs::create_dir_all(&src_plugin).unwrap();
    fs::write(
        src_plugin.join("main.py"),
        r#"import json, sys
req = json.loads(sys.stdin.read())
sys.stdout.write(json.dumps({"kind": "notice", "level": "info", "message": "ok"}) + "\n")
"#,
    )
    .unwrap();
    fs::write(
        src_plugin.join("plugin.toml"),
        r#"schema_version = 1
id = "life-probe"
name = "Lifecycle Probe"
version = "0.2.0"
description = "Lifecycle install/info/uninstall verification plugin."
slots = ["command"]
runtime = "exec"
scopes = ["block_read"]

[entry]
launcher = "python"
script = "main.py"

[[options]]
key = "tag"
kind = "string"
default = "inbox"

[[options]]
key = "webhook_secret"
kind = "secret"

[[contributes.commands]]
id = "ping"
title = "Ping Probe"
"#,
    )
    .unwrap();

    // 1a. `mynote ext install` succeeds, refuses overwrite without `--force`, succeeds with `--force`
    let install_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "install", src_plugin.to_str().unwrap(), "--json"],
        None,
        &[],
    );
    assert_eq!(
        install_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&install_out.stderr)
    );
    let install_j = parse_json_stdout(&install_out);
    assert_eq!(install_j["data"]["id"], "life-probe");
    assert_eq!(install_j["data"]["version"], "0.2.0");
    assert_eq!(install_j["data"]["scopes"], serde_json::json!(["block:read"]));
    assert!(plugins_dir.join("life-probe").join("plugin.toml").is_file());

    let dup_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "install", src_plugin.to_str().unwrap(), "--json"],
        None,
        &[],
    );
    assert_eq!(dup_out.status.code(), Some(2));
    assert_eq!(parse_json_stdout(&dup_out)["error"]["code"], "INVALID_ARGUMENT");

    let force_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "install",
            src_plugin.to_str().unwrap(),
            "--force",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(force_out.status.code(), Some(0));

    // 1b. Symlink inside source plugin directory is rejected before install
    #[cfg(unix)]
    {
        let bad_src = staging_dir.join("symlink-src");
        fs::create_dir_all(&bad_src).unwrap();
        fs::copy(src_plugin.join("main.py"), bad_src.join("main.py")).unwrap();
        fs::write(
            bad_src.join("plugin.toml"),
            fs::read_to_string(src_plugin.join("plugin.toml"))
                .unwrap()
                .replace("life-probe", "sym-probe"),
        )
        .unwrap();
        std::os::unix::fs::symlink(src_plugin.join("main.py"), bad_src.join("leak.py")).unwrap();

        let sym_out = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &["ext", "install", bad_src.to_str().unwrap(), "--json"],
            None,
            &[],
        );
        assert_ne!(sym_out.status.code(), Some(0));
        assert!(!plugins_dir.join("sym-probe").exists());
    }

    // 2. Configure option + secret, then inspect via `mynote ext info` (--json & human) with ZERO secret echo
    let secret_val = "sec-never-echo-998877";
    let cfg_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "life-probe",
            "--set",
            "tag=triage",
            "--set-secret",
            "webhook_secret",
            "--json",
        ],
        Some(secret_val.as_bytes()),
        &[],
    );
    assert_eq!(cfg_out.status.code(), Some(0));

    let info_json_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "info", "life-probe", "--json"],
        None,
        &[],
    );
    assert_eq!(info_json_out.status.code(), Some(0));
    let info_raw = String::from_utf8_lossy(&info_json_out.stdout);
    assert!(!info_raw.contains(secret_val), "secret leaked in ext info --json");
    let info_j = parse_json_stdout(&info_json_out);
    assert_eq!(
        info_j["data"]["summary"]["description"],
        "Lifecycle install/info/uninstall verification plugin."
    );
    assert_eq!(
        info_j["data"]["options_view"]["effective_values"]["tag"],
        "triage"
    );
    assert_eq!(
        info_j["data"]["options_view"]["configured_secrets"],
        serde_json::json!(["webhook_secret"])
    );
    assert!(!info_j["data"]["usage_examples"].as_array().unwrap().is_empty());

    let info_human_out = run_cli_isolated(&data_dir, &plugins_dir, &["ext", "info", "life-probe"], None, &[]);
    assert_eq!(info_human_out.status.code(), Some(0));
    let human_txt = String::from_utf8_lossy(&info_human_out.stdout);
    assert!(!human_txt.contains(secret_val), "secret leaked in human ext info");
    assert!(human_txt.contains("Lifecycle Probe"));
    assert!(human_txt.contains("webhook_secret"));

    // 3. CLI `mynote ext uninstall life-probe --purge-config --json` removes files + persisted options + secret
    let un_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "uninstall", "life-probe", "--purge-config", "--json"],
        None,
        &[],
    );
    assert_eq!(un_out.status.code(), Some(0));
    let un_j = parse_json_stdout(&un_out);
    assert_eq!(un_j["data"]["plugin_id"], "life-probe");
    assert_eq!(un_j["data"]["purged_config"], true);
    assert!(!plugins_dir.join("life-probe").exists());

    // Re-installing starts with clean default options and empty configured_secrets
    let reinstall_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "install", src_plugin.to_str().unwrap(), "--json"],
        None,
        &[],
    );
    assert_eq!(reinstall_out.status.code(), Some(0));
    let post_reinstall_info = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "info", "life-probe", "--json"],
        None,
        &[],
    ));
    assert_eq!(
        post_reinstall_info["data"]["options_view"]["effective_values"]["tag"],
        "inbox"
    );
    assert_eq!(
        post_reinstall_info["data"]["options_view"]["configured_secrets"],
        serde_json::json!([])
    );

    // 4. Daemon `DELETE /v1/local/plugins/:id?purge_config=true` (including broken-manifest cleanup)
    let broken_dir = plugins_dir.join("broken-plug");
    fs::create_dir_all(&broken_dir).unwrap();
    fs::write(broken_dir.join("plugin.toml"), "not valid toml = [[[").unwrap();

    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir.clone(),
    )
    .await
    .unwrap();
    let (client, base, host_hdr, origin_hdr, cookie) = authenticate_daemon_http(&daemon).await;

    let del_resp = client
        .delete(format!("{base}/v1/local/plugins/life-probe?purge_config=true"))
        .header(HOST, HeaderValue::from_str(&host_hdr).unwrap())
        .header(ORIGIN, HeaderValue::from_str(&origin_hdr).unwrap())
        .header(COOKIE, HeaderValue::from_str(&cookie).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status().as_u16(), 200);
    let del_j: Value = del_resp.json().await.unwrap();
    assert_eq!(del_j["data"]["plugin_id"], "life-probe");
    assert_eq!(del_j["data"]["purged_config"], true);
    assert!(!plugins_dir.join("life-probe").exists());

    let del_broken_resp = client
        .delete(format!("{base}/v1/local/plugins/broken-plug"))
        .header(HOST, HeaderValue::from_str(&host_hdr).unwrap())
        .header(ORIGIN, HeaderValue::from_str(&origin_hdr).unwrap())
        .header(COOKIE, HeaderValue::from_str(&cookie).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(del_broken_resp.status().as_u16(), 200);
    assert!(!broken_dir.exists());

    let del_missing_resp = client
        .delete(format!("{base}/v1/local/plugins/life-probe"))
        .header(HOST, HeaderValue::from_str(&host_hdr).unwrap())
        .header(ORIGIN, HeaderValue::from_str(&origin_hdr).unwrap())
        .header(COOKIE, HeaderValue::from_str(&cookie).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(del_missing_resp.status().as_u16(), 404);

    daemon.shutdown();
    let _ = fs::remove_dir_all(&root);
}
