use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Entity, TestAppContext, px, size};

use mynote_desktop::daemon_workbench::DaemonWorkbenchView;
use mynote_desktop::local_ipc_client::{self, IpcError};
use mynote_desktop::protocol::{
    BlockDto, BlockVersionDto, BootstrapResponse, BufferDto, CreateBlockRequest, LocalWsFrame,
    PatchBlockRequest, ResolveBlockRequest, SessionCookie, SyncStatusDto, ValidatedTicketUrl,
    extract_session_cookie,
};
use mynote_desktop::sync_engine::{ConflictState, ConnectionGen, ExitGuard, SyncEffect, SyncEngine};
use mynote_desktop::transport::{LocalDaemonClient, TransportError};

fn sample_block(id: &str, buf: &str, heads: &[&str], content: &str, has_conflict: bool) -> BlockDto {
    let versions = heads
        .iter()
        .enumerate()
        .map(|(i, op)| BlockVersionDto {
            op_id: (*op).to_string(),
            hlc: format!("000000000000{i}-0000-dev1"),
            device_id: "dev1".to_string(),
            actor: "human".to_string(),
            is_display: i == 0,
            is_locked: false,
            key_id: None,
            content: Some(content.to_string()),
            mnb1_b64: None,
            mnw1_b64: None,
        })
        .collect();
    BlockDto {
        id: id.to_string(),
        buffer_id: buf.to_string(),
        buffer_name: Some("Inbox".to_string()),
        position: "a0".to_string(),
        lang: "markdown".to_string(),
        is_locked: false,
        has_unlocked_concurrent_version: false,
        public_hint: None,
        head_op_ids: heads.iter().map(|s| (*s).to_string()).collect(),
        display_op_id: heads.first().map(|s| (*s).to_string()),
        has_conflict,
        content: Some(content.to_string()),
        versions,
        updated_at_ms: 1_700_000_000_000,
    }
}

fn sample_bootstrap(blocks: Vec<BlockDto>) -> BootstrapResponse {
    BootstrapResponse {
        buffers: vec![BufferDto {
            id: "buf-1".to_string(),
            name: "Inbox".to_string(),
            position: "a0".to_string(),
            updated_at_ms: 1_700_000_000_000,
            block_count: Some(blocks.len()),
        }],
        initial_buffer_id: Some("buf-1".to_string()),
        blocks,
        sync_status: SyncStatusDto {
            sync_state: "synced".to_string(),
            last_seq: 10,
            ..Default::default()
        },
        vault_header: None,
        recovery_pk_b64: None,
        blocked_tier2_ops: Vec::new(),
        trash_count: 0,
        device_id: "dev-gpui".to_string(),
        daemon_version: Some("0.6.8".to_string()),
        device_revoked_at_ms: None,
        latest_client_version: None,
        min_client_version: None,
        update_available: false,
        upgrade_required: false,
    }
}

#[test]
fn sec05_ticket_validation_and_secret_redaction_enforce_strict_localhost_contract() {
    let ok =
        ValidatedTicketUrl::parse("http://localhost:43120/v1/local/auth/exchange?ticket=secret-token-xyz")
            .expect("valid localhost ticket URL");
    assert_eq!(ok.port(), 43120);
    assert_eq!(ok.host_header(), "localhost:43120");
    assert_eq!(ok.origin_header(), "http://localhost:43120");

    // Secrets must NEVER appear in Debug or Display output.
    let dbg = format!("{ok:?}");
    let disp = format!("{ok}");
    assert!(!dbg.contains("secret-token-xyz"));
    assert!(!disp.contains("secret-token-xyz"));

    let cookie = extract_session_cookie([
        "mynote_local_session=super-secret-cookie-999; HttpOnly; SameSite=Strict; Path=/",
    ])
    .expect("extracts session cookie");
    assert!(!format!("{cookie:?}").contains("super-secret-cookie-999"));
    assert!(!format!("{cookie}").contains("super-secret-cookie-999"));

    // Forbidden hosts, schemes, paths, and missing tickets must all be rejected.
    for bad in [
        "http://127.0.0.1:43120/v1/local/auth/exchange?ticket=abc",
        "http://[::1]:43120/v1/local/auth/exchange?ticket=abc",
        "https://localhost:43120/v1/local/auth/exchange?ticket=abc",
        "http://localhost:43120/v1/local/bootstrap?ticket=abc",
        "http://localhost:43120/v1/local/auth/exchange",
        "http://evil.localhost:43120/v1/local/auth/exchange?ticket=abc",
        "http://user:pass@localhost:43120/v1/local/auth/exchange?ticket=abc",
    ] {
        assert!(
            ValidatedTicketUrl::parse(bad).is_err(),
            "expected ticket URL to be rejected: {bad}"
        );
    }
}

