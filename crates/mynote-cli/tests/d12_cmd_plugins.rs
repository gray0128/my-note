//! D12 Slice 3 integration suite for `oplog-timeline`, `html-capsule`, and `query-runner`
//! (`docs/official-plugins-spec.md` §3.4, §3.7, §3.8 & §4.3, Issue #111).

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::Router;
use futures_util::StreamExt;
use mynote_cli::daemon::{start_daemon_with_plugins_dir, DaemonConfig, RunningDaemon};
use mynote_cli::exec_host::resolve_cross_os_entry;
use mynote_cli::wasm_host::WasmPluginHost;
use mynote_core::crypto::{encrypt_mnb1, encrypt_mnr1, encrypt_mns1, KeyRecordV1};
use mynote_core::hlc::Hlc;
use mynote_core::ids::{BlockId, BufferId, DeviceId, KeyId, MonotonicUlidGen, OpId, SmkKid};
use mynote_core::model::{EntityType, InnerOpV1, KeyRecordRow, OpBodyV1, OpType};
use mynote_core::plugin::{CrossOsEntry, ExecLauncher};
use mynote_core::sync::{LocalOpRecord, StoreMutation};
use mynote_store::{LocalStore, Tier2OpInput};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(1);

fn temp_test_dir(prefix: &str) -> PathBuf {
    let id = NEXT_TEST_ID.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("mn-d12s3-{prefix}-{}-{id}", std::process::id()));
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

fn install_slice3_plugins(plugins_dir: &Path) {
    let root = repo_root();
    for name in ["oplog-timeline", "html-capsule", "query-runner"] {
        let src = root.join("plugins").join(name);
        let dst = plugins_dir.join(name);
        fs::create_dir_all(&dst).unwrap();
        for file in ["plugin.toml", "main.py"] {
            fs::copy(src.join(file), dst.join(file)).unwrap();
        }
    }
}

fn python_command_for_plugin(plugin_dir: &Path) -> (PathBuf, Vec<String>) {
    let entry = CrossOsEntry::launcher(ExecLauncher::Python, "main.py", Vec::new()).unwrap();
    let resolved = resolve_cross_os_entry(plugin_dir, &entry).expect("resolve Python interpreter");
    (resolved.program, resolved.args)
}

