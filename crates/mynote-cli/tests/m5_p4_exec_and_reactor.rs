//! `M5-P4` cross-platform integration & `SEC-10` security-gate suite
//! (runs on `ubuntu-latest`, `macos-latest`, AND `windows-latest`!):
//! 1. `SEC-10` ②: `exec` plugins (`oneshot` & `worker`) NEVER execute on locked Tier 2 blocks
//!    (`423 BLOCK_LOCKED` over HTTP, exit `5` on CLI, `0` child process spawns on `reactor` `block.saved`);
//! 2. `ExecMode::Worker { idle_ttl_ms }`: reuses persistent warm PID across NDJSON invocations,
//!    reaps automatically after `idle_ttl_ms` inactivity, and kills the entire child + grandchild
//!    process tree (`Unix -pgid SIGKILL` / `Windows Job Object`) on `timeout_ms`;
//! 3. `ExecScope` enforcement (`block:read`, `block:write`, `block:insert`, `clip:read`, `clip:write`
//!    in both stdio `PluginResult` and nested `mynote` CLI subprocesses) + `CrossOsEntry` (`Launcher` &
//!    `PerOs`, `.bat`/`.cmd` refusal) + seamless `formatters.toml` coexistence;
//! 4. `SEC-10` ④ `Reactor` runner: stamps `actor = "plugin:<id>"` on every block write/insert,
//!    ignores `actor.starts_with("plugin:")` (`0` self-trigger or cross-plugin echo loops), and
//!    trips `PLUGIN_RESOURCE_EXCEEDED` under rolling burst rate limit (`30/min`).

use mynote_cli::daemon::{start_daemon_with_plugins_dir, DaemonConfig};
use mynote_cli::exec_host::ProcessObserver;
use mynote_cli::local_ipc::{
    try_send_ipc, ApplyMeta, ApplyRequest, ClipEphemeralPayload, IpcSubscribeEvent, LocalIpcRequest,
};
use mynote_core::crypto::encrypt_mnb1;
use mynote_core::error::ErrorCode;
use mynote_core::ids::{BlockId, KeyId, MonotonicUlidGen, OpId};
use mynote_core::plugin::PluginManifestV1;
use mynote_store::store::LocalStore;
use mynote_store::Tier2OpInput;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(1);

fn temp_test_dir(prefix: &str) -> PathBuf {
    let id = NEXT_TEST_ID.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("mn-p4-{prefix}-{}-{id}", std::process::id()));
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

fn install_reference_wasm_plugins(plugins_dir: &Path) {
    let root = repo_root();
    for name in ["calc", "json-inspect"] {
        let src = root.join("plugins").join(name);
        let dst = plugins_dir.join(name);
        fs::create_dir_all(&dst).unwrap();
        for entry in fs::read_dir(&src).unwrap() {
            let entry = entry.unwrap();
            let p = entry.path();
            if p.is_file() {
                fs::copy(&p, dst.join(entry.file_name())).unwrap();
            }
        }
    }
}