/// Mandatory reproducible test (`.ael/system.k` `decision.d14_gpui_desktop_two_process_isolation_and_parallel_rollout`):
/// Type A -> dispatch save -> continue typing B -> interleave WS `blocks_changed(A)` and HTTP
/// response in BOTH orders -> UI always keeps AB, next save carries A's confirmed `head_op_ids`;
/// concurrent remote write C keeps BOTH AB and C retrievable without silent overwrite.
#[test]
fn mandatory_out_of_order_save_and_ws_interleaving_keeps_ab_and_surfaces_concurrent_c() {
    // --- Order 1: WS blocks_changed(A) arrives BEFORE HTTP save response(A) ---
    {
        let mut engine = SyncEngine::new();
        let conn_gen = engine.generation();
        engine
            .apply_bootstrap(
                conn_gen,
                sample_bootstrap(vec![sample_block("blk-1", "buf-1", &["op-0"], "", false)]),
            )
            .unwrap();

        // User types A and dispatches save.
        assert!(engine.on_local_edit("blk-1", "A".to_string()));
        let save_a = engine.take_next_save("blk-1").expect("save A dispatched");
        assert_eq!(save_a.content, "A");
        assert_eq!(save_a.expected_heads, vec!["op-0".to_string()]);

        // User keeps typing B while A is still in-flight (at most 1 in-flight per block).
        assert!(engine.on_local_edit("blk-1", "AB".to_string()));
        assert!(engine.take_next_save("blk-1").is_none());

        // WS blocks_changed(A) arrives BEFORE HTTP response(A).
        let a_dto = sample_block("blk-1", "buf-1", &["op-A"], "A", false);
        let ws_effects = engine.on_ws_frame(
            conn_gen,
            LocalWsFrame::BlocksChanged {
                upserted: vec![a_dto.clone()],
                deleted_ids: vec![],
            },
        );
        // MUST NOT misclassify our own write as a remote conflict, MUST keep draft "AB"!
        assert!(
            ws_effects.is_empty(),
            "own WS echo before HTTP reply must not trigger conflict/overwrite: {ws_effects:?}"
        );
        let entry = engine.block("blk-1").unwrap();
        assert_eq!(entry.draft_text, "AB");
        assert!(entry.conflict.is_none());
        assert!(entry.in_flight.as_ref().unwrap().ws_observed_before_http);

        // Now HTTP response(A) arrives -> acknowledges A only, keeps draft "AB", signals ReadyToSave.
        let ok_effects = engine.on_save_ok(conn_gen, save_a.request_id, a_dto);
        assert_eq!(
            ok_effects,
            vec![SyncEffect::ReadyToSave {
                block_id: "blk-1".to_string()
            }]
        );
        assert_eq!(engine.block("blk-1").unwrap().draft_text, "AB");

        // Next save dispatches "AB" with A's confirmed head ["op-A"].
        let save_ab = engine.take_next_save("blk-1").expect("follow-up save AB");
        assert_eq!(save_ab.content, "AB");
        assert_eq!(save_ab.expected_heads, vec!["op-A".to_string()]);
    }

    // --- Order 2: HTTP response(A) arrives BEFORE WS blocks_changed(A), then concurrent remote C ---
    {
        let mut engine = SyncEngine::new();
        let conn_gen = engine.generation();
        engine
            .apply_bootstrap(
                conn_gen,
                sample_bootstrap(vec![sample_block("blk-1", "buf-1", &["op-0"], "", false)]),
            )
            .unwrap();

        engine.on_local_edit("blk-1", "A".to_string());
        let save_a = engine.take_next_save("blk-1").unwrap();
        engine.on_local_edit("blk-1", "AB".to_string());

        let a_dto = sample_block("blk-1", "buf-1", &["op-A"], "A", false);
        let ok_effects = engine.on_save_ok(conn_gen, save_a.request_id, a_dto.clone());
        assert_eq!(
            ok_effects,
            vec![SyncEffect::ReadyToSave {
                block_id: "blk-1".to_string()
            }]
        );
        assert_eq!(engine.block("blk-1").unwrap().draft_text, "AB");

        // Delayed WS echo of A arrives after HTTP reply: head_op_ids already equals ["op-A"],
        // so it must NOT trigger a false conflict on our dirty draft "AB".
        let late_ws = engine.on_ws_frame(
            conn_gen,
            LocalWsFrame::BlocksChanged {
                upserted: vec![a_dto],
                deleted_ids: vec![],
            },
        );
        assert!(late_ws.is_empty());
        assert!(engine.block("blk-1").unwrap().conflict.is_none());

        // Dispatch AB on top of ["op-A"], while remote peer writes C -> Daemon returns HEAD_MISMATCH.
        let save_ab = engine.take_next_save("blk-1").unwrap();
        assert_eq!(save_ab.expected_heads, vec!["op-A".to_string()]);

        let remote_c = sample_block("blk-1", "buf-1", &["op-C"], "C", false);
        let mismatch_effects = engine.on_save_head_mismatch(conn_gen, save_ab.request_id, remote_c);
        assert_eq!(
            mismatch_effects,
            vec![SyncEffect::ConflictDetected {
                block_id: "blk-1".to_string()
            }]
        );
        let entry = engine.block("blk-1").unwrap();
        // Both local draft "AB" and remote "C" are preserved intact and retrievable!
        assert_eq!(entry.draft_text, "AB");
        assert_eq!(
            entry.conflict,
            Some(ConflictState::SingleLeafStale {
                remote_heads: vec!["op-C".to_string()],
                remote_content: "C".to_string(),
            })
        );
        // Auto-save is paused until user confirms.
        assert!(engine.take_next_save("blk-1").is_none());

        // Multi-leaf causal fork MUST refuse single-leaf overwrite and require `/resolve`.
        let fork_dto = sample_block("blk-1", "buf-1", &["op-A", "op-C"], "C", true);
        engine.on_save_head_mismatch(conn_gen, save_ab.request_id, fork_dto);
        assert!(matches!(
            engine.block("blk-1").unwrap().conflict,
            Some(ConflictState::MultiLeafFork { .. })
        ));
        assert!(engine.confirm_single_leaf_overwrite("blk-1").is_err());

        // Explicit `/resolve` settles both branches cleanly.
        let resolved_dto = sample_block("blk-1", "buf-1", &["op-R"], "AB\n---\nC", false);
        let res_effects = engine.on_resolve_ok(conn_gen, resolved_dto);
        assert_eq!(
            res_effects,
            vec![SyncEffect::UpdateCleanEditor {
                block_id: "blk-1".to_string(),
                content: "AB\n---\nC".to_string(),
            }]
        );
        assert!(engine.block("blk-1").unwrap().conflict.is_none());
        assert!(!engine.block("blk-1").unwrap().is_dirty());
    }
}