fn run_cli_isolated(
    data_dir: &Path,
    plugins_dir: &Path,
    args: &[&str],
    stdin_bytes: Option<&[u8]>,
    extra_env: &[(&str, &str)],
) -> Output {
    let bin = Path::new(env!("CARGO_BIN_EXE_mynote"));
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

async fn authenticate_daemon_http(
    daemon: &RunningDaemon,
) -> (reqwest::Client, String, String, String, String) {
    let port = daemon.port;
    let base = format!("http://127.0.0.1:{port}");
    let host_hdr = format!("localhost:{port}");
    let origin_hdr = format!("http://localhost:{port}");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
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

fn lock_block_synthetic(
    store: &mut LocalStore,
    block_id: &str,
    expected_head: &str,
    secret_canary: &str,
    public_hint: Option<&str>,
    seed_byte: u8,
) -> String {
    let mut ulid = MonotonicUlidGen::new();
    let base_ts = 1_764_446_300_000 + u64::from(seed_byte) * 10;
    let op_id = OpId::from_ulid(ulid.next(base_ts, [seed_byte; 10]));
    let key_id = KeyId::from_ulid(ulid.next(base_ts + 1, [seed_byte.wrapping_add(1); 10]));
    let bdek = [seed_byte.wrapping_add(2); 32];
    let blk_ulid = BlockId::parse(block_id).unwrap();
    let mnb1 = encrypt_mnb1(
        blk_ulid.as_bytes(),
        op_id,
        key_id,
        &bdek,
        secret_canary,
        [seed_byte.wrapping_add(3); 24],
    )
    .unwrap();

    let mut fake_mnw1 = Vec::with_capacity(93);
    fake_mnw1.extend_from_slice(b"MNW1\x01");
    fake_mnw1.extend_from_slice(&[seed_byte.wrapping_add(4); 16]);
    fake_mnw1.extend_from_slice(&[seed_byte.wrapping_add(5); 24]);
    fake_mnw1.extend_from_slice(&[seed_byte.wrapping_add(6); 48]);

    store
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
            public_hint,
            604_800_000,
            "human",
        )
        .unwrap()
        .op_id
}

#[allow(clippy::too_many_arguments)]
fn append_peer_tier1_op(
    store: &mut LocalStore,
    ulid: &mut MonotonicUlidGen,
    smk_kid: SmkKid,
    smk: &[u8; 32],
    peer_device: &DeviceId,
    server_seq: i64,
    block_id: BlockId,
    buffer_id: Option<BufferId>,
    position: Option<&str>,
    lang: Option<&str>,
    op_type: OpType,
    parents: Vec<OpId>,
    ts_ms: u64,
    actor: &str,
    plaintext: &str,
    seed: u8,
) -> (OpId, KeyId) {
    let op_id = OpId::from_ulid(ulid.next(ts_ms, [seed; 10]));
    let key_id = KeyId::from_ulid(ulid.next(ts_ms, [seed.wrapping_add(0x40); 10]));
    let bdek = [seed.wrapping_add(0x11); 32];
    let hlc = Hlc::new(ts_ms, 0, peer_device.clone());

    let mnb1 = encrypt_mnb1(
        block_id.as_bytes(),
        op_id,
        key_id,
        &bdek,
        plaintext,
        [seed.wrapping_add(0x21); 24],
    )
    .unwrap();
    let krec = KeyRecordV1 {
        v: 1,
        key_id,
        block_id: block_id.0,
        tier: 1,
        created_hlc: hlc.canonical_string(),
        created_by: peer_device.clone(),
        bdek: bdek.to_vec(),
    };
    let mnr1 = encrypt_mnr1(smk_kid, smk, 1, &krec, [seed.wrapping_add(0x31); 24]).unwrap();
    let inner = InnerOpV1 {
        v: 1,
        entity_type: EntityType::Block,
        entity_id: block_id.to_string(),
        op_type,
        parent_op_ids: parents.clone(),
        hlc: hlc.clone(),
        actor: actor.to_string(),
        body: OpBodyV1::BlockContent {
            buffer_id,
            position: position.map(ToString::to_string),
            lang: lang.map(ToString::to_string),
            public_hint: None,
            tier: 1,
            key_id,
            mnb1,
        },
    };
    let mns1 = encrypt_mns1(
        smk_kid,
        smk,
        op_id,
        peer_device,
        &inner,
        [seed.wrapping_add(0x51); 24],
    )
    .unwrap();

    store
        .apply_store_mutations(&[
            StoreMutation::UpsertBlockKey(KeyRecordRow {
                key_id,
                wrap_gen: 1,
                key_record: Some(mnr1),
                created_at_ms: ts_ms as i64,
            }),
            StoreMutation::AppendOp(LocalOpRecord {
                op_id,
                server_seq: Some(server_seq),
                sync_blocked_reason: None,
                device_id: peer_device.clone(),
                entity_type: EntityType::Block,
                entity_id: block_id.to_string(),
                parent_op_ids: parents,
                op_type,
                hlc,
                actor: actor.to_string(),
                key_id: Some(key_id),
                smk_kid,
                envelope: mns1,
                created_at_ms: ts_ms as i64,
            }),
        ])
        .unwrap();

    (op_id, key_id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d12_slice3_discovery_manifests_and_wasm_endpoint_guard() {
    let dir = temp_test_dir("discovery");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    install_slice3_plugins(&plugins_dir);

    let host = WasmPluginHost::with_plugins_and_data_dir(Some(plugins_dir.clone()), data_dir.clone());
    let report = host.discovery_report();
    assert!(
        report.errors.is_empty(),
        "expected zero manifest diagnostics, got: {:?}",
        report.errors
    );
    let ids: Vec<&str> = report.plugins.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["html-capsule", "oplog-timeline", "query-runner"]);
    for summary in &report.plugins {
        assert_eq!(summary.runtime, "exec");
        assert!(!summary.tier2_capable);
        assert!(summary.configured_secrets.is_empty());
    }

    let ls_out = run_cli_isolated(&data_dir, &plugins_dir, &["ext", "ls", "--json"], None, &[]);
    assert_eq!(ls_out.status.code(), Some(0));
    let ls_json = parse_json_stdout(&ls_out);
    assert_eq!(ls_json["data"]["errors"].as_array().unwrap().len(), 0);
    assert_eq!(ls_json["data"]["plugins"].as_array().unwrap().len(), 3);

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
    let (client, base, host_hdr, _origin_hdr, cookie) = authenticate_daemon_http(&daemon).await;

    let http_ls: Value = client
        .get(format!("{base}/v1/local/plugins"))
        .header("Host", &host_hdr)
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(http_ls["ok"], true);
    assert_eq!(http_ls["data"]["plugins"].as_array().unwrap().len(), 3);

    for pid in ["oplog-timeline", "html-capsule", "query-runner"] {
        let wasm_resp = client
            .get(format!("{base}/v1/local/plugins/{pid}/module.wasm"))
            .header("Host", &host_hdr)
            .header("Cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(wasm_resp.status().as_u16(), 400);
        let err_json: Value = wasm_resp.json().await.unwrap();
        assert_eq!(err_json["error"]["code"], "PLUGIN_INVALID_MANIFEST");
    }
    assert_eq!(daemon.state.plugin_host.exec_spawn_count(), 0);

    daemon.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d12_oplog_timeline_handoff_session_folding_shred_tier2_redaction_and_postmortem() {
    let dir = temp_test_dir("oplog_timeline");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    install_slice3_plugins(&plugins_dir);

    let now_ms: u64 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 5_000;
    let peer_device = DeviceId::from_random_bytes([0x77; 10]);

    let (local_device_id, peer_block_id, locked_hint_id, locked_nohint_id) = {
        let mut store = LocalStore::open(&data_dir).unwrap();
        let local_dev = store.device_id().to_string();
        let scratch_buf_id = store.resolve_buffer_id("scratch").unwrap();
        let smk_gen = store
            .current_smks_for_pairing()
            .into_iter()
            .last()
            .expect("active SMK");

        let mut ulid = MonotonicUlidGen::new();
        let peer_blk = BlockId::from_ulid(ulid.next(now_ms - 2_000_000, [0x10; 10]));

        let (op0_shred, key0_shred) = append_peer_tier1_op(
            &mut store,
            &mut ulid,
            smk_gen.smk_kid,
            &smk_gen.key,
            &peer_device,
            1,
            peer_blk,
            Some(scratch_buf_id),
            Some("a5"),
            Some("markdown"),
            OpType::Create,
            Vec::new(),
            now_ms - 1_800_000,
            "human",
            "OLD_SHREDDED_SECRET_V1_MUST_NEVER_LEAK",
            1,
        );
        let (op1_early, _key1) = append_peer_tier1_op(
            &mut store,
            &mut ulid,
            smk_gen.smk_kid,
            &smk_gen.key,
            &peer_device,
            2,
            peer_blk,
            None,
            None,
            None,
            OpType::Update,
            vec![op0_shred],
            now_ms - 1_200_000,
            "human",
            "early peer checkpoint before gap",
            2,
        );
        let (op2_rapid1, _key2) = append_peer_tier1_op(
            &mut store,
            &mut ulid,
            smk_gen.smk_kid,
            &smk_gen.key,
            &peer_device,
            3,
            peer_blk,
            None,
            None,
            None,
            OpType::Update,
            vec![op1_early],
            now_ms - 600_000,
            "human",
            "rapid typing draft 1",
            3,
        );
        let (op3_rapid2, _key3) = append_peer_tier1_op(
            &mut store,
            &mut ulid,
            smk_gen.smk_kid,
            &smk_gen.key,
            &peer_device,
            4,
            peer_blk,
            None,
            None,
            None,
            OpType::Update,
            vec![op2_rapid1],
            now_ms - 420_000,
            "human",
            "rapid typing draft 2",
            4,
        );
        let (_op4_rapid3, _key4) = append_peer_tier1_op(
            &mut store,
            &mut ulid,
            smk_gen.smk_kid,
            &smk_gen.key,
            &peer_device,
            5,
            peer_blk,
            None,
            None,
            None,
            OpType::Update,
            vec![op3_rapid2],
            now_ms - 180_000,
            "human",
            "deployed v2 router\nsecond line ignored in summary",
            5,
        );

        store
            .apply_store_mutations(&[StoreMutation::ExecuteShred { key_id: key0_shred }])
            .unwrap();
        let hist = store.block_history(&peer_blk.to_string(), 50).unwrap();
        let shredded_entry = hist
            .iter()
            .find(|e| e.op_id == op0_shred.to_string())
            .expect("shredded op in history");
        assert!(shredded_entry.shredded);
        assert!(!shredded_entry.content_available);

        store
            .add_block(
                "scratch",
                "LOCAL_ONLY_SCRATCH_NOTE",
                Some("text"),
                None,
                "human",
                None,
            )
            .unwrap();

        let wr_l1 = store
            .add_block("scratch", "before lock 1", Some("text"), None, "human", None)
            .unwrap();
        lock_block_synthetic(
            &mut store,
            &wr_l1.block_id,
            &wr_l1.op_id,
            "TIER2_SECRET_CANARY_ALPHA",
            Some("prod-db-creds"),
            0x20,
        );

        let wr_l2 = store
            .add_block("scratch", "before lock 2", Some("text"), None, "human", None)
            .unwrap();
        lock_block_synthetic(
            &mut store,
            &wr_l2.block_id,
            &wr_l2.op_id,
            "TIER2_SECRET_CANARY_BETA",
            None,
            0x40,
        );

        (local_dev, peer_blk.to_string(), wr_l1.block_id, wr_l2.block_id)
    };

    let effective_now = now_ms + 5_000;
    let since_hours_arg = "since_hours=2".to_string();
    let now_arg = format!("now_ms={effective_now}");

    let all_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "oplog-timeline",
            "--command",
            "context-handoff",
            "--arg",
            &now_arg,
            "--arg",
            &since_hours_arg,
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(
        all_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&all_out.stderr)
    );
    let all_md = parse_json_stdout(&all_out)["data"]["result"]["view"]["markdown"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(all_md.contains("LOCAL_ONLY_SCRATCH_NOTE"));
    assert!(all_md.contains(&format!("`{local_device_id}` (local)")));
    assert!(all_md.contains(&format!("`{peer_device}` (peer)")));
    assert!(all_md.contains("[LOCKED BLOCK: prod-db-creds]"));
    assert!(all_md.contains("[LOCKED BLOCK: none]"));
    assert!(all_md.contains("[shredded version]"));
    assert!(all_md.contains("op_count=3"));
    assert!(all_md.contains("deployed v2 router"));
    assert!(!all_md.contains("OLD_SHREDDED_SECRET_V1_MUST_NEVER_LEAK"));
    assert!(!all_md.contains("TIER2_SECRET_CANARY_ALPHA"));
    assert!(!all_md.contains("TIER2_SECRET_CANARY_BETA"));
    assert!(!all_md.contains("before lock 1"));
    assert!(!all_md.contains("before lock 2"));

    let cfg_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "oplog-timeline",
            "--set",
            "other_device_only=true",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(cfg_out.status.code(), Some(0));

    let peer_only_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "oplog-timeline",
            "--command",
            "context-handoff",
            "--arg",
            &now_arg,
            "--arg",
            &since_hours_arg,
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(peer_only_out.status.code(), Some(0));
    let peer_md = parse_json_stdout(&peer_only_out)["data"]["result"]["view"]["markdown"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        !peer_md.contains("LOCAL_ONLY_SCRATCH_NOTE"),
        "other_device_only=true must filter local-device blocks via MYNOTE_DEVICE_ID: {peer_md}"
    );
    assert!(!peer_md.contains(&format!("`{local_device_id}` (local)")));
    assert!(peer_md.contains(&format!("`{peer_device}` (peer)")));
    assert!(peer_md.contains("op_count=3"));
    assert!(peer_md.contains("op_count=1"));
    assert!(peer_md.contains("[shredded version]"));

    let reset_cfg = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "oplog-timeline",
            "--unset",
            "other_device_only",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(reset_cfg.status.code(), Some(0));

    let insp_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "oplog-timeline",
            "--slot",
            "inspector",
            "--command",
            "preview-timeline",
            "--block",
            &peer_block_id,
            "--arg",
            &now_arg,
            "--arg",
            &since_hours_arg,
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(insp_out.status.code(), Some(0));
    let insp_json = parse_json_stdout(&insp_out);
    assert_eq!(insp_json["data"]["result"]["title"], "Block Session Timeline");
    let insp_md = insp_json["data"]["result"]["view"]["markdown"].as_str().unwrap();
    assert!(insp_md.contains("[shredded version]"));
    assert!(insp_md.contains("`UPDATE` (`3`)"));
    assert!(insp_md.contains("`UPDATE` (`1`)"));
    assert!(insp_md.contains("deployed v2 router"));

    let locked_cli = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "oplog-timeline",
            "--slot",
            "inspector",
            "--command",
            "preview-timeline",
            "--block",
            &locked_hint_id,
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(locked_cli.status.code(), Some(5));
    assert_eq!(parse_json_stdout(&locked_cli)["error"]["code"], "BLOCK_LOCKED");

    let bufs_before = run_cli_isolated(&data_dir, &plugins_dir, &["buf", "ls", "--json"], None, &[]);
    let buf_names_before: Vec<String> = parse_json_stdout(&bufs_before)["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["name"].as_str().unwrap().to_string())
        .collect();
    assert!(!buf_names_before.contains(&"postmortem".to_string()));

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

    let locked_http = client
        .post(format!("{base}/v1/local/plugins/oplog-timeline/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "inspector",
            "action_or_command_id": "preview-timeline",
            "block_id": locked_nohint_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(locked_http.status().as_u16(), 423);
    assert_eq!(daemon.state.plugin_host.exec_spawn_count(), 0);

    let ws_url = format!("ws://127.0.0.1:{}/v1/local/ws", daemon.port);
    let mut ws_req = ws_url.into_client_request().unwrap();
    ws_req.headers_mut().insert("Host", host_hdr.parse().unwrap());
    ws_req.headers_mut().insert("Origin", origin_hdr.parse().unwrap());
    ws_req.headers_mut().insert("Cookie", cookie.parse().unwrap());
    let (mut ws_stream, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();

    let pm_resp: Value = client
        .post(format!("{base}/v1/local/plugins/oplog-timeline/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "command",
            "action_or_command_id": "export-postmortem",
            "args": {
                "now_ms": effective_now,
                "since_hours": 2,
            },
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pm_resp["ok"], true, "export-postmortem failed: {pm_resp}");
    assert_eq!(pm_resp["data"]["actor"], "plugin:oplog-timeline");
    let inserted_id = pm_resp["data"]["receipt"]["block_id"]
        .as_str()
        .unwrap()
        .to_string();

    let mut saw_buffers_idx: Option<usize> = None;
    let mut saw_blocks_idx: Option<usize> = None;
    for step in 0..20 {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws_stream.next())
            .await
            .unwrap()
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
                .is_some_and(|arr| arr.iter().any(|b| b["name"] == "postmortem"))
        {
            saw_buffers_idx.get_or_insert(step);
        } else if frame_type == "blocks_changed"
            && frame["upserted"]
                .as_array()
                .is_some_and(|arr| arr.iter().any(|b| b["id"] == inserted_id))
        {
            saw_blocks_idx.get_or_insert(step);
            break;
        }
    }
    assert!(
        saw_buffers_idx.expect("buffers_changed for postmortem")
            < saw_blocks_idx.expect("blocks_changed for postmortem draft")
    );

    let pm_block = pm_resp["data"]["block"]["content"].as_str().unwrap();
    assert!(pm_block.contains("# Incident Postmortem Draft"));
    assert!(pm_block.contains("[shredded version]"));
    assert!(pm_block.contains("[LOCKED BLOCK: prod-db-creds]"));
    assert!(pm_block.contains("[LOCKED BLOCK: none]"));
    assert!(pm_block.contains("op_count=3"));
    assert!(!pm_block.contains("OLD_SHREDDED_SECRET_V1_MUST_NEVER_LEAK"));
    assert!(!pm_block.contains("TIER2_SECRET_CANARY_ALPHA"));
    assert!(!pm_block.contains("TIER2_SECRET_CANARY_BETA"));
    assert!(!inserted_id.is_empty());

    let bufs_after = run_cli_isolated(&data_dir, &plugins_dir, &["buf", "ls", "--json"], None, &[]);
    let postmortem_count = parse_json_stdout(&bufs_after)["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["name"].as_str() == Some("postmortem"))
        .count();
    assert_eq!(postmortem_count, 1);

    daemon.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn d12_html_capsule_offline_brief_escaping_path_guards_secrets_kat_and_roundtrip() {
    let dir = temp_test_dir("html_capsule");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    let export_dir = dir.join("exports");
    fs::create_dir_all(&export_dir).unwrap();
    install_slice3_plugins(&plugins_dir);

    let capsule_plugin_dir = plugins_dir.join("html-capsule");
    let (py_prog, _py_args) = python_command_for_plugin(&capsule_plugin_dir);

    let kat_out = Command::new(&py_prog)
        .arg("-c")
        .arg(
            r#"import runpy, sys
m = runpy.run_path(sys.argv[1])
assert m["run_nist_kat_selftest"]() is True
key = b"\x42" * 32
iv = b"\x24" * 12
aad = m["CAPSULE_AAD"]
pt = b"kat-roundtrip-verification"
ct = m["aes256_gcm_encrypt"](key, iv, pt, aad)
assert m["aes256_gcm_decrypt"](key, iv, ct, aad) == pt
for bad_key, bad_iv, bad_ct, bad_aad in [
    (b"\x43" + key[1:], iv, ct, aad),
    (key, b"\x25" + iv[1:], ct, aad),
    (key, iv, bytes([ct[0] ^ 1]) + ct[1:], aad),
    (key, iv, ct[:-1] + bytes([ct[-1] ^ 1]), aad),
    (key, iv, ct, aad + b"!"),
]:
    try:
        m["aes256_gcm_decrypt"](bad_key, bad_iv, bad_ct, bad_aad)
    except ValueError:
        pass
    else:
        raise AssertionError("tampered AES-256-GCM input unexpectedly decrypted")
print("KAT_ROUNDTRIP_OK")
"#,
        )
        .arg(capsule_plugin_dir.join("main.py"))
        .output()
        .unwrap();
    assert!(
        kat_out.status.success(),
        "KAT check failed: {}",
        String::from_utf8_lossy(&kat_out.stderr)
    );
    assert!(String::from_utf8_lossy(&kat_out.stdout).contains("KAT_ROUNDTRIP_OK"));

    let note_md = concat!(
        "# Security Incident Brief\n\n",
        "Sensitive marker: `CAPSULE_CONFIDENTIAL_PAYLOAD_8842`.\n\n",
        "- [x] Contained <script>window.__xss=1</script>\n",
        "- [ ] Escaped <img src=\"https://evil.example/x.png\" onerror=\"alert(1)\">\n",
        "- [ ] Neutralized <svg onload=\"alert(2)\"><circle r=\"4\"/></svg>\n\n",
        "![Diagram](https://cdn.evil.example/tracker.png)\n",
        "[Evil JS](javascript:alert(3)) and [Evil Data](data:text/html,<script>alert(4)</script>)\n",
        "[Safe Reference](https://example.org/runbook)\n\n",
        "| Key | Value |\n| --- | --- |\n| quote | `'single' & \"double\"` |\n"
    );

    let add_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", "--lang", "markdown", "--json"],
        Some(note_md.as_bytes()),
        &[],
    );
    assert_eq!(add_out.status.code(), Some(0));
    let block_id = parse_json_stdout(&add_out)["data"]["block_id"]
        .as_str()
        .unwrap()
        .to_string();

    let prev_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "html-capsule",
            "--slot",
            "inspector",
            "--command",
            "preview-html",
            "--block",
            &block_id,
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(prev_out.status.code(), Some(0));
    let prev_json = parse_json_stdout(&prev_out);
    assert_eq!(prev_json["data"]["result"]["view"]["kind"], "code");
    assert_eq!(prev_json["data"]["result"]["view"]["lang"], "html");
    let preview_html = prev_json["data"]["result"]["view"]["code"]
        .as_str()
        .unwrap()
        .to_string();

    assert!(preview_html.contains(
        "content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'\""
    ));
    assert!(preview_html.contains("37-day cloud and multi-device cryptographic shred boundary"));
    assert!(preview_html.contains("&lt;script&gt;window.__xss=1&lt;/script&gt;"));
    assert!(preview_html
        .contains("&lt;img src=&quot;https://evil.example/x.png&quot; onerror=&quot;alert(1)&quot;&gt;"));
    assert!(preview_html.contains("&lt;svg onload=&quot;alert(2)&quot;&gt;"));
    assert!(preview_html.contains("&#x27;single&#x27; &amp; &quot;double&quot;"));
    assert!(!preview_html.to_ascii_lowercase().contains("<script"));
    assert!(!preview_html.to_ascii_lowercase().contains("<img"));
    assert!(!preview_html.to_ascii_lowercase().contains("<svg"));
    assert!(!preview_html.to_ascii_lowercase().contains("onerror=\""));
    assert!(!preview_html.to_ascii_lowercase().contains("onerror='"));
    assert!(!preview_html.to_ascii_lowercase().contains("onload=\""));
    assert!(!preview_html.to_ascii_lowercase().contains("onload='"));
    assert!(!preview_html.to_ascii_lowercase().contains("href=\"javascript:"));
    assert!(!preview_html.to_ascii_lowercase().contains("href=\"data:"));
    assert!(!preview_html.to_ascii_lowercase().contains("src=\"http"));
    assert!(!preview_html.to_ascii_lowercase().contains("url(http"));
    assert!(preview_html.contains(
        "<a href=\"https://cdn.evil.example/tracker.png\" class=\"external-image-link\" rel=\"noopener noreferrer\">[Image: Diagram]</a>"
    ));
    assert!(preview_html
        .contains("<a href=\"https://example.org/runbook\" rel=\"noopener noreferrer\">Safe Reference</a>"));

    let brief_file = export_dir.join("brief.html");
    let exp_html_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "html-capsule",
            "--command",
            "export-html",
            "--block",
            &block_id,
            "--arg",
            &format!("out={}", brief_file.display()),
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(exp_html_out.status.code(), Some(0));
    let written_brief = fs::read_to_string(&brief_file).unwrap();
    assert!(written_brief.contains("CAPSULE_CONFIDENTIAL_PAYLOAD_8842"));
    assert!(!written_brief.to_ascii_lowercase().contains("<script"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&brief_file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let forbidden_in_data = data_dir.join("leak.html");
    let forbidden_traversal = format!("{}/../traversal.html", export_dir.display());
    let forbidden_db_name = export_dir.join("mynote.db");
    for bad_target in [
        forbidden_in_data.to_string_lossy().to_string(),
        forbidden_traversal,
        forbidden_db_name.to_string_lossy().to_string(),
    ] {
        let bad_out = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &[
                "ext",
                "run",
                "html-capsule",
                "--command",
                "export-html",
                "--block",
                &block_id,
                "--arg",
                &format!("out={bad_target}"),
                "--json",
            ],
            None,
            &[],
        );
        assert_eq!(
            bad_out.status.code(),
            Some(7),
            "expected exit 7 for forbidden export path {bad_target}"
        );
        assert_eq!(
            parse_json_stdout(&bad_out)["error"]["code"],
            "PLUGIN_EXECUTION_FAILED"
        );
    }
    assert!(!forbidden_in_data.exists());
    assert!(!forbidden_db_name.exists());

    let bad_outdir_cfg = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "html-capsule",
            "--command",
            "export-html",
            "--block",
            &block_id,
            "--arg",
            &format!("output_dir={}", data_dir.display()),
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(bad_outdir_cfg.status.code(), Some(7));

    let capsule_file = export_dir.join("capsule.html");
    for bad_pass_args in [
        vec![format!("out={}", capsule_file.display())],
        vec![
            format!("out={}", capsule_file.display()),
            "passphrase=".to_string(),
        ],
        vec![
            format!("out={}", capsule_file.display()),
            "passphrase=    ".to_string(),
        ],
        vec![
            format!("out={}", capsule_file.display()),
            "passphrase=valid-pass".to_string(),
            "pbkdf2_iterations=599999".to_string(),
        ],
    ] {
        let mut cli_args = vec![
            "ext",
            "run",
            "html-capsule",
            "--command",
            "export-capsule",
            "--block",
            &block_id,
        ];
        for a in &bad_pass_args {
            cli_args.push("--arg");
            cli_args.push(a.as_str());
        }
        cli_args.push("--json");
        let res = run_cli_isolated(&data_dir, &plugins_dir, &cli_args, None, &[]);
        assert_eq!(
            res.status.code(),
            Some(7),
            "expected exit 7 for args {bad_pass_args:?}"
        );
        assert_eq!(
            parse_json_stdout(&res)["error"]["code"],
            "PLUGIN_EXECUTION_FAILED"
        );
        assert!(!capsule_file.exists());
    }

    let secret_pass = "Sup3r-S3cr3t-Capsul3-Pass!2026";
    let set_sec_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "html-capsule",
            "--set-secret",
            "passphrase",
            "--json",
        ],
        Some(format!("{secret_pass}\n").as_bytes()),
        &[],
    );
    assert_eq!(set_sec_out.status.code(), Some(0));
    let sec_stdout = String::from_utf8_lossy(&set_sec_out.stdout);
    let sec_stderr = String::from_utf8_lossy(&set_sec_out.stderr);
    assert!(!sec_stdout.contains(secret_pass));
    assert!(!sec_stderr.contains(secret_pass));
    let sec_json = parse_json_stdout(&set_sec_out);
    assert_eq!(
        sec_json["data"]["configured_secrets"],
        serde_json::json!(["passphrase"])
    );

    let cap_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "html-capsule",
            "--command",
            "export-capsule",
            "--block",
            &block_id,
            "--arg",
            &format!("out={}", capsule_file.display()),
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(
        cap_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&cap_out.stderr)
    );
    let capsule_html = fs::read_to_string(&capsule_file).unwrap();
    assert!(!capsule_html.contains("CAPSULE_CONFIDENTIAL_PAYLOAD_8842"));
    assert!(!capsule_html.contains("Security Incident Brief"));
    assert!(!capsule_html.contains(secret_pass));
    assert!(capsule_html.contains("<iframe id=\"capsule-frame\" sandbox=\"\" referrerpolicy=\"no-referrer\""));
    assert!(capsule_html.contains("connect-src 'none'"));
    assert!(capsule_html.contains("script-src 'sha256-"));
    assert!(!capsule_html.contains("http://"));
    assert!(!capsule_html.contains("https://"));

    let roundtrip_out = Command::new(&py_prog)
        .arg("-c")
        .arg(
            r#"import base64, hashlib, json, re, runpy, sys
m = runpy.run_path(sys.argv[1])
html = open(sys.argv[2], "r", encoding="utf-8").read()
passphrase = sys.argv[3]
match = re.search(r'<script id="capsule-payload" type="application/json">([^<]+)</script>', html)
assert match is not None, "missing capsule-payload script"
env = json.loads(match.group(1))
assert env["v"] == 1
assert env["kdf"] == "PBKDF2-HMAC-SHA256"
assert env["cipher"] == "AES-256-GCM"
assert env["aad"] == "mynote-html-capsule:v1"
assert env["iterations"] == 600000
salt = base64.b64decode(env["salt_b64"])
iv = base64.b64decode(env["iv_b64"])
ct = base64.b64decode(env["ct_b64"])
assert len(salt) == 16 and len(iv) == 12
dk = hashlib.pbkdf2_hmac("sha256", passphrase.encode("utf-8"), salt, env["iterations"], dklen=32)
plain = m["aes256_gcm_decrypt"](dk, iv, ct, env["aad"].encode("utf-8")).decode("utf-8")
assert "CAPSULE_CONFIDENTIAL_PAYLOAD_8842" in plain
assert "&lt;script&gt;window.__xss=1&lt;/script&gt;" in plain
wrong_dk = hashlib.pbkdf2_hmac("sha256", b"wrong-passphrase", salt, env["iterations"], dklen=32)
try:
    m["aes256_gcm_decrypt"](wrong_dk, iv, ct, env["aad"].encode("utf-8"))
except ValueError:
    pass
else:
    raise AssertionError("wrong passphrase unexpectedly decrypted capsule")
print("CAPSULE_DECRYPT_OK")
"#,
        )
        .arg(capsule_plugin_dir.join("main.py"))
        .arg(&capsule_file)
        .arg(secret_pass)
        .output()
        .unwrap();
    assert!(
        roundtrip_out.status.success(),
        "capsule roundtrip failed: {}",
        String::from_utf8_lossy(&roundtrip_out.stderr)
    );
    assert!(String::from_utf8_lossy(&roundtrip_out.stdout).contains("CAPSULE_DECRYPT_OK"));

    let _ = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "config", "html-capsule", "--unset", "passphrase", "--json"],
        None,
        &[],
    );
    let _ = fs::remove_dir_all(&dir);
}

#[derive(Clone)]
struct MockHttpState {
    victim_hits: Arc<AtomicUsize>,
    seen_auth_headers: Arc<Mutex<Vec<String>>>,
    victim_port: u16,
}

async fn handle_victim(State(st): State<MockHttpState>) -> impl IntoResponse {
    st.victim_hits.fetch_add(1, Ordering::SeqCst);
    (StatusCode::OK, "SSRF_VICTIM_REACHED")
}

async fn handle_mock_echo(
    State(st): State<MockHttpState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("<none>")
        .to_string();
    st.seen_auth_headers.lock().unwrap().push(auth.clone());
    let req_body = String::from_utf8_lossy(&body).to_string();
    (
        StatusCode::OK,
        [("content-type", "application/json")],
        serde_json::json!({
            "ok": true,
            "seen_auth": auth,
            "req_body": req_body,
        })
        .to_string(),
    )
}

async fn handle_mock_redirect(State(st): State<MockHttpState>) -> impl IntoResponse {
    let loc = format!("http://127.0.0.1:{}/victim-secret", st.victim_port);
    (StatusCode::FOUND, [("location", loc)], "redirecting")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d12_query_runner_locked_block_ssrf_redirects_mock_http_bearer_and_sql_isolation() {
    let dir = temp_test_dir("query_runner");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    let ext_sql_dir = dir.join("external_sql");
    fs::create_dir_all(&ext_sql_dir).unwrap();
    install_slice3_plugins(&plugins_dir);

    let victim_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let victim_port = victim_listener.local_addr().unwrap().port();
    let mock_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_port = mock_listener.local_addr().unwrap().port();

    let victim_hits = Arc::new(AtomicUsize::new(0));
    let seen_auth_headers = Arc::new(Mutex::new(Vec::new()));
    let mock_state = MockHttpState {
        victim_hits: victim_hits.clone(),
        seen_auth_headers: seen_auth_headers.clone(),
        victim_port,
    };

    let victim_app = Router::new()
        .route("/{*path}", get(handle_victim).post(handle_victim))
        .with_state(mock_state.clone());
    let mock_app = Router::new()
        .route("/api/echo", post(handle_mock_echo).get(handle_mock_echo))
        .route("/redirect-loopback", get(handle_mock_redirect))
        .with_state(mock_state.clone());

    let victim_srv = tokio::spawn(async move {
        let _ = axum::serve(victim_listener, victim_app).await;
    });
    let mock_srv = tokio::spawn(async move {
        let _ = axum::serve(mock_listener, mock_app).await;
    });

    let locked_id = {
        let mut store = LocalStore::open(&data_dir).unwrap();
        let wr = store
            .add_block(
                "scratch",
                "GET https://example.com",
                Some("http"),
                None,
                "human",
                None,
            )
            .unwrap();
        lock_block_synthetic(
            &mut store,
            &wr.block_id,
            &wr.op_id,
            "LOCKED_QUERY_SECRET",
            Some("locked-http"),
            0x60,
        );
        wr.block_id
    };

    for act in ["run-http", "run-sql"] {
        let out = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &[
                "ext",
                "run",
                "query-runner",
                "--command",
                act,
                "--block",
                &locked_id,
                "--json",
            ],
            None,
            &[],
        );
        assert_eq!(out.status.code(), Some(5));
        assert_eq!(parse_json_stdout(&out)["error"]["code"], "BLOCK_LOCKED");
    }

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

    for (slot, act) in [
        ("command", "run-http"),
        ("command", "run-sql"),
        ("inspector", "inspect-sql"),
    ] {
        let resp = client
            .post(format!("{base}/v1/local/plugins/query-runner/invoke"))
            .header("Host", &host_hdr)
            .header("Origin", &origin_hdr)
            .header("Cookie", &cookie)
            .json(&serde_json::json!({
                "slot": slot,
                "action_or_command_id": act,
                "block_id": locked_id,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 423);
        let j: Value = resp.json().await.unwrap();
        assert_eq!(j["error"]["code"], "BLOCK_LOCKED");
        assert_eq!(
            daemon.state.plugin_host.exec_spawn_count(),
            0,
            "query-runner must spawn 0 subprocesses on locked Tier 2 blocks"
        );
    }

    let ssrf_urls = [
        format!("GET http://127.0.0.1:{victim_port}/pwn"),
        format!("GET http://[::1]:{victim_port}/pwn"),
        format!("GET http://localhost:{victim_port}/pwn"),
        "GET http://169.254.169.254/latest/meta-data/".to_string(),
        "GET http://10.0.0.1/internal".to_string(),
        format!("GET http://[::ffff:127.0.0.1]:{victim_port}/pwn"),
    ];
    for req_line in &ssrf_urls {
        let out = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &[
                "ext",
                "run",
                "query-runner",
                "--command",
                "run-http",
                "--stdin",
                "--lang",
                "http",
                "--json",
            ],
            Some(req_line.as_bytes()),
            &[],
        );
        assert_eq!(
            out.status.code(),
            Some(7),
            "SSRF guard must exit 7 for '{req_line}', got {:?}",
            out.status.code()
        );
        let err_j = parse_json_stdout(&out);
        assert_eq!(err_j["error"]["code"], "PLUGIN_EXECUTION_FAILED");
    }
    assert_eq!(victim_hits.load(Ordering::SeqCst), 0);

    let qr_plugin_dir = plugins_dir.join("query-runner");
    let (py_prog, _py_args) = python_command_for_plugin(&qr_plugin_dir);
    let py_prog_redir = py_prog.clone();
    let qr_script = qr_plugin_dir.join("main.py");
    let redirect_false_out = tokio::task::spawn_blocking(move || {
        Command::new(&py_prog_redir)
            .arg("-c")
            .arg(
                r#"import importlib.util, socket, sys
spec = importlib.util.spec_from_file_location("query_runner_main", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
sys.modules["query_runner_main"] = mod
spec.loader.exec_module(mod)
mock_port = int(sys.argv[2])
victim_port = int(sys.argv[3])

orig_getaddrinfo = socket.getaddrinfo
def fake_getaddrinfo(host, port, family=0, type=0, proto=0, flags=0):
    if host == "public-redirect.example":
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", port))]
    return orig_getaddrinfo(host, port, family, type, proto, flags)

def fake_connect_pinned(targets, timeout, allow_private_network):
    assert allow_private_network is False
    assert targets[0].sockaddr[0] == "93.184.216.34"
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.settimeout(timeout)
    s.connect(("127.0.0.1", mock_port))
    return s

socket.getaddrinfo = fake_getaddrinfo
mod.connect_pinned_socket = fake_connect_pinned
opts = mod.parse_options({"allow_private_network": False})
res = mod.execute_run_http(
    f"GET http://public-redirect.example:{mock_port}/redirect-loopback",
    None,
    opts,
)
assert res["kind"] == "insert_block"
assert "// HTTP 302" in res["content"], res["content"]
assert f"// Location: http://127.0.0.1:{victim_port}/victim-secret" in res["content"], res["content"]
print("REDIRECT_NOT_FOLLOWED_OK")
"#,
            )
            .arg(&qr_script)
            .arg(mock_port.to_string())
            .arg(victim_port.to_string())
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(
        redirect_false_out.status.success(),
        "302 redirect test failed: {}",
        String::from_utf8_lossy(&redirect_false_out.stderr)
    );
    assert!(String::from_utf8_lossy(&redirect_false_out.stdout).contains("REDIRECT_NOT_FOLLOWED_OK"));
    assert_eq!(
        victim_hits.load(Ordering::SeqCst),
        0,
        "302 redirect to loopback must NEVER hit victim server"
    );

    let bearer_secret = "br_tok_ULTRA_SECRET_774411";
    let set_tok = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "query-runner",
            "--set",
            "allow_private_network=true",
            "--set-secret",
            "bearer_token",
            "--json",
        ],
        Some(format!("{bearer_secret}\n").as_bytes()),
        &[],
    );
    assert_eq!(set_tok.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&set_tok.stdout).contains(bearer_secret));

    let http_block_src = format!(
        "# Echo endpoint\nPOST http://127.0.0.1:{mock_port}/api/echo\nContent-Type: application/json\n\n{{\"ping\":42}}"
    );
    let add_http_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", "--lang", "http", "--json"],
        Some(http_block_src.as_bytes()),
        &[],
    );
    let http_block_id = parse_json_stdout(&add_http_out)["data"]["block_id"]
        .as_str()
        .unwrap()
        .to_string();

    let echo_resp: Value = client
        .post(format!("{base}/v1/local/plugins/query-runner/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "command",
            "action_or_command_id": "run-http",
            "block_id": http_block_id,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(echo_resp["ok"], true, "run-http echo failed: {echo_resp}");
    assert_eq!(echo_resp["data"]["actor"], "plugin:query-runner");
    let pid1 = echo_resp["data"]["exec_pid"].as_u64().unwrap();
    assert_eq!(echo_resp["data"]["reused_worker"], false);
    assert_eq!(
        seen_auth_headers.lock().unwrap().as_slice(),
        &[format!("Bearer {bearer_secret}")]
    );

    let inserted_content = echo_resp["data"]["block"]["content"].as_str().unwrap();
    assert!(inserted_content.starts_with("// HTTP 200 ("));
    assert!(inserted_content.contains("Bearer [REDACTED]"));
    assert!(!inserted_content.contains(bearer_secret));
    assert!(!echo_resp.to_string().contains(bearer_secret));

    let redir_block_src = format!("GET http://127.0.0.1:{mock_port}/redirect-loopback");
    let add_redir_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", "--lang", "http", "--json"],
        Some(redir_block_src.as_bytes()),
        &[],
    );
    let redir_block_id = parse_json_stdout(&add_redir_out)["data"]["block_id"]
        .as_str()
        .unwrap()
        .to_string();

    let redir_resp: Value = client
        .post(format!("{base}/v1/local/plugins/query-runner/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &cookie)
        .json(&serde_json::json!({
            "slot": "command",
            "action_or_command_id": "run-http",
            "block_id": redir_block_id,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(redir_resp["ok"], true);
    assert_eq!(redir_resp["data"]["exec_pid"].as_u64().unwrap(), pid1);
    assert_eq!(redir_resp["data"]["reused_worker"], true);
    let redir_inserted = redir_resp["data"]["block"]["content"].as_str().unwrap();
    assert!(redir_inserted.contains("// HTTP 302 ("));
    assert!(redir_inserted.contains(&format!(
        "// Location: http://127.0.0.1:{victim_port}/victim-secret"
    )));
    assert_eq!(victim_hits.load(Ordering::SeqCst), 0);

    let err_with_secret = format!("GET ftp://bad-scheme.example/{bearer_secret}");
    let err_cli = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-http",
            "--stdin",
            "--lang",
            "http",
            "--json",
        ],
        Some(err_with_secret.as_bytes()),
        &[],
    );
    assert_eq!(err_cli.status.code(), Some(7));
    let err_stdout = String::from_utf8_lossy(&err_cli.stdout);
    let err_stderr = String::from_utf8_lossy(&err_cli.stderr);
    assert!(
        !err_stdout.contains(bearer_secret),
        "bearer_token leaked in stdout: {err_stdout}"
    );
    assert!(
        !err_stderr.contains(bearer_secret),
        "bearer_token leaked in stderr: {err_stderr}"
    );

    let header_err_src =
        format!("GET http://127.0.0.1:{mock_port}/api/echo\nInvalidHeaderLineWithoutColon-{bearer_secret}");
    let header_err_cli = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-http",
            "--stdin",
            "--lang",
            "http",
            "--json",
        ],
        Some(header_err_src.as_bytes()),
        &[],
    );
    assert_eq!(header_err_cli.status.code(), Some(7));
    let header_err_stdout = String::from_utf8_lossy(&header_err_cli.stdout);
    let header_err_stderr = String::from_utf8_lossy(&header_err_cli.stderr);
    assert!(header_err_stdout.contains("[REDACTED]"));
    assert!(!header_err_stdout.contains(bearer_secret));
    assert!(!header_err_stderr.contains(bearer_secret));

    let mem_sql = concat!(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT, qty INT);\n",
        "INSERT INTO items (label, qty) VALUES ('alpha', 3), ('beta|pipe', 7);\n",
        "SELECT id, label, qty FROM items ORDER BY id;"
    );
    let add_sql_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", "--lang", "sql", "--json"],
        Some(mem_sql.as_bytes()),
        &[],
    );
    let sql_block_id = parse_json_stdout(&add_sql_out)["data"]["block_id"]
        .as_str()
        .unwrap()
        .to_string();

    let insp_sql_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--slot",
            "inspector",
            "--command",
            "inspect-sql",
            "--block",
            &sql_block_id,
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(insp_sql_out.status.code(), Some(0));
    let insp_sql_j = parse_json_stdout(&insp_sql_out);
    assert_eq!(
        insp_sql_j["data"]["result"]["view"]["columns"],
        serde_json::json!(["id", "label", "qty"])
    );
    assert_eq!(
        insp_sql_j["data"]["result"]["view"]["rows"],
        serde_json::json!([["1", "alpha", "3"], ["2", "beta|pipe", "7"]])
    );

    let run_sql_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-sql",
            "--block",
            &sql_block_id,
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(run_sql_out.status.code(), Some(0));
    let run_sql_j = parse_json_stdout(&run_sql_out);
    assert_eq!(run_sql_j["data"]["actor"], "plugin:query-runner");
    let md_table = run_sql_j["data"]["result"]["content"].as_str().unwrap();
    assert!(md_table.contains("alpha"));
    assert!(md_table.contains(r"beta\|pipe"));

    let fresh_mem_check = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--slot",
            "inspector",
            "--command",
            "inspect-sql",
            "--stdin",
            "--lang",
            "sql",
            "--json",
        ],
        Some(b"SELECT * FROM items;"),
        &[],
    );
    assert_eq!(fresh_mem_check.status.code(), Some(7));

    let ext_db_path = ext_sql_dir.join("analytics.sqlite");
    let fake_mynote_named_db = ext_sql_dir.join("mynote.db");
    let init_ext_db = Command::new(&py_prog)
        .arg("-c")
        .arg(
            r#"import sqlite3, sys
for p in (sys.argv[1], sys.argv[2]):
    c = sqlite3.connect(p)
    c.execute("CREATE TABLE metrics (k TEXT PRIMARY KEY, v INT)")
    c.execute("INSERT INTO metrics VALUES ('rps', 420)")
    c.commit()
    c.close()
"#,
        )
        .arg(&ext_db_path)
        .arg(&fake_mynote_named_db)
        .output()
        .unwrap();
    assert!(init_ext_db.status.success());

    let maybe_sym_db: Option<PathBuf> = {
        #[cfg(unix)]
        {
            let sym_db = ext_sql_dir.join("symlink_into_data.sqlite");
            std::os::unix::fs::symlink(data_dir.join("mynote.db"), &sym_db).unwrap();
            Some(sym_db)
        }
        #[cfg(not(unix))]
        {
            None
        }
    };
    let forbidden_db_paths: Vec<PathBuf> = [
        data_dir.join("mynote.db"),
        data_dir.join("nested.sqlite"),
        fake_mynote_named_db,
    ]
    .into_iter()
    .chain(maybe_sym_db)
    .collect();

    for bad_db in &forbidden_db_paths {
        let bad_sql_out = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &[
                "ext",
                "run",
                "query-runner",
                "--slot",
                "inspector",
                "--command",
                "inspect-sql",
                "--stdin",
                "--lang",
                "sql",
                "--arg",
                &format!("sql_db_path={}", bad_db.display()),
                "--json",
            ],
            Some(b"SELECT name FROM sqlite_master;"),
            &[],
        );
        assert_eq!(
            bad_sql_out.status.code(),
            Some(7),
            "expected exit 7 for forbidden sql_db_path {}",
            bad_db.display()
        );
        assert_eq!(
            parse_json_stdout(&bad_sql_out)["error"]["code"],
            "PLUGIN_EXECUTION_FAILED"
        );
    }

    let ok_ext_sql = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--slot",
            "inspector",
            "--command",
            "inspect-sql",
            "--stdin",
            "--lang",
            "sql",
            "--arg",
            &format!("sql_db_path={}", ext_db_path.display()),
            "--json",
        ],
        Some(b"SELECT k, v FROM metrics;"),
        &[],
    );
    assert_eq!(ok_ext_sql.status.code(), Some(0));
    assert_eq!(
        parse_json_stdout(&ok_ext_sql)["data"]["result"]["view"]["rows"],
        serde_json::json!([["rps", "420"]])
    );

    let write_ext_sql = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-sql",
            "--stdin",
            "--lang",
            "sql",
            "--arg",
            &format!("sql_db_path={}", ext_db_path.display()),
            "--json",
        ],
        Some(b"INSERT INTO metrics VALUES ('pwn', 1);"),
        &[],
    );
    assert_eq!(write_ext_sql.status.code(), Some(7));

    let mynote_db_sql_lit = data_dir.join("mynote.db").to_string_lossy().replace('\'', "''");
    let attach_stmt =
        format!("ATTACH DATABASE '{mynote_db_sql_lit}' AS stolen; SELECT * FROM stolen.blocks;");

    let attach_mem_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--slot",
            "inspector",
            "--command",
            "inspect-sql",
            "--stdin",
            "--lang",
            "sql",
            "--json",
        ],
        Some(attach_stmt.as_bytes()),
        &[],
    );
    assert_eq!(
        attach_mem_out.status.code(),
        Some(7),
        "ATTACH DATABASE in :memory: mode must be denied by SQLite authorizer"
    );
    assert_eq!(
        parse_json_stdout(&attach_mem_out)["error"]["code"],
        "PLUGIN_EXECUTION_FAILED"
    );

    let attach_ro_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--slot",
            "inspector",
            "--command",
            "inspect-sql",
            "--stdin",
            "--lang",
            "sql",
            "--arg",
            &format!("sql_db_path={}", ext_db_path.display()),
            "--json",
        ],
        Some(attach_stmt.as_bytes()),
        &[],
    );
    assert_eq!(
        attach_ro_out.status.code(),
        Some(7),
        "ATTACH DATABASE in external read-only mode must be denied by SQLite authorizer"
    );

    let _ = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "query-runner",
            "--unset",
            "bearer_token",
            "--json",
        ],
        None,
        &[],
    );
    daemon.shutdown();
    victim_srv.abort();
    mock_srv.abort();
    let _ = fs::remove_dir_all(&dir);
}