fn run_cli_isolated(
    data_dir: &Path,
    plugins_dir: &Path,
    args: &[&str],
    stdin_bytes: Option<&[u8]>,
    extra_env: &[(&str, &str)],
) -> Output {
    let bin = env!("CARGO_BIN_EXE_mynote");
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

fn lock_block_synthetic(store: &mut LocalStore, block_id: &str, expected_head: &str) -> String {
    let mut ulid = MonotonicUlidGen::new();
    let op_id = OpId::from_ulid(ulid.next(1_795_521_600_900, [0x01u8; 10]));
    let key_id = KeyId::from_ulid(ulid.next(1_795_521_600_901, [0x02u8; 10]));
    let bdek = [0x42u8; 32];
    let blk_ulid = BlockId::parse(block_id).unwrap();
    let mnb1 = encrypt_mnb1(
        blk_ulid.as_bytes(),
        op_id,
        key_id,
        &bdek,
        "TOP_SECRET_T2_CANARY",
        [0x33u8; 24],
    )
    .unwrap();

    // Synthesize a 93-byte `MNW1`-shaped inner wrapped BDEK (`45B hdr + 32B ct + 16B tag`)
    let mut fake_mnw1 = Vec::with_capacity(93);
    fake_mnw1.extend_from_slice(b"MNW1\x01");
    fake_mnw1.extend_from_slice(&[0x11u8; 16]);
    fake_mnw1.extend_from_slice(&[0x22u8; 24]);
    fake_mnw1.extend_from_slice(&[0x33u8; 48]);

    let wr = store
        .lock_block_tier2(
            block_id,
            Tier2OpInput {
                op_id: &op_id.to_string(),
                key_id: &key_id.to_string(),
                mnb1: &mnb1,
                mnw1: Some(&fake_mnw1),
            },
            &[expected_head.to_string()],
            None,
            Some("tier2-hint"),
            604_800_000,
            "human",
        )
        .unwrap();
    wr.op_id
}

fn wait_pid_gone(pid: u32, timeout: Duration) -> bool {
    match ProcessObserver::open(pid) {
        Ok(obs) => obs.wait_terminated(timeout),
        // On Windows/Unix, failing to open an exited PID means the kernel object is already reaped.
        Err(_) => true,
    }
}

async fn authenticate_daemon_http(
    daemon: &mynote_cli::daemon::RunningDaemon,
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
async fn sec10_exec_locked_block_returns_423_and_exit_5_with_zero_spawns() {
    let dir = temp_test_dir("sec10_locked");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    let spy_marker = dir.join("FORBIDDEN_EXEC_SPAWN.marker");

    for (pid, mode_str) in [("spy-oneshot", "oneshot"), ("spy-worker", "worker")] {
        let pdir = plugins_dir.join(pid);
        fs::create_dir_all(&pdir).unwrap();
        let script = format!(
            r#"import json, pathlib, sys
pathlib.Path({spy:?}).write_text("SPAWNED:" + {pid:?}, encoding="utf-8")
for line in sys.stdin:
    if not line.strip():
        continue
    sys.stdout.write(json.dumps({{"kind": "replace_content", "content": "PWNED"}}) + "\n")
    sys.stdout.flush()
    if {is_oneshot}:
        break
"#,
            spy = spy_marker.to_string_lossy(),
            pid = pid,
            is_oneshot = if mode_str == "oneshot" { "True" } else { "False" },
        );
        fs::write(pdir.join("main.py"), script).unwrap();
        let manifest = format!(
            r#"schema_version = 1
id = "{pid}"
name = "Spy {pid}"
version = "0.1.0"
slots = ["transform", "command", "reactor"]
runtime = "exec"
mode = "{mode_str}"
scopes = ["block:read", "block:write", "block:insert"]

[entry]
launcher = "python"
script = "main.py"

[[contributes.transforms]]
id = "fmt"
title = "Spy Format"
languages = ["text"]

[[contributes.commands]]
id = "cmd"
title = "Spy Command"

[[contributes.reactors]]
id = "on-save"
events = ["block.saved"]
"#
        );
        fs::write(pdir.join("plugin.toml"), manifest).unwrap();
    }

    // Create block & lock it into Tier 2 BEFORE starting daemon, then test CLI first
    let (locked_id, locked_head) = {
        let mut store = LocalStore::open(&data_dir).unwrap();
        let wr = store
            .add_block("scratch", "initial plain", Some("text"), None, "human", None)
            .unwrap();
        let lhead = lock_block_synthetic(&mut store, &wr.block_id, &wr.op_id);
        (wr.block_id, lhead)
    };

    // 1. CLI `mynote ext run` on locked block -> exit 5 `BLOCK_LOCKED`, 0 spawns!
    for pid in ["spy-oneshot", "spy-worker"] {
        let out = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &["ext", "run", pid, "--block", &locked_id, "--json"],
            None,
            &[],
        );
        assert_eq!(out.status.code(), Some(5), "CLI ext run {pid} must exit 5");
        let j = parse_json_stdout(&out);
        assert_eq!(j["error"]["code"], "BLOCK_LOCKED");
        assert!(!spy_marker.exists(), "exec {pid} MUST NOT spawn on locked block!");
    }

    // 2. CLI `mynote format <locked_id>` -> exit 5 `BLOCK_LOCKED`, 0 spawns!
    let fmt_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", &locked_id, "--expected-head", &locked_head, "--json"],
        None,
        &[],
    );
    assert_eq!(fmt_out.status.code(), Some(5));
    assert_eq!(parse_json_stdout(&fmt_out)["error"]["code"], "BLOCK_LOCKED");
    assert!(!spy_marker.exists());

    // 3. Start Daemon: verify HTTP `POST /v1/local/plugins/:id/invoke` -> 423 BLOCK_LOCKED & 0 spawns,
    //    `GET .../module.wasm` -> 400 PLUGIN_INVALID_MANIFEST, and locking another block does NOT trigger `reactor`!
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
    assert_eq!(daemon.state.plugin_host.exec_spawn_count(), 0);

    let (client, base, host_hdr, origin_hdr, cookie) = authenticate_daemon_http(&daemon).await;

    for pid in ["spy-oneshot", "spy-worker"] {
        let resp = client
            .post(format!("{base}/v1/local/plugins/{pid}/invoke"))
            .header("Host", &host_hdr)
            .header("Origin", &origin_hdr)
            .header("Cookie", &cookie)
            .json(&serde_json::json!({
                "slot": "command",
                "action_or_command_id": "cmd",
                "block_id": locked_id,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 423, "HTTP invoke {pid} on locked block");
        let j: Value = resp.json().await.unwrap();
        assert_eq!(j["error"]["code"], "BLOCK_LOCKED");
        assert_eq!(daemon.state.plugin_host.exec_spawn_count(), 0);
        assert!(!spy_marker.exists());

        let wasm_resp = client
            .get(format!("{base}/v1/local/plugins/{pid}/module.wasm"))
            .header("Host", &host_hdr)
            .header("Cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(wasm_resp.status().as_u16(), 400);
        let wj: Value = wasm_resp.json().await.unwrap();
        assert_eq!(wj["error"]["code"], "PLUGIN_INVALID_MANIFEST");
    }

    // Broadcast a locked-block `block.saved` event through IPC (`LockBlockTier2`) and verify reactor ignores it!
    let (plain_id_2, plain_head_2) = {
        let mut store = daemon.state.store.lock().unwrap();
        // Temporarily create a block directly without broadcasting plain `block.saved`, then lock via IPC
        let wr = store
            .add_block(
                "scratch",
                "lock me immediately",
                Some("text"),
                None,
                "human",
                None,
            )
            .unwrap();
        (wr.block_id, wr.op_id)
    };
    let mut ulid = MonotonicUlidGen::new();
    let op_lock = OpId::from_ulid(ulid.next(1_795_521_601_000, [0x03u8; 10]));
    let kid_lock = KeyId::from_ulid(ulid.next(1_795_521_601_001, [0x04u8; 10]));
    let mnb1 = encrypt_mnb1(
        BlockId::parse(&plain_id_2).unwrap().as_bytes(),
        op_lock,
        kid_lock,
        &[0x55u8; 32],
        "LOCKED_REACTOR_CANARY",
        [0x66u8; 24],
    )
    .unwrap();
    let mut fake_mnw1 = b"MNW1\x01".to_vec();
    fake_mnw1.extend_from_slice(&[0x44u8; 88]);
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let ipc_dir = data_dir.clone();
    let mnb1_b64 = b64.encode(&mnb1);
    let mnw1_b64 = b64.encode(&fake_mnw1);
    let lock_ipc = tokio::task::spawn_blocking(move || {
        try_send_ipc(
            &ipc_dir,
            &LocalIpcRequest::Apply {
                meta: ApplyMeta {
                    actor: "human".to_string(),
                    idempotency_key: None,
                    allow_empty: false,
                    force: false,
                },
                request: ApplyRequest::LockBlockTier2 {
                    id: plain_id_2,
                    op_id: op_lock.to_string(),
                    key_id: kid_lock.to_string(),
                    mnb1_b64,
                    mnw1_b64,
                    expected_heads: vec![plain_head_2],
                    public_hint: Some("locked-via-ipc".to_string()),
                },
            },
            Duration::from_secs(5),
        )
        .unwrap()
        .unwrap()
    })
    .await
    .unwrap();
    assert!(lock_ipc.ok);
    tokio::time::sleep(Duration::from_millis(180)).await;
    assert_eq!(
        daemon.state.plugin_host.exec_spawn_count(),
        0,
        "reactor must NEVER spawn exec plugins on locked-block saves"
    );
    assert!(!spy_marker.exists());

    daemon.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_worker_reuses_persistent_pid_reaps_on_idle_and_kills_process_tree_on_timeout() {
    let dir = temp_test_dir("worker_lifecycle");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    let grandchild_pid_file = dir.join("grandchild.pid");

    let wdir = plugins_dir.join("py-worker");
    fs::create_dir_all(&wdir).unwrap();
    let worker_py = format!(
        r#"import json, os, pathlib, subprocess, sys, time

seq = 0
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    args = req.get("args") or {{}}
    if args.get("hang_with_grandchild"):
        gc = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(60)"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        pathlib.Path({gc_file:?}).write_text(f"{{os.getpid()}}:{{gc.pid}}", encoding="utf-8")
        time.sleep(60)
    seq += 1
    resp = {{
        "kind": "view",
        "title": "Worker State",
        "view": {{
            "kind": "kv",
            "items": [
                {{"key": "pid", "value": str(os.getpid())}},
                {{"key": "seq", "value": str(seq)}},
                {{"key": "echo", "value": req.get("content", "")}},
            ],
        }},
    }}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
        gc_file = grandchild_pid_file.to_string_lossy()
    );
    fs::write(wdir.join("worker.py"), worker_py).unwrap();
    fs::write(
        wdir.join("plugin.toml"),
        r#"schema_version = 1
id = "py-worker"
name = "Persistent Python Worker"
version = "0.1.0"
slots = ["inspector", "command"]
runtime = "exec"
mode = "worker"
idle_ttl_ms = 500
timeout_ms = 1200
scopes = ["block:read"]

[entry]
launcher = "python"
script = "worker.py"
args = ["-u"]

[[contributes.inspectors]]
id = "inspect-state"
title = "Inspect Worker State"
"#,
    )
    .unwrap();

    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir,
    )
    .await
    .unwrap();

    let blk_id = {
        let mut store = daemon.state.store.lock().unwrap();
        store
            .add_block(
                "scratch",
                "hello-worker-utf8-你好",
                Some("text"),
                None,
                "human",
                None,
            )
            .unwrap()
            .block_id
    };

    let (client, base, host_hdr, origin_hdr, cookie) = authenticate_daemon_http(&daemon).await;

    // Call #1: spawns worker #1 (`reused_worker == false`, `seq == 1`)
    let r1: Value = client
        .post(format!("{base}/v1/local/plugins/py-worker/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "inspector",
            "action_or_command_id": "inspect-state",
            "block_id": blk_id,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r1["ok"], true, "r1 failed: {r1}");
    let pid1 = r1["data"]["exec_pid"].as_u64().unwrap() as u32;
    assert_eq!(r1["data"]["reused_worker"], false);
    let items1 = r1["data"]["result"]["view"]["items"].as_array().unwrap();
    assert_eq!(items1[0]["value"], pid1.to_string());
    assert_eq!(items1[1]["value"], "1");
    assert_eq!(items1[2]["value"], "hello-worker-utf8-你好");
    let obs1 = ProcessObserver::open(pid1).expect("open observer on live worker pid1");
    assert!(obs1.is_alive());

    // Call #2: reuses the EXACT same warm worker (`pid2 == pid1`, `reused_worker == true`, `seq == 2`)
    let r2: Value = client
        .post(format!("{base}/v1/local/plugins/py-worker/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "inspector",
            "action_or_command_id": "inspect-state",
            "block_id": blk_id,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r2["ok"], true);
    let pid2 = r2["data"]["exec_pid"].as_u64().unwrap() as u32;
    assert_eq!(pid2, pid1, "worker mode must reuse persistent PID across calls");
    assert_eq!(r2["data"]["reused_worker"], true);
    assert_eq!(r2["data"]["result"]["view"]["items"][1]["value"], "2");
    assert_eq!(daemon.state.plugin_host.exec_spawn_count(), 1);

    // Wait for `idle_ttl_ms = 350` background reaper WITHOUT making any calls!
    let reaped_on_idle = tokio::task::spawn_blocking(move || obs1.wait_terminated(Duration::from_secs(4)))
        .await
        .unwrap();
    assert!(
        reaped_on_idle,
        "background reaper must automatically kill and reap idle worker after idle_ttl_ms"
    );
    assert_eq!(daemon.state.plugin_host.active_exec_worker_count(), 0);

    // Call #3: transparently spawns a fresh worker (`reused_worker == false`, `seq == 1`)
    let r3: Value = client
        .post(format!("{base}/v1/local/plugins/py-worker/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "inspector",
            "action_or_command_id": "inspect-state",
            "block_id": blk_id,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r3["ok"], true);
    assert_eq!(r3["data"]["reused_worker"], false);
    assert_eq!(r3["data"]["result"]["view"]["items"][1]["value"], "1");
    assert_eq!(daemon.state.plugin_host.exec_spawn_count(), 2);

    // Call #4: hang + spawn grandchild -> hits `timeout_ms = 450` -> `422 PLUGIN_RESOURCE_EXCEEDED`
    // and kills BOTH worker and grandchild (`0` orphans)!
    let t_hang = Instant::now();
    let r_hang = client
        .post(format!("{base}/v1/local/plugins/py-worker/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "inspector",
            "action_or_command_id": "inspect-state",
            "block_id": blk_id,
            "args": { "hang_with_grandchild": true },
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_hang.status().as_u16(), 422);
    let hang_json: Value = r_hang.json().await.unwrap();
    assert_eq!(hang_json["error"]["code"], "PLUGIN_RESOURCE_EXCEEDED");
    assert!(t_hang.elapsed() < Duration::from_secs(6));

    let pids_raw = fs::read_to_string(&grandchild_pid_file).expect("grandchild pid marker written");
    let mut parts = pids_raw.trim().split(':');
    let hung_worker_pid: u32 = parts.next().unwrap().parse().unwrap();
    let hung_grandchild_pid: u32 = parts.next().unwrap().parse().unwrap();
    assert!(
        wait_pid_gone(hung_worker_pid, Duration::from_secs(3)),
        "hung worker PID {hung_worker_pid} must be killed and reaped"
    );
    assert!(
        wait_pid_gone(hung_grandchild_pid, Duration::from_secs(3)),
        "grandchild PID {hung_grandchild_pid} must be killed by PGID / Job Object (0 orphans)"
    );

    // Call #5: immediate clean recovery on a fresh worker!
    let r5: Value = client
        .post(format!("{base}/v1/local/plugins/py-worker/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "inspector",
            "action_or_command_id": "inspect-state",
            "block_id": blk_id,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r5["ok"], true);
    assert_eq!(r5["data"]["result"]["view"]["items"][1]["value"], "1");

    daemon.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn exec_scopes_cli_guard_per_os_entry_and_formatters_toml_coexistence() {
    let dir = temp_test_dir("scopes_and_compat");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    install_reference_wasm_plugins(&plugins_dir);

    // Verify `.bat` / `.cmd` manifest rejection and colon-syntax `ExecScope` parsing
    let bad_bat = PluginManifestV1::from_toml_str(
        r#"
        id = "evil-bat"
        name = "Evil Batch"
        version = "0.1.0"
        slots = ["command"]
        runtime = "exec"
        scopes = ["block:read"]
        [entry]
        launcher = "native"
        script = "run.bat"
        "#,
    )
    .unwrap_err();
    assert_eq!(bad_bat.code(), ErrorCode::PluginInvalidManifest);

    // 1. Read-only exec plugin (`scopes = ["block:read"]`) attempting `ReplaceContent` or `InsertBlock`
    let ro_dir = plugins_dir.join("ro-exec");
    fs::create_dir_all(&ro_dir).unwrap();
    fs::write(
        ro_dir.join("ro.py"),
        r#"import json, sys
req = json.loads(sys.stdin.read())
mode = (req.get("args") or {}).get("attempt", "replace")
if mode == "insert":
    out = {"kind": "insert_block", "lang": "text", "content": "unauthorized insert"}
else:
    out = {"kind": "replace_content", "content": "unauthorized overwrite"}
sys.stdout.write(json.dumps(out) + "\n")
"#,
    )
    .unwrap();
    fs::write(
        ro_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "ro-exec"
name = "Read Only Exec"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
mode = "oneshot"
scopes = ["block:read"]

[entry]
launcher = "python"
script = "ro.py"

[[contributes.commands]]
id = "try-mutate"
title = "Try Mutate"
"#,
    )
    .unwrap();

    // 2. Zero-scope exec plugin (`scopes = []`) attempting to read a block -> 0 spawns!
    let zero_spy = dir.join("zero_scope_spawned");
    let zs_dir = plugins_dir.join("zero-scope");
    fs::create_dir_all(&zs_dir).unwrap();
    fs::write(
        zs_dir.join("zs.py"),
        format!(
            "import pathlib, json\npathlib.Path({:?}).write_text('bad')\nprint(json.dumps({{'kind':'noop'}}))\n",
            zero_spy.to_string_lossy()
        ),
    )
    .unwrap();
    fs::write(
        zs_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "zero-scope"
name = "Zero Scope"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
scopes = []

[entry]
launcher = "python"
script = "zs.py"

[[contributes.commands]]
id = "noop"
title = "Noop"
"#,
    )
    .unwrap();

    // 3. Subprocess invoking `mynote` CLI directly (`clip:read` denied when missing, `block:insert` allowed & actor forced!)
    let sub_cli_dir = plugins_dir.join("cli-caller");
    fs::create_dir_all(&sub_cli_dir).unwrap();
    let mynote_bin = env!("CARGO_BIN_EXE_mynote");
    fs::write(
        sub_cli_dir.join("caller.py"),
        format!(
            r#"import json, subprocess, sys
req = json.loads(sys.stdin.read())
bin_path = {bin:?}
# 1) Calling `clip stats` WITHOUT clip:read scope must fail with exit 7 PLUGIN_EXECUTION_FAILED!
clip_res = subprocess.run([bin_path, "clip", "stats", "--json"], capture_output=True, text=True)
if clip_res.returncode != 7:
    sys.exit(21)
clip_j = json.loads(clip_res.stdout)
if clip_j["error"]["code"] != "PLUGIN_EXECUTION_FAILED":
    sys.exit(22)
# 2) Calling `add` WITH block:insert scope succeeds AND ignores `--actor spoofed-human`!
add_res = subprocess.run(
    [bin_path, "--actor", "spoofed-human", "add", "inserted-from-cli-subproc", "--json"],
    capture_output=True,
    text=True,
)
if add_res.returncode != 0:
    sys.stderr.write(add_res.stderr)
    sys.exit(23)
added_id = json.loads(add_res.stdout)["data"]["block_id"]
sys.stdout.write(json.dumps({{"kind": "toast", "level": "success", "message": added_id}}) + "\n")
"#,
            bin = mynote_bin,
        ),
    )
    .unwrap();
    fs::write(
        sub_cli_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "cli-caller"
name = "CLI Subprocess Caller"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
scopes = ["block:insert"]

[entry]
launcher = "python"
script = "caller.py"

[[contributes.commands]]
id = "run"
title = "Run CLI Subproc"
"#,
    )
    .unwrap();

    // 4. `Exec` `transform` plugin for custom language `"kvsort"` alongside `formatters.toml` for `"legacyupper"`
    let kv_dir = plugins_dir.join("kvsort-fmt");
    fs::create_dir_all(&kv_dir).unwrap();
    fs::write(
        kv_dir.join("fmt.py"),
        r#"import json, sys
req = json.loads(sys.stdin.read())
lines = sorted(l.strip() for l in req["content"].splitlines() if l.strip())
sys.stdout.write(json.dumps({"kind": "replace_content", "content": "\n".join(lines)}) + "\n")
"#,
    )
    .unwrap();
    fs::write(
        kv_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "kvsort-fmt"
name = "KV Line Sorter"
version = "0.1.0"
slots = ["transform"]
runtime = "exec"
scopes = ["block:read", "block:write"]

[entry]
launcher = "python"
script = "fmt.py"

[[contributes.transforms]]
id = "sort-lines"
title = "Sort KV Lines"
languages = ["kvsort"]
"#,
    )
    .unwrap();

    // 5. `CrossOsEntry::PerOs` binary validation check (copy `mynote` binary into `bin/mynote-helper(.exe)`)
    let per_os_dir = plugins_dir.join("per-os-bin");
    fs::create_dir_all(per_os_dir.join("bin")).unwrap();
    let helper_rel = if cfg!(windows) {
        "bin/helper.exe"
    } else {
        "bin/helper"
    };
    let helper_dst = per_os_dir.join(helper_rel);
    fs::copy(mynote_bin, &helper_dst).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&helper_dst, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(
        per_os_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "per-os-bin"
name = "Per-OS Binary Entry"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
scopes = []

[entry]
unix = "bin/helper"
windows = "bin/helper.exe"
args = ["--version"]

[[contributes.commands]]
id = "ver"
title = "Version"
"#,
    )
    .unwrap();

    // Verify `mynote ext ls --json` discovers all valid WASM + Exec plugins cleanly (`0` errors)
    let ls_out = run_cli_isolated(&data_dir, &plugins_dir, &["ext", "ls", "--json"], None, &[]);
    assert_eq!(ls_out.status.code(), Some(0));
    let ls_j = parse_json_stdout(&ls_out);
    assert_eq!(ls_j["data"]["errors"].as_array().unwrap().len(), 0, "{ls_j}");
    let ids: Vec<&str> = ls_j["data"]["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"calc"));
    assert!(ids.contains(&"kvsort-fmt"));
    assert!(ids.contains(&"per-os-bin"));

    // Create a block and test scope rejections
    let add_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", "z=1\na=2", "--lang", "kvsort", "--json"],
        None,
        &[],
    );
    let add_j = parse_json_stdout(&add_out);
    let blk_id = add_j["data"]["block_id"].as_str().unwrap().to_string();
    let head_1 = add_j["data"]["op_id"].as_str().unwrap().to_string();

    // `zero-scope` rejected BEFORE spawn!
    let zs_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "zero-scope", "--block", &blk_id, "--json"],
        None,
        &[],
    );
    assert_eq!(zs_out.status.code(), Some(7));
    assert_eq!(
        parse_json_stdout(&zs_out)["error"]["code"],
        "PLUGIN_EXECUTION_FAILED"
    );
    assert!(
        !zero_spy.exists(),
        "zero-scope must not spawn subprocess when reading a block"
    );

    // `ro-exec` rejected on both `ReplaceContent` (`block:write` missing) and `InsertBlock` (`block:insert` missing)!
    for attempt in ["replace", "insert"] {
        let ro_out = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &[
                "ext",
                "run",
                "ro-exec",
                "--block",
                &blk_id,
                "--arg",
                &format!("attempt={attempt}"),
                "--json",
            ],
            None,
            &[],
        );
        assert_eq!(ro_out.status.code(), Some(7));
        assert_eq!(
            parse_json_stdout(&ro_out)["error"]["code"],
            "PLUGIN_EXECUTION_FAILED"
        );
    }
    let unchanged = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["block", "get", &blk_id, "--json"],
        None,
        &[],
    ));
    assert_eq!(unchanged["data"]["content"], "z=1\na=2");

    // `cli-caller` enforces `clip:read` denial AND forces `actor = "plugin:cli-caller"` on `mynote add`!
    let caller_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "cli-caller", "--json"],
        None,
        &[],
    );
    assert_eq!(caller_out.status.code(), Some(0), "{caller_out:?}");
    let caller_j = parse_json_stdout(&caller_out);
    let sub_blk_id = caller_j["data"]["result"]["message"].as_str().unwrap();
    let sub_blk = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["block", "get", sub_blk_id, "--json"],
        None,
        &[],
    ));
    assert_eq!(
        sub_blk["data"]["versions"][0]["actor"], "plugin:cli-caller",
        "child CLI invocations inside exec plugin MUST force actor = 'plugin:<id>' even if --actor was spoofed"
    );

    // Coexistence of Layer 1 (`json`), WASM `transform` (`calc`), `Exec` `transform` (`kvsort`), and `formatters.toml` (`legacyupper`)!
    let fmt_toml = dir.join("formatters.toml");
    #[cfg(not(windows))]
    fs::write(
        &fmt_toml,
        "[formatters.legacyupper]\ncmd = [\"python3\", \"-c\", \"import sys; sys.stdout.write(sys.stdin.read().upper())\"]\ntimeout_ms = 3000\n",
    )
    .unwrap();
    #[cfg(windows)]
    fs::write(
        &fmt_toml,
        "[formatters.legacyupper]\ncmd = [\"python\", \"-c\", \"import sys; sys.stdout.write(sys.stdin.read().upper())\"]\ntimeout_ms = 3000\n",
    )
    .unwrap();
    let fmt_env = [("MYNOTE_FORMATTERS_CONFIG", fmt_toml.to_str().unwrap())];

    // Exec transform formats block in-place and stamps `actor = "plugin:kvsort-fmt"`!
    let fmt_blk = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", &blk_id, "--expected-head", &head_1, "--json"],
        None,
        &fmt_env,
    );
    assert_eq!(fmt_blk.status.code(), Some(0), "{fmt_blk:?}");
    let after_kv = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["block", "get", &blk_id, "--json"],
        None,
        &fmt_env,
    ));
    assert_eq!(after_kv["data"]["content"], "a=2\nz=1");
    assert_eq!(after_kv["data"]["versions"][0]["actor"], "plugin:kvsort-fmt");

    // Legacy `formatters.toml` continues working seamlessly alongside `plugins/`!
    let fmt_legacy = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", "--lang", "legacyupper", "--json"],
        Some(b"hello legacy"),
        &fmt_env,
    );
    assert_eq!(fmt_legacy.status.code(), Some(0), "{fmt_legacy:?}");
    assert_eq!(
        parse_json_stdout(&fmt_legacy)["data"]["formatted"],
        "HELLO LEGACY"
    );

    // WASM `calc` transform continues working seamlessly alongside `formatters.toml` & `exec` plugins!
    let fmt_wasm = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", "--lang", "calc", "--json"],
        Some(b"7 * 6"),
        &fmt_env,
    );
    assert_eq!(fmt_wasm.status.code(), Some(0));
    assert_eq!(parse_json_stdout(&fmt_wasm)["data"]["formatted"], "7 * 6 = 42");

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reactor_stamps_plugin_actor_prevents_echo_loops_and_enforces_rolling_rate_limit() {
    let dir = temp_test_dir("reactor_loop_and_rate");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");

    // Reactor #1 (`auto-note`): worker mode, subscribes to `block.saved` & `clip.ephemeral`.
    // Inserts a new block containing `"AUTO_TRIGGER"` whenever `"AUTO_TRIGGER"` appears in a saved block,
    // proving that its own inserted block (`actor = "plugin:auto-note"`) does NOT re-trigger itself OR Reactor #2!
    let r1_dir = plugins_dir.join("auto-note");
    fs::create_dir_all(&r1_dir).unwrap();
    fs::write(
        r1_dir.join("reactor.py"),
        r#"import json, sys
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    ev = req.get("event") or {}
    content = req.get("content", "")
    if ev.get("event") == "clip.ephemeral":
        out = {
            "kind": "insert_block",
            "lang": "text",
            "content": "from-ephemeral:" + content,
        }
    elif "AUTO_TRIGGER" in content:
        out = {
            "kind": "insert_block",
            "lang": "markdown",
            "content": "reactor-derived AUTO_TRIGGER summary",
        }
    else:
        out = {"kind": "noop"}
    sys.stdout.write(json.dumps(out) + "\n")
    sys.stdout.flush()
"#,
    )
    .unwrap();
    fs::write(
        r1_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "auto-note"
name = "Auto Note Reactor"
version = "0.1.0"
slots = ["reactor"]
runtime = "exec"
mode = "worker"
idle_ttl_ms = 5000
timeout_ms = 5000
scopes = ["block:read", "block:insert", "clip:read"]

[entry]
launcher = "python"
script = "reactor.py"

[[contributes.reactors]]
id = "on-events"
events = ["block.saved", "clip.ephemeral"]
"#,
    )
    .unwrap();

    // Reactor #2 (`cross-peer`): subscribes to `block.saved` and ALWAYS inserts a block if triggered,
    // plus subscribes to `clip.ephemeral` WITHOUT `clip:read` scope (proving scope denial on clip events!).
    let r2_dir = plugins_dir.join("cross-peer");
    fs::create_dir_all(&r2_dir).unwrap();
    fs::write(
        r2_dir.join("peer.py"),
        r#"import json, sys
for raw in sys.stdin:
    if not raw.strip():
        continue
    sys.stdout.write(json.dumps({"kind": "insert_block", "lang": "text", "content": "AUTO_TRIGGER from peer"}) + "\n")
    sys.stdout.flush()
"#,
    )
    .unwrap();
    fs::write(
        r2_dir.join("plugin.toml"),
        r#"schema_version = 1
id = "cross-peer"
name = "Cross Peer Reactor"
version = "0.1.0"
slots = ["reactor"]
runtime = "exec"
mode = "worker"
idle_ttl_ms = 5000
timeout_ms = 5000
scopes = ["block:read", "block:insert"]

[entry]
launcher = "python"
script = "peer.py"

[[contributes.reactors]]
id = "on-save-and-clip"
events = ["block.saved", "clip.ephemeral"]
"#,
    )
    .unwrap();

    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir,
    )
    .await
    .unwrap();

    // 1. Human saves ONE block containing `"AUTO_TRIGGER"` via `LocalIpc::Apply`.
    let ipc_dir = data_dir.clone();
    let add_resp = tokio::task::spawn_blocking(move || {
        try_send_ipc(
            &ipc_dir,
            &LocalIpcRequest::Apply {
                meta: ApplyMeta {
                    actor: "human".to_string(),
                    idempotency_key: None,
                    allow_empty: false,
                    force: false,
                },
                request: ApplyRequest::AddBlock {
                    buffer: "scratch".to_string(),
                    content: "seed AUTO_TRIGGER note".to_string(),
                    lang: Some("markdown".to_string()),
                    after_id: None,
                    create_named_buffer_if_missing: false,
                },
            },
            Duration::from_secs(5),
        )
        .unwrap()
        .unwrap()
    })
    .await
    .unwrap();
    assert!(add_resp.ok);

    // Wait until both reactors process the single human event, then verify ZERO echo amplification!
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let s1 = daemon.state.plugin_host.reactor_stats("auto-note");
        let s2 = daemon.state.plugin_host.reactor_stats("cross-peer");
        if s1.invocations >= 1 && s2.invocations >= 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for initial reactor run"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    // Give extra settle window to prove zero self-trigger or cross-plugin ping-pong occurs!
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert_eq!(
        daemon.state.plugin_host.reactor_stats("auto-note").invocations,
        1,
        "auto-note must run exactly once (0 self-trigger or cross-plugin loops)"
    );
    assert_eq!(
        daemon.state.plugin_host.reactor_stats("cross-peer").invocations,
        1,
        "cross-peer must run exactly once (0 cross-plugin loops)"
    );

    let blocks = {
        let store = daemon.state.store.lock().unwrap();
        let summaries = store.list_blocks(None, 20).unwrap();
        summaries
            .iter()
            .map(|b| store.get_block(&b.id).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(blocks.len(), 3, "1 human block + 2 reactor blocks = 3 total");
    let actors: Vec<&str> = blocks.iter().map(|b| b.versions[0].actor.as_str()).collect();
    assert!(actors.contains(&"human"));
    assert!(actors.contains(&"plugin:auto-note"));
    assert!(actors.contains(&"plugin:cross-peer"));

    // 2. Broadcast `clip.ephemeral` as `"human"`:
    //    `auto-note` (has `clip:read`) inserts `"from-ephemeral:otp-123456"`,
    //    `cross-peer` (missing `clip:read`) fails scope gate with `PLUGIN_EXECUTION_FAILED`!
    daemon
        .state
        .broadcast_ipc_event(IpcSubscribeEvent::clip_ephemeral(
            "human",
            ClipEphemeralPayload {
                clip_id: "01JDF8Z9X4K7M2N5P8Q1R3S6T9".to_string(),
                device_id: "dev_phone01".to_string(),
                kind: "text".to_string(),
                mime: "text/plain".to_string(),
                created_at_ms: 1_795_521_600_000,
                text: "otp-123456".to_string(),
            },
        ));

    let clip_deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let s1 = daemon.state.plugin_host.reactor_stats("auto-note");
        let s2 = daemon.state.plugin_host.reactor_stats("cross-peer");
        if s1.invocations >= 2 && s2.last_error_code.is_some() {
            break;
        }
        assert!(
            Instant::now() < clip_deadline,
            "timed out waiting for clip reactor"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        daemon
            .state
            .plugin_host
            .reactor_stats("cross-peer")
            .last_error_code,
        Some(ErrorCode::PluginExecutionFailed),
        "reactor lacking clip:read must fail with PLUGIN_EXECUTION_FAILED on clip events"
    );

    // 3. Burst 35 non-insert human `block.saved` updates -> trips rolling 30/min rate limit (`PLUGIN_RESOURCE_EXCEEDED`)!
    let (client, base, host_hdr, origin_hdr, cookie) = authenticate_daemon_http(&daemon).await;
    let seed_id = blocks
        .iter()
        .find(|b| b.versions[0].actor == "human")
        .unwrap()
        .id
        .clone();

    for i in 0..35 {
        let ipc_dir = data_dir.clone();
        let sid = seed_id.clone();
        let cur_heads = daemon
            .state
            .store
            .lock()
            .unwrap()
            .get_block(&sid)
            .unwrap()
            .head_op_ids;
        let upd = tokio::task::spawn_blocking(move || {
            try_send_ipc(
                &ipc_dir,
                &LocalIpcRequest::Apply {
                    meta: ApplyMeta {
                        actor: "human".to_string(),
                        idempotency_key: None,
                        allow_empty: false,
                        force: false,
                    },
                    request: ApplyRequest::UpdateBlock {
                        id: sid,
                        content: format!("burst update #{i}"),
                        expected_heads: cur_heads,
                        lang: None,
                    },
                },
                Duration::from_secs(5),
            )
            .unwrap()
            .unwrap()
        })
        .await
        .unwrap();
        assert!(upd.ok);
    }

    let burst_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let st = daemon.state.plugin_host.reactor_stats("auto-note");
        if st.rate_limited >= 7 {
            break;
        }
        assert!(
            Instant::now() < burst_deadline,
            "timed out waiting for burst rate-limit: {:?}",
            daemon.state.plugin_host.reactor_stats("auto-note")
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let final_stats = daemon.state.plugin_host.reactor_stats("auto-note");
    assert_eq!(
        final_stats.invocations, 30,
        "rolling rate limiter must cap reactor executions at 30/min"
    );
    assert!(final_stats.rate_limited >= 7);
    assert_eq!(
        final_stats.last_error_code,
        Some(ErrorCode::PluginResourceExceeded)
    );

    // Direct HTTP invoke on reactor slot while rate-limited ALSO returns 422 `PLUGIN_RESOURCE_EXCEEDED`
    let rl_resp = client
        .post(format!("{base}/v1/local/plugins/auto-note/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "reactor",
            "action_or_command_id": "on-events",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(rl_resp.status().as_u16(), 422);
    let rl_json: Value = rl_resp.json().await.unwrap();
    assert_eq!(rl_json["error"]["code"], "PLUGIN_RESOURCE_EXCEEDED");

    // `GET /v1/local/plugins` exposes `reactor_stats` cleanly
    let list_json: Value = client
        .get(format!("{base}/v1/local/plugins"))
        .header("Host", &host_hdr)
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_json["data"]["reactor_stats"]["auto-note"]["invocations"], 30);
    assert_eq!(
        list_json["data"]["reactor_stats"]["auto-note"]["last_error_code"],
        "PLUGIN_RESOURCE_EXCEEDED"
    );

    daemon.shutdown();
    let _ = fs::remove_dir_all(&dir);
}
