//! Cross-platform `M5-P1` integration suite (`docs/interface-contracts.md` §1, §2.3 & §3.3,
//! `docs/architecture-proposal.md` §5.7 & §7, Issue #81).
//!
//! Runs identically across macOS (`0600` UDS), Linux (`0600` UDS), and Windows (Owner-SDDL Named Pipe):
//! 1. Offline / CLI flag & buffer-filter validation (`SYNC_OFFLINE` exit 6, `INVALID_ARGUMENT` exit 2,
//!    `NOT_FOUND` exit 3, L2 `--help`);
//! 2. Live `block.saved` NDJSON streaming with `actor` preservation AND `SEC-03` / `SEC-10` hard
//!    redaction of Tier 2 locked blocks (`is_locked: true`, `content: null`, zero plaintext or
//!    `mnb1`/`mnw1`/`key_id` secrets on stdout/stderr);
//! 3. Buffer filter (`--buf <name>` and `--buf <ulid>`) plus `--clip` (`clip.received` & `clip.ephemeral`);
//! 4. Clean disconnect on `--max-events` AND abrupt client termination (`ipc_subscriber_count` returns
//!    to `0` with subsequent `LocalIpc` `Ping` / `Apply` unaffected).

use base64::Engine;
use mynote_cli::clipboard::{InMemoryClipboard, SystemClipboard};
use mynote_cli::daemon::{start_daemon_with_clipboard, DaemonConfig, RunningDaemon};
use mynote_cli::local_ipc::{try_send_ipc, ApplyMeta, ApplyRequest, LocalIpcRequest};
use mynote_cli::runner::run_from;
use mynote_core::clip::{encrypt_mnc1_meta, ClipKind, ClipMetaV1, ClipSourceMode};
use mynote_core::crypto::encrypt_mnb1;
use mynote_core::ids::{BlockId, ClipId, DeviceId, KeyId, OpId, Ulid};
use mynote_core::vault::{create_vault_header, unlock_vault_with_passphrase};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_mynote")
}