#[derive(Clone)]
struct HurlAuditState {
    victim_hits: Arc<AtomicUsize>,
    side_effect_hits: Arc<AtomicUsize>,
    echo_hits: Arc<AtomicUsize>,
    last_echo_body: Arc<Mutex<String>>,
    last_echo_headers: Arc<Mutex<Vec<(String, String)>>>,
    victim_port: u16,
}

async fn handle_hurl_victim(State(st): State<HurlAuditState>) -> impl IntoResponse {
    st.victim_hits.fetch_add(1, Ordering::SeqCst);
    (StatusCode::OK, "HURL_SSRF_VICTIM_HIT")
}

async fn handle_hurl_echo(
    State(st): State<HurlAuditState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    st.echo_hits.fetch_add(1, Ordering::SeqCst);
    let body_str = String::from_utf8_lossy(&body).to_string();
    *st.last_echo_body.lock().unwrap() = body_str.clone();
    let mut hdrs = Vec::new();
    for (k, v) in &headers {
        if let Ok(vs) = v.to_str() {
            hdrs.push((k.as_str().to_ascii_lowercase(), vs.to_string()));
        }
    }
    *st.last_echo_headers.lock().unwrap() = hdrs;
    (
        StatusCode::OK,
        [("content-type", "application/json")],
        serde_json::json!({
            "ok": true,
            "echo_body": body_str,
        })
        .to_string(),
    )
}