#[test]
fn stale_generation_and_buffer_responses_are_discarded_and_disconnect_preserves_drafts() {
    let mut engine = SyncEngine::new();
    let gen1 = engine.generation();
    engine
        .apply_bootstrap(
            gen1,
            sample_bootstrap(vec![sample_block("blk-1", "buf-1", &["op-1"], "v1", false)]),
        )
        .unwrap();

    // Begin switching to buf-2, then verify stale response for buf-1 or older req_seq is dropped.
    let (g_req, seq_old) = engine.begin_buffer_load("buf-2".to_string());
    let (_, seq_new) = engine.begin_buffer_load("buf-2".to_string());
    assert!(
        engine
            .apply_buffer_blocks(g_req, "buf-2", seq_old, vec![])
            .is_err()
    );
    assert!(
        engine
            .apply_buffer_blocks(g_req, "buf-1", seq_new, vec![])
            .is_err()
    );
    assert!(
        engine
            .apply_buffer_blocks(ConnectionGen(gen1.0 + 99), "buf-2", seq_new, vec![])
            .is_err()
    );

    // Switch back to buf-1 with unsaved draft, then simulate Daemon disconnect & reconnect.
    let (g_back, seq_back) = engine.begin_buffer_load("buf-1".to_string());
    engine
        .apply_buffer_blocks(
            g_back,
            "buf-1",
            seq_back,
            vec![sample_block("blk-1", "buf-1", &["op-1"], "v1", false)],
        )
        .unwrap();

    engine.on_local_edit("blk-1", "local-draft-offline".to_string());
    let in_flight = engine.take_next_save("blk-1").unwrap();
    assert_eq!(engine.exit_guard(), ExitGuard::PendingInFlight { count: 1 });

    // Local Daemon disconnects: draft stays intact, exit guard blocks silent close.
    engine.on_daemon_disconnected();
    assert!(!engine.daemon_connected());
    assert_eq!(engine.block("blk-1").unwrap().draft_text, "local-draft-offline");
    assert_eq!(
        engine.exit_guard(),
        ExitGuard::UnsavedDrafts {
            block_ids: vec!["blk-1".to_string()]
        }
    );
    // Late HTTP response from dead generation is ignored.
    assert!(
        engine
            .on_save_ok(
                gen1,
                in_flight.request_id,
                sample_block("blk-1", "buf-1", &["op-2"], "local-draft-offline", false)
            )
            .is_empty()
    );

    // Reconnect bumps generation and asks for snapshot reconciliation.
    let (gen2, reconnect_effects) = engine.on_daemon_reconnected();
    assert!(gen2 > gen1);
    assert_eq!(
        reconnect_effects,
        vec![SyncEffect::RefreshActiveBuffer {
            buffer_id: "buf-1".to_string()
        }]
    );

    // Suppose the interrupted save actually persisted before disconnect: snapshot reconciles cleanly!
    let (_, reconcile_seq) = engine.begin_buffer_load("buf-1".to_string());
    engine
        .apply_buffer_blocks(
            gen2,
            "buf-1",
            reconcile_seq,
            vec![sample_block(
                "blk-1",
                "buf-1",
                &["op-2"],
                "local-draft-offline",
                false,
            )],
        )
        .unwrap();
    assert!(!engine.block("blk-1").unwrap().is_dirty());
    assert_eq!(engine.exit_guard(), ExitGuard::Clean);

    // 426 upgrade_required and 401 device_revoked WS frames surface explicit banners.
    let upgrade_fx = engine.on_ws_frame(
        gen2,
        LocalWsFrame::SyncStatus {
            state: "upgrade_required".to_string(),
            last_seq: 11,
            pending_ops: Some(2),
            latest_client_version: Some("0.7.0".to_string()),
            min_client_version: Some("0.7.0".to_string()),
            update_available: Some(true),
            upgrade_required: Some(true),
        },
    );
    assert!(engine.upgrade_required());
    assert!(
        upgrade_fx
            .iter()
            .any(|e| matches!(e, SyncEffect::AlertBanner { code, .. } if code == "CLIENT_UPGRADE_REQUIRED"))
    );

    let revoked_fx = engine.on_ws_frame(
        gen2,
        LocalWsFrame::SyncStatus {
            state: "device_revoked".to_string(),
            last_seq: 11,
            pending_ops: Some(0),
            latest_client_version: None,
            min_client_version: None,
            update_available: None,
            upgrade_required: None,
        },
    );
    assert!(engine.device_revoked());
    assert!(
        revoked_fx
            .iter()
            .any(|e| matches!(e, SyncEffect::AlertBanner { code, .. } if code == "DEVICE_REVOKED"))
    );
}