fn temp_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("mn_m5p1_{tag}_{}_{ts}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

async fn start_hermetic_daemon(dir: &Path) -> RunningDaemon {
    let clip: Arc<dyn SystemClipboard> = Arc::new(InMemoryClipboard::new());
    start_daemon_with_clipboard(
        DaemonConfig {
            data_dir: dir.to_path_buf(),
            port: 0,
            enable_cloud_sync: false,
        },
        clip,
    )
    .await
    .expect("start hermetic daemon")
}

async fn wait_for_subscribers(daemon: &RunningDaemon, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while daemon.state.ipc_subscriber_count() != expected {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for ipc_subscriber_count == {expected} (actual={})",
            daemon.state.ipc_subscriber_count()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn spawn_watch_child(data_dir: &Path, extra_args: &[&str]) -> Child {
    Command::new(bin_path())
        .arg("--data-dir")
        .arg(data_dir)
        .arg("watch")
        .args(extra_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mynote watch")
}

fn wait_child_bounded(mut child: Child, timeout: Duration) -> (i32, String, String) {
    let mut out_pipe = child.stdout.take().expect("child stdout");
    let mut err_pipe = child.stderr.take().expect("child stderr");

    let out_handle = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out_pipe.read_to_string(&mut s);
        s
    });
    let err_handle = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err_pipe.read_to_string(&mut s);
        s
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(st) = child.try_wait().expect("try_wait child") {
            break st;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("mynote watch child timed out after {:?}", timeout);
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    (status.code().unwrap_or(-1), stdout, stderr)
}

#[test]
fn watch_offline_and_argument_validation_contracts() {
    let empty_dir = temp_dir("offline");

    // 1. Help succeeds and documents all flags
    let help_out = Command::new(bin_path())
        .args(["watch", "--help"])
        .stdin(Stdio::null())
        .output()
        .expect("run watch --help");
    assert_eq!(help_out.status.code(), Some(0));
    let help_txt = String::from_utf8_lossy(&help_out.stdout);
    assert!(help_txt.contains("--buf"));
    assert!(help_txt.contains("--clip"));
    assert!(help_txt.contains("--max-events"));
    assert!(help_txt.contains("--jsonl"));

    // 2. Missing --jsonl -> exit 2 INVALID_ARGUMENT
    let code_no_jsonl = run_from(["mynote", "--data-dir", &empty_dir.to_string_lossy(), "watch"]);
    assert_eq!(code_no_jsonl, 2);

    // 3. --json instead of --jsonl -> exit 2 INVALID_ARGUMENT with single-line JSON error envelope
    let json_err = Command::new(bin_path())
        .arg("--data-dir")
        .arg(&empty_dir)
        .args(["watch", "--json"])
        .stdin(Stdio::null())
        .output()
        .expect("run watch --json");
    assert_eq!(json_err.status.code(), Some(2));
    let env: Value = serde_json::from_slice(&json_err.stdout).expect("valid error envelope");
    assert_eq!(env["ok"], false);
    assert_eq!(env["error"]["code"], "INVALID_ARGUMENT");

    // 4. --max-events 0 -> exit 2 INVALID_ARGUMENT
    let zero_max = Command::new(bin_path())
        .arg("--data-dir")
        .arg(&empty_dir)
        .args(["watch", "--max-events", "0", "--jsonl"])
        .stdin(Stdio::null())
        .output()
        .expect("run watch --max-events 0");
    assert_eq!(zero_max.status.code(), Some(2));
    let zero_env: Value = serde_json::from_slice(&zero_max.stdout).unwrap();
    assert_eq!(zero_env["error"]["code"], "INVALID_ARGUMENT");

    // 5. Daemon not running -> exit 6 SYNC_OFFLINE and zero stray SQLite creation
    let offline = Command::new(bin_path())
        .arg("--data-dir")
        .arg(&empty_dir)
        .args(["watch", "--jsonl"])
        .stdin(Stdio::null())
        .output()
        .expect("run watch offline");
    assert_eq!(offline.status.code(), Some(6));
    let off_env: Value = serde_json::from_slice(&offline.stdout).unwrap();
    assert_eq!(off_env["ok"], false);
    assert_eq!(off_env["error"]["code"], "SYNC_OFFLINE");
    assert!(
        !empty_dir.join("mynote.db").exists(),
        "mynote watch must be strictly read-only and never initialize mynote.db"
    );

    let _ = std::fs::remove_dir_all(&empty_dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watch_streams_block_saved_and_strictly_redacts_tier2_locked_blocks() {
    let dir = temp_dir("locked_redaction");
    let daemon = start_hermetic_daemon(&dir).await;

    // Non-existent buffer filter fails immediately with exit 3 NOT_FOUND
    let bad_buf_child = spawn_watch_child(&dir, &["--buf", "no-such-buffer", "--jsonl"]);
    let (bad_code, bad_out, _bad_err) =
        tokio::task::spawn_blocking(move || wait_child_bounded(bad_buf_child, Duration::from_secs(5)))
            .await
            .unwrap();
    assert_eq!(bad_code, 3);
    let bad_env: Value = serde_json::from_str(bad_out.trim()).unwrap();
    assert_eq!(bad_env["error"]["code"], "NOT_FOUND");
    wait_for_subscribers(&daemon, 0).await;

    // Start live watcher expecting 3 block.saved events:
    //   (1) unlocked Tier 1 add with custom actor "plugin:calc-inline"
    //   (2) newly created Tier 2 locked block with secret canary #1
    //   (3) locking block #1 into Tier 2 with secret canary #2
    let watcher = spawn_watch_child(&dir, &["--jsonl", "--max-events", "3"]);
    wait_for_subscribers(&daemon, 1).await;

    // Event 1: Add Tier 1 unlocked block via CLI -> Daemon LocalIpc Apply
    let dir_add = dir.clone();
    let add_out = tokio::task::spawn_blocking(move || {
        Command::new(bin_path())
            .arg("--data-dir")
            .arg(&dir_add)
            .args([
                "--actor",
                "plugin:calc-inline",
                "add",
                "tier1 visible note 你好 🚀",
                "--buf",
                "scratch",
                "--lang",
                "markdown",
                "--json",
            ])
            .stdin(Stdio::null())
            .output()
            .expect("mynote add")
    })
    .await
    .unwrap();
    assert_eq!(add_out.status.code(), Some(0));
    let add_json: Value = serde_json::from_slice(&add_out.stdout).unwrap();
    let blk1_id = add_json["data"]["block_id"].as_str().unwrap().to_string();
    let blk1_op = add_json["data"]["op_id"].as_str().unwrap().to_string();
    let scratch_id = add_json["data"]["buffer_id"].as_str().unwrap().to_string();

    // Prepare real Tier 2 Vault materials in memory (Daemon NEVER sees passphrase, VKEK, or plaintext)
    let recovery_pk = daemon.state.store.lock().unwrap().recovery_pk().unwrap();
    let vkek = [0x42u8; 32];
    let vkek_kid = mynote_core::ids::VkekKid::from_ulid(Ulid::from_parts(1_795_600_000_000, [1u8; 10]));
    let header = create_vault_header(
        b"WatchVault#Pass2026",
        &recovery_pk,
        vkek_kid,
        &vkek,
        [2u8; 16],
        [3u8; 24],
        [4u8; 32],
        [5u8; 24],
        1_795_600_000_000,
    )
    .unwrap();
    let header_blob = rmp_serde::to_vec_named(&header).unwrap();
    let unlocked = unlock_vault_with_passphrase(b"WatchVault#Pass2026", &header).unwrap();

    let b64 = base64::engine::general_purpose::STANDARD;
    {
        let dir_vh = dir.clone();
        let hb64 = b64.encode(&header_blob);
        tokio::task::spawn_blocking(move || {
            try_send_ipc(
                &dir_vh,
                &LocalIpcRequest::Apply {
                    meta: ApplyMeta {
                        actor: "human".into(),
                        idempotency_key: None,
                        allow_empty: true,
                        force: false,
                    },
                    request: ApplyRequest::PutVaultHeader {
                        gen: 1,
                        blob_b64: hb64,
                    },
                },
                Duration::from_secs(5),
            )
        })
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    }

    // Event 2: Direct Tier 2 locked block creation containing Canary #1
    let canary_new = "TOP_SECRET_TIER2_CANARY_M5P1_DIRECT_884422";
    let blk2_id = BlockId::from_ulid(Ulid::from_parts(1_795_600_000_100, [6u8; 10]));
    let op2_id = OpId::from_ulid(Ulid::from_parts(1_795_600_000_101, [7u8; 10]));
    let key2_id = KeyId::from_ulid(Ulid::from_parts(1_795_600_000_102, [8u8; 10]));
    let bdek2 = [0x55u8; 32];
    let mnb1_2 = encrypt_mnb1(blk2_id.as_bytes(), op2_id, key2_id, &bdek2, canary_new, [9u8; 24]).unwrap();
    let mnw1_2 = unlocked.wrap_bdek(key2_id, blk2_id, &bdek2, [10u8; 24]).unwrap();
    let mnb1_2_b64 = b64.encode(&mnb1_2);
    let mnw1_2_b64 = b64.encode(&mnw1_2);
    {
        let mut store = daemon.state.store.lock().unwrap();
        store
            .add_tier2_block(
                &blk2_id.to_string(),
                mynote_store::Tier2OpInput {
                    op_id: &op2_id.to_string(),
                    key_id: &key2_id.to_string(),
                    mnb1: &mnb1_2,
                    mnw1: Some(&mnw1_2),
                },
                &scratch_id,
                "json",
                None,
                Some("private hint"),
                "human",
            )
            .unwrap();
    }
    // Trigger broadcast through LockBlockTier2 on blk1 next, and also verify direct Tier 2 via HTTP/Apply:
    // Let's emit blk2 via Update/Lock style: actually let's lock blk1 (Event 2) and add another Tier 1 block (Event 3),
    // PLUS also assert blk2 when touched via HTTP or Apply!
    let canary_lock = "TOP_SECRET_TIER2_CANARY_M5P1_LOCKED_112233";
    let blk1_parsed = BlockId::parse(&blk1_id).unwrap();
    let op_lock = OpId::from_ulid(Ulid::from_parts(1_795_600_000_200, [11u8; 10]));
    let key_lock = KeyId::from_ulid(Ulid::from_parts(1_795_600_000_201, [12u8; 10]));
    let bdek_lock = [0x66u8; 32];
    let mnb1_lock = encrypt_mnb1(
        blk1_parsed.as_bytes(),
        op_lock,
        key_lock,
        &bdek_lock,
        canary_lock,
        [13u8; 24],
    )
    .unwrap();
    let mnw1_lock = unlocked
        .wrap_bdek(key_lock, blk1_parsed, &bdek_lock, [14u8; 24])
        .unwrap();
    let mnb1_lock_b64 = b64.encode(&mnb1_lock);
    let mnw1_lock_b64 = b64.encode(&mnw1_lock);

    {
        let dir_lock = dir.clone();
        let id_c = blk1_id.clone();
        let head_c = blk1_op.clone();
        let op_s = op_lock.to_string();
        let key_s = key_lock.to_string();
        let mnb_s = mnb1_lock_b64.clone();
        let mnw_s = mnw1_lock_b64.clone();
        let resp = tokio::task::spawn_blocking(move || {
            try_send_ipc(
                &dir_lock,
                &LocalIpcRequest::Apply {
                    meta: ApplyMeta {
                        actor: "human".into(),
                        idempotency_key: None,
                        allow_empty: true,
                        force: false,
                    },
                    request: ApplyRequest::LockBlockTier2 {
                        id: id_c,
                        op_id: op_s,
                        key_id: key_s,
                        mnb1_b64: mnb_s,
                        mnw1_b64: mnw_s,
                        expected_heads: vec![head_c],
                        public_hint: Some("sensitive hint".into()),
                    },
                },
                Duration::from_secs(5),
            )
        })
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        assert!(resp.ok, "LockBlockTier2 failed: {:?}", resp.error);
    }

    // Event 3: Move/touch the locked blk2 via LocalIpc MoveBlock (`SET_META`) to verify metadata updates on locked blocks stay redacted too!
    {
        let dir_mv = dir.clone();
        let blk2_s = blk2_id.to_string();
        let resp = tokio::task::spawn_blocking(move || {
            try_send_ipc(
                &dir_mv,
                &LocalIpcRequest::Apply {
                    meta: ApplyMeta {
                        actor: "agent:organizer".into(),
                        idempotency_key: None,
                        allow_empty: false,
                        force: false,
                    },
                    request: ApplyRequest::MoveBlock {
                        id: blk2_s,
                        to_buf: None,
                        after_id: None,
                        before_id: None,
                        lang: Some("yaml".into()),
                    },
                },
                Duration::from_secs(5),
            )
        })
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        assert!(resp.ok);
    }

    let (exit_code, stdout, stderr) =
        tokio::task::spawn_blocking(move || wait_child_bounded(watcher, Duration::from_secs(10)))
            .await
            .unwrap();
    assert_eq!(exit_code, 0, "stderr={stderr}");
    wait_for_subscribers(&daemon, 0).await;

    // SECURITY HARD INVARIANT: zero plaintext canary, zero ciphertext, zero key_id, zero public_hint!
    for forbidden in [
        canary_new,
        canary_lock,
        &mnb1_2_b64,
        &mnw1_2_b64,
        &mnb1_lock_b64,
        &mnw1_lock_b64,
        &key2_id.to_string(),
        &key_lock.to_string(),
        "private hint",
        "sensitive hint",
        "mnb1",
        "mnw1",
    ] {
        assert!(
            !stdout.contains(forbidden) && !stderr.contains(forbidden),
            "SECURITY LEAK: watch output contained '{forbidden}'!\nstdout:\n{stdout}"
        );
    }

    let lines: Vec<Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid NDJSON line"))
        .collect();
    assert_eq!(lines.len(), 3);

    // Check Event 1 (unlocked Tier 1)
    assert_eq!(lines[0]["event"], "block.saved");
    assert_eq!(lines[0]["actor"], "plugin:calc-inline");
    assert_eq!(lines[0]["payload"]["block_id"], blk1_id);
    assert_eq!(lines[0]["payload"]["buffer_id"], scratch_id);
    assert_eq!(lines[0]["payload"]["lang"], "markdown");
    assert_eq!(lines[0]["payload"]["is_locked"], false);
    assert_eq!(lines[0]["payload"]["op_id"], blk1_op);
    assert_eq!(lines[0]["payload"]["content"], "tier1 visible note 你好 🚀");

    // Check Event 2 (blk1 locked into Tier 2)
    assert_eq!(lines[1]["event"], "block.saved");
    assert_eq!(lines[1]["actor"], "human");
    assert_eq!(lines[1]["payload"]["block_id"], blk1_id);
    assert_eq!(lines[1]["payload"]["buffer_id"], scratch_id);
    assert_eq!(lines[1]["payload"]["is_locked"], true);
    assert_eq!(lines[1]["payload"]["op_id"], op_lock.to_string());
    assert!(lines[1]["payload"]["content"].is_null());

    // Check Event 3 (locked blk2 metadata update)
    assert_eq!(lines[2]["event"], "block.saved");
    assert_eq!(lines[2]["actor"], "agent:organizer");
    assert_eq!(lines[2]["payload"]["block_id"], blk2_id.to_string());
    assert_eq!(lines[2]["payload"]["lang"], "yaml");
    assert_eq!(lines[2]["payload"]["is_locked"], true);
    assert_eq!(lines[2]["payload"]["op_id"], op2_id.to_string());
    assert!(lines[2]["payload"]["content"].is_null());

    daemon.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watch_buffer_filter_clip_events_and_clean_abrupt_disconnect() {
    let dir = temp_dir("buf_clip_disconnect");
    let daemon = start_hermetic_daemon(&dir).await;

    // Create a second buffer "work"
    let dir_buf = dir.clone();
    let create_buf = tokio::task::spawn_blocking(move || {
        Command::new(bin_path())
            .arg("--data-dir")
            .arg(&dir_buf)
            .args(["buf", "create", "work", "--json"])
            .stdin(Stdio::null())
            .output()
            .expect("create buffer work")
    })
    .await
    .unwrap();
    assert_eq!(create_buf.status.code(), Some(0));
    let buf_json: Value = serde_json::from_slice(&create_buf.stdout).unwrap();
    let work_buf_id = buf_json["data"]["id"].as_str().unwrap().to_string();

    // Watcher A: filtered to `--buf work` (by name), no `--clip`, stops after 1 event
    let watcher_work_name = spawn_watch_child(&dir, &["--buf", "work", "--jsonl", "--max-events", "1"]);
    // Watcher B: filtered to `--buf <work_ulid>` (by ULID), no `--clip`, stops after 1 event
    let watcher_work_id = spawn_watch_child(&dir, &["--buf", &work_buf_id, "--jsonl", "--max-events", "1"]);
    // Watcher C: unfiltered buffers + `--clip`, stops after 4 events (scratch block + clip.received + clip.ephemeral + work block)
    let watcher_all_clip = spawn_watch_child(&dir, &["--clip", "--jsonl", "--max-events", "4"]);

    wait_for_subscribers(&daemon, 3).await;

    // 1. Add block to "scratch" -> only Watcher C sees it
    let dir_s = dir.clone();
    tokio::task::spawn_blocking(move || {
        let out = Command::new(bin_path())
            .arg("--data-dir")
            .arg(&dir_s)
            .args(["add", "scratch item", "--buf", "scratch", "--json"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
    })
    .await
    .unwrap();

    // 2. Seed local ClipKey, insert a local clip item + trigger `ClipPoke`, AND inject a live `clip.ephemeral` frame
    let (clip_kid, clip_key) = {
        let mut store = daemon.state.store.lock().unwrap();
        let (kid, key, blob) = store.generate_wrapped_clip_key(1_795_600_001_000).unwrap();
        store
            .upsert_clip_key_material(1, &blob, 1_795_600_001_000)
            .unwrap();
        let clip_row = mynote_store::ClipItemRow {
            clip_id: "01JDF9Z0000000000000000001".to_string(),
            clip_kid: kid.to_string(),
            device_id: store.device_id().as_str().to_string(),
            kind: "text".to_string(),
            mime: "text/plain".to_string(),
            source_mode: "explicit".to_string(),
            created_at_ms: 1_795_600_001_100,
            expires_at_ms: 1_795_600_999_000,
            text_preview: Some("synced clipboard snippet".to_string()),
            has_blob: false,
            blob_bytes: None,
            blob_sha256: None,
            width: None,
            height: None,
            thumb_mime: None,
            thumb_blob: None,
            local_blob_path: None,
        };
        store.upsert_clip_item(&clip_row).unwrap();
        (kid, key)
    };
    {
        let dir_cp = dir.clone();
        tokio::task::spawn_blocking(move || {
            try_send_ipc(
                &dir_cp,
                &LocalIpcRequest::ClipPoke {
                    clip_id: Some("01JDF9Z0000000000000000001".into()),
                    cleared: false,
                    actor: Some("plugin:clip-helper".into()),
                },
                Duration::from_secs(5),
            )
            .unwrap()
            .unwrap();
        })
        .await
        .unwrap();
    }

    // 3. Inject an incoming remote `clip.ephemeral` frame
    let peer_dev = DeviceId::parse("dev_peerdesktop00001").unwrap();
    let eph_id = ClipId::parse("01JDF9Z0000000000000000002").unwrap();
    let eph_meta = ClipMetaV1 {
        v: 1,
        kind: ClipKind::Text,
        mime: "text/plain".to_string(),
        source_mode: ClipSourceMode::Explicit,
        created_at_ms: 1_795_600_001_200,
        text: Some("one-time otp 654321".to_string()),
        blob: None,
    };
    let eph_env = encrypt_mnc1_meta(
        clip_kid, &clip_key, eph_id, &peer_dev, &eph_meta, true, [21u8; 24],
    )
    .unwrap();
    let eph_b64 = base64::engine::general_purpose::STANDARD.encode(&eph_env);
    let delivered = daemon
        .state
        .handle_cloud_clip_ephemeral(
            &eph_id.to_string(),
            &clip_kid.to_string(),
            peer_dev.as_str(),
            &eph_b64,
        )
        .await
        .unwrap();
    assert!(delivered);

    // Watcher A and Watcher B must STILL be subscribed because scratch + clips do not match `--buf work` without `--clip`!
    assert_eq!(daemon.state.ipc_subscriber_count(), 3);

    // 4. Add block to "work" -> completes Watcher A, Watcher B, and Watcher C!
    let dir_w = dir.clone();
    tokio::task::spawn_blocking(move || {
        let out = Command::new(bin_path())
            .arg("--data-dir")
            .arg(&dir_w)
            .args(["add", "work target item", "--buf", "work", "--json"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
    })
    .await
    .unwrap();

    let (code_a, out_a, _) =
        tokio::task::spawn_blocking(move || wait_child_bounded(watcher_work_name, Duration::from_secs(10)))
            .await
            .unwrap();
    let (code_b, out_b, _) =
        tokio::task::spawn_blocking(move || wait_child_bounded(watcher_work_id, Duration::from_secs(10)))
            .await
            .unwrap();
    let (code_c, out_c, _) =
        tokio::task::spawn_blocking(move || wait_child_bounded(watcher_all_clip, Duration::from_secs(10)))
            .await
            .unwrap();

    assert_eq!(code_a, 0);
    assert_eq!(code_b, 0);
    assert_eq!(code_c, 0);
    wait_for_subscribers(&daemon, 0).await;

    let ev_a: Value = serde_json::from_str(out_a.trim()).unwrap();
    let ev_b: Value = serde_json::from_str(out_b.trim()).unwrap();
    assert_eq!(ev_a["event"], "block.saved");
    assert_eq!(ev_a["payload"]["buffer_id"], work_buf_id);
    assert_eq!(ev_a["payload"]["content"], "work target item");
    assert_eq!(ev_a, ev_b);

    let evs_c: Vec<Value> = out_c.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(evs_c.len(), 4);
    assert_eq!(evs_c[0]["event"], "block.saved");
    assert_eq!(evs_c[0]["payload"]["content"], "scratch item");
    assert_eq!(evs_c[1]["event"], "clip.received");
    assert_eq!(evs_c[1]["actor"], "plugin:clip-helper");
    assert_eq!(evs_c[1]["payload"]["clip_id"], "01JDF9Z0000000000000000001");
    assert_eq!(evs_c[1]["payload"]["text_preview"], "synced clipboard snippet");
    assert_eq!(evs_c[2]["event"], "clip.ephemeral");
    assert_eq!(evs_c[2]["actor"], "device:dev_peerdesktop00001");
    assert_eq!(evs_c[2]["payload"]["text"], "one-time otp 654321");
    assert_eq!(evs_c[3]["event"], "block.saved");
    assert_eq!(evs_c[3]["payload"]["buffer_id"], work_buf_id);

    // 5. Abrupt disconnect test (without --max-events): kill live watcher after reading 1 line,
    //    verify daemon drops subscriber cleanly and remains responsive!
    let mut unbounded = spawn_watch_child(&dir, &["--jsonl"]);
    wait_for_subscribers(&daemon, 1).await;

    let dir_live = dir.clone();
    tokio::task::spawn_blocking(move || {
        let out = Command::new(bin_path())
            .arg("--data-dir")
            .arg(&dir_live)
            .args(["add", "live before kill", "--buf", "scratch", "--json"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
    })
    .await
    .unwrap();

    let first_line = {
        let out_pipe = unbounded.stdout.take().unwrap();
        tokio::task::spawn_blocking(move || {
            let mut reader = BufReader::new(out_pipe);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            line
        })
        .await
        .unwrap()
    };
    let live_ev: Value = serde_json::from_str(first_line.trim()).unwrap();
    assert_eq!(live_ev["payload"]["content"], "live before kill");

    let _ = unbounded.kill();
    let _ = unbounded.wait();
    if let Some(mut err_p) = unbounded.stderr.take() {
        let mut sink = Vec::new();
        let _ = err_p.read_to_end(&mut sink);
    }

    // Daemon must detect EOF on Unix UDS / Windows Named Pipe and drop the subscriber immediately
    wait_for_subscribers(&daemon, 0).await;

    let dir_ping = dir.clone();
    let ping = tokio::task::spawn_blocking(move || {
        try_send_ipc(&dir_ping, &LocalIpcRequest::Ping, Duration::from_secs(5))
    })
    .await
    .unwrap()
    .unwrap()
    .expect("daemon still healthy after abrupt subscriber disconnect");
    assert!(ping.ok);

    daemon.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