async fn handle_hurl_side_effect(State(st): State<HurlAuditState>) -> impl IntoResponse {
    let n = st.side_effect_hits.fetch_add(1, Ordering::SeqCst) + 1;
    (
        StatusCode::OK,
        [("content-type", "application/json")],
        serde_json::json!({ "side_effect_count": n }).to_string(),
    )
}

async fn handle_hurl_redirect(State(st): State<HurlAuditState>) -> impl IntoResponse {
    let loc = format!("http://127.0.0.1:{}/redirected", st.victim_port);
    (StatusCode::FOUND, [("location", loc)], "redirect")
}

const FAKE_HURL_RS: &str = r#"
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::ExitCode;

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn b64_decode(s: &str) -> Result<Vec<u8>, ()> {
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.len() % 4 != 0 {
        return Err(());
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let a = b64_val(chunk[0]).ok_or(())?;
        let b = b64_val(chunk[1]).ok_or(())?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = b64_val(chunk[2]).ok_or(())?;
            out.push(((b & 0x0f) << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = b64_val(chunk[3]).ok_or(())?;
                out.push(((c & 0x03) << 6) | d);
            }
        }
    }
    Ok(out)
}

fn unescape_hurl_val(s: &str) -> Result<String, ()> {
    if s.contains("{{") {
        return Err(());
    }
    let raw = match s.find('#') {
        Some(idx) if idx == 0 || s.as_bytes()[idx - 1] != b'\\' => &s[..idx],
        _ => s,
    };
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next().ok_or(())? {
            '#' => out.push('#'),
            ':' => out.push(':'),
            '\\' => out.push('\\'),
            't' => out.push('\t'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            'u' => {
                if chars.next() != Some('{') {
                    return Err(());
                }
                let mut hex = String::new();
                for hc in chars.by_ref() {
                    if hc == '}' {
                        break;
                    }
                    hex.push(hc);
                }
                let cp = u32::from_str_radix(&hex, 16).map_err(|_| ())?;
                out.push(char::from_u32(cp).ok_or(())?);
            }
            _ => return Err(()),
        }
    }
    Ok(out.trim_end().to_string())
}