// ---------- Live Isolated Daemon End-to-End Verification ----------

struct TempDaemon {
    data_dir: PathBuf,
    child: Child,
    remove_on_drop: bool,
}

impl TempDaemon {
    fn start_at(bin: &Path, data_dir: PathBuf) -> Self {
        std::fs::create_dir_all(&data_dir).expect("create isolated temp data dir");

        let child = Command::new(bin)
            .args(["daemon", "--port", "0", "--no-cloud-sync"])
            .env("MYNOTE_DATA_DIR", &data_dir)
            .env("MYNOTE_KEYCHAIN", "file")
            .env("MYNOTE_DISABLE_CLIP_WATCH", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn isolated mynote daemon");

        // Fresh macOS data dirs run `tmutil addexclusion` (~11s); subsequent starts are <0.3s.
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            if local_ipc_client::ping(&data_dir).is_ok() {
                break;
            }
            if Instant::now() >= deadline {
                panic!(
                    "isolated mynote daemon failed to start within 25s at {}",
                    data_dir.display()
                );
            }
            std::thread::sleep(Duration::from_millis(80));
        }

        Self {
            data_dir,
            child,
            remove_on_drop: true,
        }
    }

    fn start(bin: &Path, label: &str) -> Self {
        let unique = format!(
            "mn-gpui-stageb-{}-{}-{}",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let tmp_root = if cfg!(windows) {
            std::env::temp_dir()
        } else {
            PathBuf::from("/tmp")
        };
        Self::start_at(bin, tmp_root.join(unique))
    }

    fn stop_keeping_data(mut self) -> PathBuf {
        self.remove_on_drop = false;
        let _ = self.child.kill();
        let _ = self.child.wait();
        let sock = local_ipc_client::socket_path_for(&self.data_dir);
        let _ = std::fs::remove_file(sock);
        self.data_dir.clone()
    }
}

impl Drop for TempDaemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if self.remove_on_drop {
            let _ = std::fs::remove_dir_all(&self.data_dir);
        }
    }
}

fn find_mynote_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent()?.parent()?;
    let exe = format!("mynote{}", std::env::consts::EXE_SUFFIX);
    for profile in ["debug", "release"] {
        let candidate = repo_root.join("target").join(profile).join(&exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[test]
fn offline_daemon_returns_startup_guidance_and_never_creates_database() {
    let tmp_root = if cfg!(windows) {
        std::env::temp_dir()
    } else {
        PathBuf::from("/tmp")
    };
    let empty_dir = tmp_root.join(format!("mn-gpui-no-daemon-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&empty_dir);
    std::fs::create_dir_all(&empty_dir).unwrap();

    let err = local_ipc_client::ping(&empty_dir).expect_err("no daemon running");
    match err {
        IpcError::DaemonUnavailable { guidance, .. } => {
            assert!(guidance.contains("mynote daemon"));
        }
        other => panic!("expected DaemonUnavailable, got {other:?}"),
    }
    // Must NEVER auto-initialize a database inside `empty_dir`.
    assert!(
        std::fs::read_dir(&empty_dir).unwrap().next().is_none(),
        "client must never create files in an offline data dir"
    );
    let _ = std::fs::remove_dir_all(&empty_dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_isolated_daemon_sec05_handshake_ws_delta_and_concurrent_conflict_resolution() {
    let Some(mynote_bin) = find_mynote_binary() else {
        panic!("expected built mynote binary at target/debug/mynote or target/release/mynote");
    };

    let daemon = TempDaemon::start(&mynote_bin, "e2e");
    let gpui_client = LocalDaemonClient::new(&daemon.data_dir).unwrap();
    let web_peer = LocalDaemonClient::new(&daemon.data_dir).unwrap();

    // 1. Both independent clients authenticate via IPC Ping/OpenTicket -> HTTP 303 Set-Cookie.
    let port = gpui_client.authenticate().await.expect("GPUI SEC-05 auth");
    let peer_port = web_peer.authenticate().await.expect("Web peer SEC-05 auth");
    assert_eq!(port, peer_port);

    // 2. SEC-05 negative proofs directly against the live Daemon:
    //    (a) Host: 127.0.0.1:<port> rejected with 403
    //    (b) Non-GET without Origin rejected with 403
    //    (c) Missing cookie rejected with 401
    let raw_http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap();
    let bad_host = raw_http
        .get(format!("http://127.0.0.1:{port}/v1/local/bootstrap"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_host.status().as_u16(), 403);

    let no_cookie = raw_http
        .get(format!("http://localhost:{port}/v1/local/bootstrap"))
        .header(reqwest::header::HOST, format!("localhost:{port}"))
        .send()
        .await
        .unwrap();
    assert_eq!(no_cookie.status().as_u16(), 401);

    let no_origin_post = raw_http
        .post(format!("http://localhost:{port}/v1/local/buffers"))
        .header(reqwest::header::HOST, format!("localhost:{port}"))
        .json(&serde_json::json!({"name": "bad"}))
        .send()
        .await
        .unwrap();
    assert_eq!(no_origin_post.status().as_u16(), 403);

    // 3. Session 401 auto re-auth via IPC ticket exchange.
    gpui_client.invalidate_session_for_test(Some(SessionCookie::new("expired-tok".to_string())));
    let boot = gpui_client
        .bootstrap()
        .await
        .expect("401 auto re-auth + bootstrap");
    assert!(!boot.buffers.is_empty());

    let mut engine = SyncEngine::new();
    let conn_gen = engine.generation();
    engine.apply_bootstrap(conn_gen, boot).unwrap();
    let active_buf = engine.active_buffer_id().unwrap().to_string();
    let initial_refetches = engine.full_refetch_count();

    // 4. Open live `/v1/local/ws` stream with strict Host + Origin + Cookie headers.
    let mut ws = gpui_client.connect_ws().await.expect("connect /v1/local/ws");

    // 5. Create a fresh block through GPUI client and consume its WS delta frame.
    let created = gpui_client
        .create_block(&CreateBlockRequest::tier1(
            active_buf.clone(),
            "markdown".to_string(),
            "初始内容".to_string(),
        ))
        .await
        .expect("create block");

    let mut saw_created_delta = false;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if let Ok(Some(Ok(frame))) = tokio::time::timeout(
            Duration::from_millis(400),
            LocalDaemonClient::next_ws_frame(&mut ws),
        )
        .await
        {
            engine.on_ws_frame(conn_gen, frame);
            if engine.block(&created.id).is_some() {
                saw_created_delta = true;
                break;
            }
        }
    }
    assert!(
        saw_created_delta,
        "expected live WS blocks_changed delta for created block"
    );
    // In-place WS delta merge MUST NOT trigger any full-list refetch.
    assert_eq!(engine.full_refetch_count(), initial_refetches);
    assert!(engine.ws_delta_merges() >= 1);

    // 6. Dual-client concurrent edit:
    //    - GPUI starts editing local draft -> "GPUI 草稿 AB" (still based on initial heads)
    //    - Meanwhile Web peer saves "Web 远端写入 C" on top of initial heads
    let initial_heads = engine.block(&created.id).unwrap().confirmed.head_op_ids.clone();
    engine.on_local_edit(&created.id, "GPUI 草稿 AB".to_string());
    let gpui_dispatch = engine.take_next_save(&created.id).expect("GPUI save dispatch");
    assert_eq!(gpui_dispatch.expected_heads, initial_heads);

    let peer_updated = web_peer
        .patch_block(
            &created.id,
            &PatchBlockRequest {
                expected_heads: initial_heads,
                content: Some("Web 远端写入 C".to_string()),
                op_id: None,
                key_id: None,
                mnb1_b64: None,
                mnw1_b64: None,
                public_hint: None,
                lang: None,
                actor: Some("human".to_string()),
            },
        )
        .await
        .expect("Web peer concurrent save succeeds first");
    assert_eq!(peer_updated.content.as_deref(), Some("Web 远端写入 C"));

    // Now GPUI's stale PATCH hits live Daemon -> MUST return HEAD_MISMATCH!
    let patch_err = gpui_client
        .patch_block(
            &created.id,
            &PatchBlockRequest {
                expected_heads: gpui_dispatch.expected_heads.clone(),
                content: Some(gpui_dispatch.content.clone()),
                op_id: None,
                key_id: None,
                mnb1_b64: None,
                mnw1_b64: None,
                public_hint: None,
                lang: None,
                actor: Some("human".to_string()),
            },
        )
        .await
        .expect_err("stale PATCH must return HEAD_MISMATCH");
    assert!(
        matches!(patch_err, TransportError::HeadMismatch(_)),
        "expected TransportError::HeadMismatch, got {patch_err:?}"
    );

    // Re-read latest block state and surface side-by-side conflict without losing local draft AB.
    let latest_blocks = gpui_client.list_blocks(&active_buf).await.unwrap();
    let latest_blk = latest_blocks
        .into_iter()
        .find(|b| b.id == created.id)
        .expect("latest block exists");
    let fx = engine.on_save_head_mismatch(conn_gen, gpui_dispatch.request_id, latest_blk.clone());
    assert_eq!(
        fx,
        vec![SyncEffect::ConflictDetected {
            block_id: created.id.clone()
        }]
    );
    let conflict_entry = engine.block(&created.id).unwrap();
    assert_eq!(conflict_entry.draft_text, "GPUI 草稿 AB");
    assert_eq!(
        conflict_entry.conflict,
        Some(ConflictState::SingleLeafStale {
            remote_heads: peer_updated.head_op_ids.clone(),
            remote_content: "Web 远端写入 C".to_string(),
        })
    );

    // 7. Resolve via `/v1/local/blocks/:id/resolve` combining both edits -> verify persisted cleanly.
    let merged_text = "GPUI 草稿 AB\n---\nWeb 远端写入 C".to_string();
    let resolved = gpui_client
        .resolve_block(
            &created.id,
            &ResolveBlockRequest {
                expected_heads: latest_blk.head_op_ids.clone(),
                content: Some(merged_text.clone()),
                keep_op_id: None,
                op_id: None,
                key_id: None,
                mnb1_b64: None,
                mnw1_b64: None,
            },
        )
        .await
        .expect("/resolve merges cleanly");
    engine.on_resolve_ok(conn_gen, resolved);
    assert_eq!(engine.block(&created.id).unwrap().draft_text, merged_text);
    assert!(engine.block(&created.id).unwrap().conflict.is_none());
    assert_eq!(engine.exit_guard(), ExitGuard::Clean);

    // Confirm Web peer reads back the exact merged content from Daemon SQLite.
    let peer_final = web_peer
        .list_blocks(&active_buf)
        .await
        .unwrap()
        .into_iter()
        .find(|b| b.id == created.id)
        .unwrap();
    assert_eq!(peer_final.content.as_deref(), Some(merged_text.as_str()));

    // 8. Live Daemon disconnect -> edit kept in memory -> Daemon restarts -> reconnects, reconciles, and flushes draft.
    drop(ws);
    let persisted_dir = daemon.stop_keeping_data();
    engine.on_daemon_disconnected();
    engine.on_local_edit(&created.id, "断线期间保留的离线草稿".to_string());
    assert_eq!(
        engine.exit_guard(),
        ExitGuard::UnsavedDrafts {
            block_ids: vec![created.id.clone()]
        }
    );
    assert!(gpui_client.authenticate().await.is_err());

    let _restarted_daemon = TempDaemon::start_at(&mynote_bin, persisted_dir);
    let _new_port = gpui_client
        .authenticate()
        .await
        .expect("re-auth after Daemon restart");
    let (gen2, reconnect_fx) = engine.on_daemon_reconnected();
    assert!(
        reconnect_fx
            .iter()
            .any(|e| matches!(e, SyncEffect::RefreshActiveBuffer { buffer_id } if buffer_id == &active_buf))
    );
    let (_, reconcile_seq) = engine.begin_buffer_load(active_buf.clone());
    let fresh_blocks = gpui_client.list_blocks(&active_buf).await.unwrap();
    let reconcile_fx = engine
        .apply_buffer_blocks(gen2, &active_buf, reconcile_seq, fresh_blocks)
        .unwrap();
    assert!(
        reconcile_fx
            .iter()
            .any(|e| matches!(e, SyncEffect::ReadyToSave { block_id } if block_id == &created.id))
    );

    let post_reconnect_save = engine
        .take_next_save(&created.id)
        .expect("draft resumes save after reconnect verification");
    let flushed = gpui_client
        .patch_block(
            &created.id,
            &PatchBlockRequest {
                expected_heads: post_reconnect_save.expected_heads,
                content: Some(post_reconnect_save.content),
                op_id: None,
                key_id: None,
                mnb1_b64: None,
                mnw1_b64: None,
                public_hint: None,
                lang: None,
                actor: Some("human".to_string()),
            },
        )
        .await
        .expect("post-reconnect draft persists");
    engine.on_save_ok(gen2, post_reconnect_save.request_id, flushed);
    assert_eq!(engine.exit_guard(), ExitGuard::Clean);
    let verified = gpui_client
        .list_blocks(&active_buf)
        .await
        .unwrap()
        .into_iter()
        .find(|b| b.id == created.id)
        .unwrap();
    assert_eq!(verified.content.as_deref(), Some("断线期间保留的离线草稿"));
}

#[gpui_kit::test]
fn gpui_daemon_workbench_view_connects_edits_and_receives_live_ws_delta(cx: &mut TestAppContext) {
    let Some(mynote_bin) = find_mynote_binary() else {
        panic!("expected built mynote binary at target/debug/mynote or target/release/mynote");
    };
    let daemon = TempDaemon::start(&mynote_bin, "gui-e2e");

    // Pre-create one block via independent peer so the GPUI view mounts a real block immediately.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (peer, buf_id, blk_id) = rt.block_on(async {
        let peer = LocalDaemonClient::new(&daemon.data_dir).unwrap();
        peer.authenticate().await.unwrap();
        let boot = peer.bootstrap().await.unwrap();
        let buf_id = boot.buffers[0].id.clone();
        let created = peer
            .create_block(&CreateBlockRequest::tier1(
                buf_id.clone(),
                "markdown".to_string(),
                "初始".to_string(),
            ))
            .await
            .unwrap();
        (peer, buf_id, created.id)
    });

    cx.update(gpui_kit::init);
    let mut created_view: Option<Entity<DaemonWorkbenchView>> = None;
    let handle = cx.open_window(size(px(1120.), px(760.)), |window, cx| {
        let view = cx.new(|cx| DaemonWorkbenchView::new(daemon.data_dir.clone(), window, cx));
        created_view = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = created_view.expect("DaemonWorkbenchView created");

    // Pump background events until bootstrap finishes inside the live GPUI view.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let ready = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                window.render_frame(cx);
                view.read(cx).connected_port().is_some()
                    && view.read(cx).sync_engine().block(&blk_id).is_some()
            })
            .unwrap();
        if ready {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "DaemonWorkbenchView did not bootstrap in time"
        );
        std::thread::sleep(Duration::from_millis(40));
    }

    // Focus the block inside GPUI and type real input -> triggers PATCH save to live Daemon.
    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.focus_block(&blk_id, window, cx)
                .expect("focus live daemon block");
        });
        window.render_frame(cx);
        window.input(" + GPUI实时编辑", cx);
        window.render_frame(cx);
    })
    .unwrap();

    // Wait for the background save to finish and reflect cleanly in SyncEngine + Daemon SQLite.
    let save_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let clean = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                window.render_frame(cx);
                let eng = view.read(cx).sync_engine();
                eng.exit_guard() == ExitGuard::Clean
                    && eng
                        .block(&blk_id)
                        .and_then(|e| e.confirmed.content.as_deref())
                        .is_some_and(|c| c.contains("GPUI实时编辑"))
            })
            .unwrap();
        if clean {
            break;
        }
        assert!(
            Instant::now() < save_deadline,
            "GPUI edit did not persist to Daemon in time"
        );
        std::thread::sleep(Duration::from_millis(40));
    }

    // Now simulate Web peer creating a second block; GPUI view MUST receive it via live WS delta
    // without incrementing `full_refetch_count`.
    let refetches_before = cx
        .update_window(handle.into(), |_, _, cx| {
            view.read(cx).sync_engine().full_refetch_count()
        })
        .unwrap();
    let peer_blk_id = rt.block_on(async {
        peer.create_block(&CreateBlockRequest::tier1(
            buf_id.clone(),
            "markdown".to_string(),
            "Web 端实时推送块".to_string(),
        ))
        .await
        .unwrap()
        .id
    });

    let ws_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let got_delta = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                window.render_frame(cx);
                let eng = view.read(cx).sync_engine();
                eng.block(&peer_blk_id)
                    .map(|e| e.draft_text == "Web 端实时推送块")
                    .unwrap_or(false)
            })
            .unwrap();
        if got_delta {
            break;
        }
        assert!(
            Instant::now() < ws_deadline,
            "GPUI view did not receive peer WS delta in time"
        );
        std::thread::sleep(Duration::from_millis(40));
    }

    let (refetches_after, ws_merges) = cx
        .update_window(handle.into(), |_, _, cx| {
            let eng = view.read(cx).sync_engine();
            (eng.full_refetch_count(), eng.ws_delta_merges())
        })
        .unwrap();
    assert_eq!(refetches_after, refetches_before);
    assert!(ws_merges >= 1);
}