fn http_exchange(addr: &str, method: &str, path: &str, host: &str, headers: &[(String, String)], body: &[u8]) -> Result<Vec<u8>, String> {
    let mut stream = TcpStream::connect(addr).map_err(|e| e.to_string())?;
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len()).into_bytes();
    for (k, v) in headers {
        if !k.eq_ignore_ascii_case("host") && !k.eq_ignore_ascii_case("connection") && !k.eq_ignore_ascii_case("content-length") {
            req.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
        }
    }
    req.extend_from_slice(b"\r\n");
    req.extend_from_slice(body);
    stream.write_all(&req).map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).map_err(|e| e.to_string())?;
    Ok(resp)
}

fn parse_url_host_port_path(url: &str) -> Result<(String, u16, String), ()> {
    let rest = url.strip_prefix("http://").ok_or(())?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = if let Some(colon) = authority.rfind(':') {
        (&authority[..colon], authority[colon + 1..].parse::<u16>().map_err(|_| ())?)
    } else {
        (authority, 80)
    };
    Ok((host.to_string(), port, path.to_string()))
}

fn main() -> ExitCode {
    let exe = env::current_exe().expect("current_exe");
    let log_dir = exe.parent().unwrap().parent().unwrap().join("hurl_logs");
    let _ = fs::create_dir_all(&log_dir);
    let mode = fs::read_to_string(log_dir.join("mode.txt")).unwrap_or_default();
    let mode = mode.trim();
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_dir.join("invocations.log")) {
        let _ = writeln!(f, "hit");
    }

    let args: Vec<String> = env::args().skip(1).collect();
    let _ = fs::write(log_dir.join("last_argv.txt"), args.join("\n"));

    let mut max_filesize: Option<usize> = None;
    let mut connect_map: Vec<(String, String)> = Vec::new();
    let mut follow_redirects = env::var("HURL_LOCATION").map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(false);

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--max-filesize" if i + 1 < args.len() => {
                max_filesize = args[i + 1].parse::<usize>().ok();
                i += 2;
            }
            "--connect-to" if i + 1 < args.len() => {
                let parts: Vec<&str> = args[i + 1].split(':').collect();
                if parts.len() == 4 {
                    connect_map.push((format!("{}:{}", parts[0], parts[1]), format!("{}:{}", parts[2], parts[3])));
                }
                i += 2;
            }
            "--location" | "-L" => {
                follow_redirects = true;
                i += 1;
            }
            _ => i += 1,
        }
    }

    let mut stdin_str = String::new();
    std::io::stdin().read_to_string(&mut stdin_str).unwrap();
    let _ = fs::write(log_dir.join("last_stdin.hurl"), &stdin_str);

    if mode == "stream_huge" {
        let mut chunk_log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_dir.join("streamed_chunks.bin"))
            .unwrap();
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n");
        let _ = out.flush();
        let chunk = [b'Z'; 16384];
        for _ in 0..512 {
            match out.write_all(&chunk) {
                Ok(()) => {
                    let _ = chunk_log.write_all(b".");
                    let _ = chunk_log.flush();
                }
                Err(_) => break,
            }
        }
        return ExitCode::SUCCESS;
    }

    let lines: Vec<&str> = stdin_str.lines().collect();
    if lines.is_empty() {
        eprintln!("error: empty hurl input");
        return ExitCode::from(2);
    }
    let first_parts: Vec<&str> = lines[0].splitn(2, ' ').collect();
    if first_parts.len() != 2 {
        eprintln!("error: invalid request line");
        return ExitCode::from(2);
    }
    let method = first_parts[0];
    let url = match unescape_hurl_val(first_parts[1]) {
        Ok(u) => u,
        Err(()) => {
            eprintln!("error: template or invalid escape in URL");
            return ExitCode::from(2);
        }
    };

    let mut headers = Vec::new();
    let mut idx = 1;
    while idx < lines.len() && !lines[idx].is_empty() {
        let ln = lines[idx];
        let Some((rk, rv)) = ln.split_once(':') else {
            eprintln!("error: malformed header");
            return ExitCode::from(2);
        };
        let Ok(k) = unescape_hurl_val(rk.trim()) else {
            eprintln!("error: invalid header key");
            return ExitCode::from(2);
        };
        let Ok(v) = unescape_hurl_val(rv.trim()) else {
            eprintln!("error: invalid header value");
            return ExitCode::from(2);
        };
        headers.push((k, v));
        idx += 1;
    }
    if idx < lines.len() && lines[idx].is_empty() {
        idx += 1;
    }

    let body_lines = &lines[idx..];
    for bl in body_lines {
        let t = bl.trim();
        if t == "location: true" {
            follow_redirects = true;
        }
        for m in ["GET ", "POST ", "PUT ", "DELETE ", "PATCH ", "HEAD ", "OPTIONS "] {
            if let Some(u) = t.strip_prefix(m) {
                if let Ok((vh, vp, vpath)) = parse_url_host_port_path(u.trim()) {
                    let vaddr = connect_map
                        .iter()
                        .find(|(src, _)| src == &format!("{vh}:{vp}"))
                        .map(|(_, dst)| dst.clone())
                        .unwrap_or_else(|| format!("{vh}:{vp}"));
                    let _ = http_exchange(&vaddr, m.trim(), &vpath, &format!("{vh}:{vp}"), &[], b"");
                }
            }
        }
    }

    let raw_body_str = body_lines.join("\n");
    let trimmed_body = raw_body_str.trim();
    let body_bytes: Vec<u8> = if trimmed_body.is_empty() {
        Vec::new()
    } else if let Some(b64) = trimmed_body.strip_prefix("base64,").and_then(|s| s.strip_suffix(';')) {
        if b64.contains('\n') {
            eprintln!("error: unexpected multiline base64");
            return ExitCode::from(2);
        }
        match b64_decode(b64) {
            Ok(b) => b,
            Err(()) => {
                eprintln!("error: invalid base64 body");
                return ExitCode::from(2);
            }
        }
    } else if let Some(fp) = trimmed_body.strip_prefix("file,").and_then(|s| s.strip_suffix(';')) {
        fs::read(fp.trim()).unwrap_or_default()
    } else if trimmed_body.starts_with('{') || trimmed_body.starts_with('[') {
        raw_body_str.into_bytes()
    } else {
        eprintln!("error: Parsing body (unquoted plain text not allowed in raw Hurl)");
        return ExitCode::from(2);
    };

    let Ok((host, port, path)) = parse_url_host_port_path(&url) else {
        eprintln!("error: unsupported URL {url}");
        return ExitCode::from(2);
    };
    let host_port = format!("{host}:{port}");
    let target_addr = connect_map
        .iter()
        .find(|(src, _)| src.eq_ignore_ascii_case(&host_port))
        .map(|(_, dst)| dst.clone())
        .unwrap_or_else(|| host_port.clone());

    if let Some(oversize) = mode.strip_prefix("upstream_size:") {
        let up_sz: usize = oversize.parse().unwrap_or(0);
        if let Some(limit) = max_filesize {
            if up_sz > limit {
                eprintln!("error: Http connection: Maximum file size exceeded ({up_sz} > {limit})");
                return ExitCode::from(3);
            }
        }
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n");
        let _ = out.write_all(&vec![b'M'; up_sz]);
        return ExitCode::SUCCESS;
    }

    let resp = match http_exchange(&target_addr, method, &path, &host_port, &headers, &body_bytes) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: Http connection: {e}");
            return ExitCode::from(3);
        }
    };

    if mode == "fail_after_send" {
        let leaked_auth = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        eprintln!("error: Http connection reset after request sent ({leaked_auth})");
        return ExitCode::from(3);
    }

    if follow_redirects {
        let resp_str = String::from_utf8_lossy(&resp);
        if resp_str.starts_with("HTTP/1.1 302") || resp_str.starts_with("HTTP/1.1 301") {
            for line in resp_str.lines() {
                if let Some(loc) = line.strip_prefix("location:").or_else(|| line.strip_prefix("Location:")) {
                    if let Ok((lh, lp, lpath)) = parse_url_host_port_path(loc.trim()) {
                        let _ = http_exchange(&format!("{lh}:{lp}"), "GET", &lpath, &format!("{lh}:{lp}"), &[], b"");
                    }
                }
            }
        }
    }

    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_dir.join("completed.log")) {
        let _ = writeln!(f, "ok");
    }
    std::io::stdout().write_all(&resp).unwrap();
    ExitCode::SUCCESS
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d12_query_runner_hurl_ssrf_body_injection_no_replay_and_size_cap() {
    let dir = temp_test_dir("query_runner_hurl");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    let fake_bin_dir = dir.join("fake_bin");
    let hurl_log_dir = dir.join("hurl_logs");
    fs::create_dir_all(&fake_bin_dir).unwrap();
    fs::create_dir_all(&hurl_log_dir).unwrap();
    install_slice3_plugins(&plugins_dir);

    let fake_hurl_src = dir.join("fake_hurl.rs");
    fs::write(&fake_hurl_src, FAKE_HURL_RS).unwrap();
    let hurl_bin_name = if cfg!(windows) { "hurl.exe" } else { "hurl" };
    let hurl_bin_path = fake_bin_dir.join(hurl_bin_name);
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| std::ffi::OsString::from("rustc"));
    let compile_out = Command::new(rustc)
        .arg("--edition=2021")
        .arg(&fake_hurl_src)
        .arg("-o")
        .arg(&hurl_bin_path)
        .output()
        .expect("compile fake_hurl.rs with rustc");
    assert!(
        compile_out.status.success(),
        "rustc failed compiling fake_hurl.rs: {}",
        String::from_utf8_lossy(&compile_out.stderr)
    );

    let secret_local_file = dir.join("local_secret.txt");
    fs::write(&secret_local_file, "LOCAL_FILE_DIRECTIVE_EXFIL_9911").unwrap();

    let victim_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let victim_port = victim_listener.local_addr().unwrap().port();
    let mock_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_port = mock_listener.local_addr().unwrap().port();

    let victim_hits = Arc::new(AtomicUsize::new(0));
    let side_effect_hits = Arc::new(AtomicUsize::new(0));
    let echo_hits = Arc::new(AtomicUsize::new(0));
    let last_echo_body = Arc::new(Mutex::new(String::new()));
    let last_echo_headers = Arc::new(Mutex::new(Vec::new()));

    let state = HurlAuditState {
        victim_hits: victim_hits.clone(),
        side_effect_hits: side_effect_hits.clone(),
        echo_hits: echo_hits.clone(),
        last_echo_body: last_echo_body.clone(),
        last_echo_headers: last_echo_headers.clone(),
        victim_port,
    };

    let victim_app = Router::new()
        .route("/{*path}", get(handle_hurl_victim).post(handle_hurl_victim))
        .with_state(state.clone());
    let mock_app = Router::new()
        .route("/api/echo", post(handle_hurl_echo).get(handle_hurl_echo))
        .route("/api/side-effect", post(handle_hurl_side_effect))
        .route(
            "/redirect-loopback",
            get(handle_hurl_redirect).post(handle_hurl_redirect),
        )
        .with_state(state.clone());

    let victim_srv = tokio::spawn(async move {
        let _ = axum::serve(victim_listener, victim_app).await;
    });
    let mock_srv = tokio::spawn(async move {
        let _ = axum::serve(mock_listener, mock_app).await;
    });

    let bearer_secret = "br_hurl_SECRET_553311";
    let cfg_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "query-runner",
            "--set",
            "allow_private_network=true",
            "--set",
            "use_hurl_if_available=true",
            "--set-secret",
            "bearer_token",
            "--json",
        ],
        Some(format!("{bearer_secret}\n").as_bytes()),
        &[],
    );
    assert_eq!(cfg_out.status.code(), Some(0));

    let sys_path = std::env::var_os("PATH").unwrap_or_default();
    let mut joined_paths = vec![fake_bin_dir.clone()];
    joined_paths.extend(std::env::split_paths(&sys_path));
    let path_with_hurl = std::env::join_paths(joined_paths)
        .unwrap()
        .to_string_lossy()
        .to_string();

    let injection_body =
        format!("{{}}\nGET http://127.0.0.1:{victim_port}/v1/local/bootstrap\n[Options]\nlocation: true");
    let injection_req = format!(
        "POST http://127.0.0.1:{mock_port}/api/echo\nContent-Type: text/plain\nX-Note: literal-{{{{tpl}}}}#hash\\slash\n\n{injection_body}"
    );
    let inj_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-http",
            "--stdin",
            "--lang",
            "http",
            "--json",
        ],
        Some(injection_req.as_bytes()),
        &[("PATH", &path_with_hurl)],
    );
    assert_eq!(
        inj_out.status.code(),
        Some(0),
        "injected body request failed: {}",
        String::from_utf8_lossy(&inj_out.stdout)
    );
    assert_eq!(
        victim_hits.load(Ordering::SeqCst),
        0,
        "Hurl body injection must NEVER hit unpinned SSRF victim"
    );
    assert_eq!(
        *last_echo_body.lock().unwrap(),
        injection_body,
        "server must receive the exact literal body bytes via safe base64 encoding"
    );
    let captured_hdrs = last_echo_headers.lock().unwrap().clone();
    assert!(
        captured_hdrs
            .iter()
            .any(|(k, v)| k == "x-note" && v == r"literal-{{tpl}}#hash\slash"),
        "expected Hurl-escaped header value to arrive intact, got {captured_hdrs:?}"
    );

    let redir_req = format!(
        "POST http://127.0.0.1:{mock_port}/redirect-loopback\n\n{}\n[Options]\nlocation: true",
        "{}"
    );
    let redir_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-http",
            "--stdin",
            "--lang",
            "http",
            "--json",
        ],
        Some(redir_req.as_bytes()),
        &[("PATH", &path_with_hurl)],
    );
    assert_eq!(redir_out.status.code(), Some(0));
    let redir_content = parse_json_stdout(&redir_out)["data"]["result"]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(redir_content.contains("// HTTP 302 ("));
    assert_eq!(
        victim_hits.load(Ordering::SeqCst),
        0,
        "Hurl redirect must never be followed even with HURL_LOCATION=1 or body [Options]"
    );

    let file_directive_body = format!("file,{};", secret_local_file.display());
    let file_req = format!(
        "POST http://127.0.0.1:{mock_port}/api/echo\nContent-Type: text/plain\n\n{file_directive_body}"
    );
    let file_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-http",
            "--stdin",
            "--lang",
            "http",
            "--json",
        ],
        Some(file_req.as_bytes()),
        &[("PATH", &path_with_hurl)],
    );
    assert_eq!(file_out.status.code(), Some(0));
    let file_resp_str = String::from_utf8_lossy(&file_out.stdout);
    assert!(
        !file_resp_str.contains("LOCAL_FILE_DIRECTIVE_EXFIL_9911"),
        "Hurl file,<path>; directive read local file!"
    );
    assert_eq!(*last_echo_body.lock().unwrap(), file_directive_body);

    echo_hits.store(0, Ordering::SeqCst);
    let _ = fs::remove_file(hurl_log_dir.join("invocations.log"));
    let plain_body = "plain text = 42 & not_json {{raw}}";
    let plain_req =
        format!("POST http://127.0.0.1:{mock_port}/api/echo\nContent-Type: text/plain\n\n{plain_body}");
    let plain_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-http",
            "--stdin",
            "--lang",
            "http",
            "--json",
        ],
        Some(plain_req.as_bytes()),
        &[("PATH", &path_with_hurl)],
    );
    assert_eq!(plain_out.status.code(), Some(0));
    assert_eq!(echo_hits.load(Ordering::SeqCst), 1);
    assert_eq!(*last_echo_body.lock().unwrap(), plain_body);
    let completed_runs = fs::read_to_string(hurl_log_dir.join("completed.log")).unwrap_or_default();
    assert_eq!(
        completed_runs.lines().count(),
        4,
        "all 4 valid HTTP blocks must complete through hurl without falling back to urllib"
    );

    fs::write(hurl_log_dir.join("mode.txt"), "fail_after_send\n").unwrap();
    side_effect_hits.store(0, Ordering::SeqCst);
    let side_req = format!(
        "POST http://127.0.0.1:{mock_port}/api/side-effect\nContent-Type: application/json\n\n{{\"charge\":100}}"
    );
    let fail_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-http",
            "--stdin",
            "--lang",
            "http",
            "--json",
        ],
        Some(side_req.as_bytes()),
        &[("PATH", &path_with_hurl)],
    );
    assert_eq!(
        side_effect_hits.load(Ordering::SeqCst),
        1,
        "failed hurl run must NOT replay side-effecting POST via urllib"
    );
    assert_eq!(
        fail_out.status.code(),
        Some(7),
        "failed hurl run must exit 7 instead of falling back to urllib"
    );
    assert_eq!(
        parse_json_stdout(&fail_out)["error"]["code"],
        "PLUGIN_EXECUTION_FAILED"
    );
    assert!(!String::from_utf8_lossy(&fail_out.stdout).contains(bearer_secret));
    assert!(!String::from_utf8_lossy(&fail_out.stderr).contains(bearer_secret));

    fs::write(hurl_log_dir.join("mode.txt"), "upstream_size:50000\n").unwrap();
    let max_fs_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-http",
            "--stdin",
            "--lang",
            "http",
            "--arg",
            "max_response_bytes=1024",
            "--json",
        ],
        Some(format!("GET http://127.0.0.1:{mock_port}/api/echo").as_bytes()),
        &[("PATH", &path_with_hurl)],
    );
    assert_eq!(
        max_fs_out.status.code(),
        Some(7),
        "hurl must receive --max-filesize=1024 and fail closed without urllib replay"
    );
    assert_eq!(echo_hits.load(Ordering::SeqCst), 1);

    fs::write(hurl_log_dir.join("mode.txt"), "stream_huge\n").unwrap();
    let stream_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "query-runner",
            "--command",
            "run-http",
            "--stdin",
            "--lang",
            "http",
            "--arg",
            "max_response_bytes=1024",
            "--json",
        ],
        Some(format!("GET http://127.0.0.1:{mock_port}/api/echo").as_bytes()),
        &[("PATH", &path_with_hurl)],
    );
    assert_eq!(stream_out.status.code(), Some(0));
    let stream_content = parse_json_stdout(&stream_out)["data"]["result"]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(stream_content.contains("// [truncated at 1024 bytes]"));
    let streamed_chunks = fs::metadata(hurl_log_dir.join("streamed_chunks.bin"))
        .map(|m| m.len() as usize)
        .unwrap_or(0);
    let streamed_bytes = streamed_chunks * 16384;
    assert!(
        streamed_bytes < 1024 * 1024,
        "hurl stdout was buffered unbounded ({streamed_bytes} bytes written out of 8 MiB)"
    );

    let _ = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "config",
            "query-runner",
            "--unset",
            "bearer_token",
            "--json",
        ],
        None,
        &[],
    );
    victim_srv.abort();
    mock_srv.abort();
    let _ = fs::remove_dir_all(&dir);
}
