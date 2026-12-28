use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, Entity, Modifiers, MouseButton, Point, TestAppContext, px, size};
use mynote_core::crypto::RecoveryKeypair;
use mynote_desktop::actions::{ToggleSidebar, register_default_keybindings};
use mynote_desktop::daemon_workbench::{
    BlockDropTarget, DaemonWorkbenchView, ResolvedBlockMove, build_drag_preview_label,
    compute_drag_edge_scroll_delta, hit_test_drag_target, resolve_block_drop,
};
use mynote_desktop::local_ipc_client;
use mynote_desktop::prefs::Locale;
use mynote_desktop::protocol::{
    BlockDto, BlockVersionDto, BootstrapResponse, BufferDto, CreateBlockRequest, LocalWsFrame, SyncStatusDto,
};
use mynote_desktop::sync_engine::{BlockSyncEntry, SyncEffect, SyncEngine};
use mynote_desktop::transport::LocalDaemonClient;
use mynote_desktop::vault_runtime::VaultRuntime;

fn make_bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui_kit::Pixels> {
    Bounds::new(Point::new(px(x), px(y)), size(px(w), px(h)))
}

fn sample_block(
    id: &str,
    buf_id: &str,
    position: &str,
    content: Option<&str>,
    is_locked: bool,
    public_hint: Option<&str>,
) -> BlockDto {
    BlockDto {
        id: id.to_string(),
        buffer_id: buf_id.to_string(),
        buffer_name: Some("Inbox".to_string()),
        position: position.to_string(),
        lang: "markdown".to_string(),
        is_locked,
        has_unlocked_concurrent_version: false,
        public_hint: public_hint.map(|s| s.to_string()),
        head_op_ids: vec![format!("op-{id}")],
        display_op_id: Some(format!("op-{id}")),
        has_conflict: false,
        content: content.map(|s| s.to_string()),
        versions: vec![BlockVersionDto {
            op_id: format!("op-{id}"),
            hlc: "0000000000001-0000-dev1".to_string(),
            device_id: "dev1".to_string(),
            actor: "human".to_string(),
            is_display: true,
            is_locked,
            key_id: None,
            content: content.map(|s| s.to_string()),
            mnb1_b64: None,
            mnw1_b64: None,
        }],
        updated_at_ms: 1_700_000_000_000,
    }
}

fn sample_bootstrap_two_buffers(blocks: Vec<BlockDto>) -> BootstrapResponse {
    BootstrapResponse {
        buffers: vec![
            BufferDto {
                id: "buf-1".to_string(),
                name: "Inbox".to_string(),
                position: "a0".to_string(),
                updated_at_ms: 1_700_000_000_000,
                block_count: Some(blocks.len()),
            },
            BufferDto {
                id: "buf-2".to_string(),
                name: "Archive".to_string(),
                position: "a1".to_string(),
                updated_at_ms: 1_700_000_000_000,
                block_count: Some(0),
            },
        ],
        initial_buffer_id: Some("buf-1".to_string()),
        blocks,
        sync_status: SyncStatusDto {
            sync_state: "synced".to_string(),
            last_seq: 1,
            ..Default::default()
        },
        vault_header: None,
        recovery_pk_b64: None,
        blocked_tier2_ops: Vec::new(),
        trash_count: 0,
        device_id: "dev-test".to_string(),
        daemon_version: Some("0.7.28".to_string()),
        device_revoked_at_ms: None,
        latest_client_version: None,
        min_client_version: None,
        update_available: false,
        upgrade_required: false,
    }
}

#[test]
fn resolve_block_drop_filters_self_and_adjacent_noops() {
    let ids = vec!["a".to_string(), "b".to_string(), "c".to_string()];

    // Self drops and adjacent no-ops
    assert_eq!(
        resolve_block_drop(&ids, "b", "buf-1", &BlockDropTarget::BeforeBlock("b".into())),
        None
    );
    assert_eq!(
        resolve_block_drop(&ids, "b", "buf-1", &BlockDropTarget::AfterBlock("b".into())),
        None
    );
    assert_eq!(
        resolve_block_drop(&ids, "a", "buf-1", &BlockDropTarget::BeforeBlock("b".into())),
        None
    );
    assert_eq!(
        resolve_block_drop(&ids, "b", "buf-1", &BlockDropTarget::AfterBlock("a".into())),
        None
    );
    assert_eq!(
        resolve_block_drop(
            &ids,
            "a",
            "buf-1",
            &BlockDropTarget::IntoBuffer {
                buffer_id: "buf-1".into(),
                buffer_name: "Inbox".into()
            }
        ),
        None
    );
    assert_eq!(
        resolve_block_drop(
            &ids,
            "a",
            "buf-1",
            &BlockDropTarget::BeforeBlock("missing".into())
        ),
        None
    );

    // Valid moves
    assert_eq!(
        resolve_block_drop(&ids, "a", "buf-1", &BlockDropTarget::AfterBlock("c".into())),
        Some(ResolvedBlockMove {
            block_id: "a".into(),
            target_buffer_id: None,
            after_id: Some("c".into()),
            before_id: None,
        })
    );
    assert_eq!(
        resolve_block_drop(&ids, "c", "buf-1", &BlockDropTarget::BeforeBlock("a".into())),
        Some(ResolvedBlockMove {
            block_id: "c".into(),
            target_buffer_id: None,
            after_id: None,
            before_id: Some("a".into()),
        })
    );
    assert_eq!(
        resolve_block_drop(
            &ids,
            "b",
            "buf-1",
            &BlockDropTarget::IntoBuffer {
                buffer_id: "buf-2".into(),
                buffer_name: "Archive".into()
            }
        ),
        Some(ResolvedBlockMove {
            block_id: "b".into(),
            target_buffer_id: Some("buf-2".into()),
            after_id: None,
            before_id: None,
        })
    );
}

#[test]
fn hit_test_drag_target_covers_halves_gaps_sidebar_and_stale_frame_gen() {
    let ids = vec!["a".to_string(), "b".to_string(), "c".to_string()];
    let buffers = vec![
        ("buf-1".to_string(), "Inbox".to_string()),
        ("buf-2".to_string(), "Archive".to_string()),
    ];
    let sb = Some((7, make_bounds(0.0, 40.0, 220.0, 600.0)));
    let mut sb_rows = HashMap::new();
    sb_rows.insert("buf-1".to_string(), (7, make_bounds(8.0, 80.0, 204.0, 32.0)));
    sb_rows.insert("buf-2".to_string(), (7, make_bounds(8.0, 120.0, 204.0, 32.0)));

    let stream = Some(make_bounds(220.0, 40.0, 800.0, 600.0));
    let mut cards = HashMap::new();
    cards.insert("a".to_string(), (7, make_bounds(240.0, 60.0, 740.0, 80.0)));
    cards.insert("b".to_string(), (7, make_bounds(240.0, 160.0, 740.0, 80.0)));
    cards.insert("c".to_string(), (7, make_bounds(240.0, 260.0, 740.0, 80.0)));

    // Sidebar same buffer -> None; other buffer -> IntoBuffer
    assert_eq!(
        hit_test_drag_target(
            50.0, 95.0, 7, "a", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        None
    );
    assert_eq!(
        hit_test_drag_target(
            50.0, 135.0, 7, "a", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        Some(BlockDropTarget::IntoBuffer {
            buffer_id: "buf-2".into(),
            buffer_name: "Archive".into(),
        })
    );

    // Dragging "a" over top half of "c" -> BeforeBlock("c"), bottom half -> AfterBlock("c")
    assert_eq!(
        hit_test_drag_target(
            400.0, 280.0, 7, "a", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        Some(BlockDropTarget::BeforeBlock("c".into()))
    );
    assert_eq!(
        hit_test_drag_target(
            400.0, 325.0, 7, "a", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        Some(BlockDropTarget::AfterBlock("c".into()))
    );

    // Below last card -> AfterBlock("c")
    assert_eq!(
        hit_test_drag_target(
            400.0, 500.0, 7, "a", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        Some(BlockDropTarget::AfterBlock("c".into()))
    );

    // Above first card while dragging "c" -> BeforeBlock("a")
    assert_eq!(
        hit_test_drag_target(
            400.0, 48.0, 7, "c", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        Some(BlockDropTarget::BeforeBlock("a".into()))
    );

    // Gap between "b" (ends 240) and "c" (starts 260): upper gap -> AfterBlock("b"), lower gap -> BeforeBlock("c")
    assert_eq!(
        hit_test_drag_target(
            400.0, 244.0, 7, "a", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        Some(BlockDropTarget::AfterBlock("b".into()))
    );
    assert_eq!(
        hit_test_drag_target(
            400.0, 256.0, 7, "a", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        Some(BlockDropTarget::BeforeBlock("c".into()))
    );

    // Stale frame_gen is strictly ignored
    assert_eq!(
        hit_test_drag_target(
            50.0, 135.0, 8, "a", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        None
    );
    assert_eq!(
        hit_test_drag_target(
            400.0, 325.0, 8, "a", "buf-1", &ids, &buffers, sb, &sb_rows, stream, &cards
        ),
        None
    );
}

#[test]
fn edge_scroll_delta_and_tier2_drag_preview_redaction() {
    assert_eq!(compute_drag_edge_scroll_delta(10.0, 0.0, 500.0), Some(12.0));
    assert_eq!(compute_drag_edge_scroll_delta(490.0, 0.0, 500.0), Some(-12.0));
    assert_eq!(compute_drag_edge_scroll_delta(250.0, 0.0, 500.0), None);
    assert_eq!(compute_drag_edge_scroll_delta(10.0, 500.0, 100.0), None);

    let mut locked_with_hint =
        BlockSyncEntry::from_dto(sample_block("s1", "buf-1", "a0", None, true, Some("API Keys")));
    locked_with_hint.draft_text = "SUPER_SECRET_CANARY".to_string();
    let label_hint = build_drag_preview_label(&locked_with_hint, Locale::En);
    assert_eq!(label_hint, "API Keys");
    assert!(!label_hint.contains("SUPER_SECRET_CANARY"));

    let mut locked_no_hint = BlockSyncEntry::from_dto(sample_block("s2", "buf-1", "a1", None, true, None));
    locked_no_hint.draft_text = "ANOTHER_SECRET_CANARY".to_string();
    let label_no_hint = build_drag_preview_label(&locked_no_hint, Locale::En);
    assert!(!label_no_hint.is_empty());
    assert!(!label_no_hint.contains("ANOTHER_SECRET_CANARY"));
}

#[test]
fn sync_engine_handles_reorder_and_cross_buffer_moves_without_false_conflict() {
    let mut eng = SyncEngine::new();
    let conn_gen = eng.generation();
    eng.apply_bootstrap(
        conn_gen,
        sample_bootstrap_two_buffers(vec![
            sample_block("a", "buf-1", "a0", Some("Alpha"), false, None),
            sample_block("b", "buf-1", "a1", Some("Beta"), false, None),
            sample_block("c", "buf-1", "a2", Some("Gamma"), false, None),
        ]),
    )
    .expect("apply_bootstrap");

    // Dirty block "a" reordered after "c" via SET_META WS delta -> draft intact, no conflict, re-sorted.
    eng.on_local_edit("a", "Alpha dirty draft".to_string());
    let moved_a = sample_block("a", "buf-1", "a3", Some("Alpha"), false, None);
    let fx = eng.on_ws_frame(
        conn_gen,
        LocalWsFrame::BlocksChanged {
            upserted: vec![moved_a],
            deleted_ids: vec![],
        },
    );
    assert!(
        fx.is_empty()
            || !fx
                .iter()
                .any(|e| matches!(e, SyncEffect::BlockMovedOutOfBuffer { .. }))
    );
    let order: Vec<&str> = eng
        .ordered_blocks()
        .iter()
        .map(|e| e.confirmed.id.as_str())
        .collect();
    assert_eq!(order, vec!["b", "c", "a"]);
    let a_entry = eng.block("a").unwrap();
    assert_eq!(a_entry.draft_text, "Alpha dirty draft");
    assert!(a_entry.conflict.is_none());

    // Clean block "b" moved to buf-2 -> removed and emits BlockMovedOutOfBuffer.
    let moved_b = sample_block("b", "buf-2", "a0", Some("Beta"), false, None);
    let fx_b = eng.on_ws_frame(
        conn_gen,
        LocalWsFrame::BlocksChanged {
            upserted: vec![moved_b],
            deleted_ids: vec![],
        },
    );
    assert!(
        fx_b.iter()
            .any(|e| matches!(e, SyncEffect::BlockMovedOutOfBuffer { block_id } if block_id == "b"))
    );
    assert!(eng.block("b").is_none());

    // Dirty block "a" moved to buf-2 -> kept in memory until save completes.
    let moved_a_out = sample_block("a", "buf-2", "a1", Some("Alpha"), false, None);
    let fx_a = eng.on_ws_frame(
        conn_gen,
        LocalWsFrame::BlocksChanged {
            upserted: vec![moved_a_out],
            deleted_ids: vec![],
        },
    );
    assert!(
        !fx_a
            .iter()
            .any(|e| matches!(e, SyncEffect::BlockMovedOutOfBuffer { .. }))
    );
    assert!(eng.block("a").is_some());
    assert_eq!(eng.block("a").unwrap().draft_text, "Alpha dirty draft");

    let save = eng.take_next_save("a").expect("dirty block still saves");
    let saved_out = sample_block("a", "buf-2", "a1", Some("Alpha dirty draft"), false, None);
    let fx_save_ok = eng.on_save_ok(conn_gen, save.request_id, saved_out);
    assert!(
        fx_save_ok
            .iter()
            .any(|e| matches!(e, SyncEffect::BlockMovedOutOfBuffer { block_id } if block_id == "a"))
    );
    assert!(eng.block("a").is_none());
}

struct TempDaemon {
    data_dir: PathBuf,
    child: Child,
}

impl TempDaemon {
    fn start(bin: &Path, label: &str) -> Self {
        let unique = format!(
            "mn-gpui-drag-{}-{}-{}",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let data_dir = if cfg!(windows) {
            std::env::temp_dir().join(unique)
        } else {
            PathBuf::from("/tmp").join(unique)
        };
        std::fs::create_dir_all(&data_dir).expect("create temp daemon dir");
        let child = Command::new(bin)
            .args(["daemon", "--port", "0", "--no-cloud-sync"])
            .env("MYNOTE_DATA_DIR", &data_dir)
            .env("MYNOTE_KEYCHAIN", "file")
            .env("MYNOTE_DISABLE_CLIP_WATCH", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn isolated mynote daemon");

        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            if local_ipc_client::ping(&data_dir).is_ok() {
                break;
            }
            if Instant::now() >= deadline {
                panic!("isolated mynote daemon timed out at {}", data_dir.display());
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        Self { data_dir, child }
    }
}

impl Drop for TempDaemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

fn find_mynote_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()?
        .parent()?
        .to_path_buf();
    let exe = format!("mynote{}", std::env::consts::EXE_SUFFIX);
    for profile in ["debug", "release"] {
        let candidate = repo_root.join("target").join(profile).join(&exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn wait_until(
    cx: &mut TestAppContext,
    handle: gpui_kit::WindowHandle<Root>,
    view: &Entity<DaemonWorkbenchView>,
    timeout: Duration,
    label: &str,
    mut pred: impl FnMut(&DaemonWorkbenchView) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        let ok = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                window.render_frame(cx);
                pred(view.read(cx))
            })
            .unwrap();
        if ok {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for: {label}");
        std::thread::sleep(Duration::from_millis(40));
    }
}

struct TempPrefsGuard {
    path: PathBuf,
}

impl TempPrefsGuard {
    fn new(label: &str) -> Self {
        let unique = format!(
            "mn-gpui-drag-prefs-{}-{}-{}.json",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = if cfg!(windows) {
            std::env::temp_dir().join(unique)
        } else {
            PathBuf::from("/tmp").join(unique)
        };
        unsafe {
            std::env::set_var("MYNOTE_DESKTOP_PREFS_PATH", &path);
        }
        Self { path }
    }
}

impl Drop for TempPrefsGuard {
    fn drop(&mut self) {
        unsafe {
            std::env::remove_var("MYNOTE_DESKTOP_PREFS_PATH");
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

#[gpui_kit::test]
fn gpui_live_drag_reorder_move_locked_tier2_escape_and_modal_fallback(cx: &mut TestAppContext) {
    let _prefs_guard = TempPrefsGuard::new("e2e");
    let Some(mynote_bin) = find_mynote_binary() else {
        panic!("expected built mynote binary at target/debug/mynote or target/release/mynote");
    };
    let daemon = TempDaemon::start(&mynote_bin, "e2e");
    const CANARY: &str = "DRAG-SECRET-CANARY-9021";

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (peer, inbox_id, archive_id, blk_a, blk_b, blk_c, blk_s) = rt.block_on(async {
        let peer = LocalDaemonClient::new(&daemon.data_dir).unwrap();
        peer.authenticate().await.unwrap();
        let boot = peer.bootstrap().await.unwrap();
        let inbox_id = boot.buffers[0].id.clone();
        let archive = peer.create_buffer("Archive").await.unwrap();

        let blk_a = peer
            .create_block(&CreateBlockRequest::tier1(
                inbox_id.clone(),
                "markdown".into(),
                "Block A".into(),
            ))
            .await
            .unwrap()
            .id;
        let blk_b = peer
            .create_block(&CreateBlockRequest::tier1(
                inbox_id.clone(),
                "markdown".into(),
                "Block B".into(),
            ))
            .await
            .unwrap()
            .id;
        let blk_c = peer
            .create_block(&CreateBlockRequest::tier1(
                inbox_id.clone(),
                "markdown".into(),
                "Block C".into(),
            ))
            .await
            .unwrap()
            .id;

        // Initialize Vault and seal one Tier 2 block via peer, leaving the GPUI view locked.
        let (recovery_kp, _) = RecoveryKeypair::from_entropy(&[0x33u8; 32]).unwrap();
        let mut vault = VaultRuntime::new();
        let hdr = vault
            .build_init_vault_header("drag-test-pass", &recovery_kp.recovery_pk)
            .unwrap();
        let saved_hdr = peer.put_vault_header(&hdr).await.unwrap();
        vault.update_vault_header(saved_hdr);
        vault.unlock_with_passphrase("drag-test-pass").unwrap();
        let (create_req, _) = vault
            .seal_new_tier2_block(
                &inbox_id,
                CANARY,
                "markdown",
                Some("Locked hint".into()),
                None,
                Some("human".into()),
            )
            .unwrap();
        let blk_s = peer.create_block(&create_req).await.unwrap().id;

        (peer, inbox_id, archive.id, blk_a, blk_b, blk_c, blk_s)
    });

    cx.update(|app| {
        gpui_kit::init(app);
        register_default_keybindings(app);
    });
    let mut created_view: Option<Entity<DaemonWorkbenchView>> = None;
    let handle = cx.open_window(size(px(1280.), px(900.)), |window, cx| {
        let view = cx.new(|cx| DaemonWorkbenchView::new(daemon.data_dir.clone(), window, cx));
        created_view = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = created_view.expect("view created");

    wait_until(cx, handle, &view, Duration::from_secs(5), "bootstrap", |v| {
        v.connected_port().is_some()
            && v.sync_engine().buffers().iter().any(|b| b.id == archive_id)
            && v.sync_engine().block(&blk_a).is_some()
            && v.sync_engine().block(&blk_b).is_some()
            && v.sync_engine().block(&blk_c).is_some()
            && v.sync_engine().block(&blk_s).is_some()
    });

    // Helper: simulate pointer drag between two painted debug selectors.
    let leak_sel = |sel: &str| -> &'static str { Box::leak(sel.to_string().into_boxed_str()) };
    let drag_between =
        |cx: &mut TestAppContext, from_sel: &str, to_sel: &str, to_y_frac: f32, cancel_esc: bool| {
            let mut vcx = gpui_kit::VisualTestContext::from_window(handle.into(), cx);
            vcx.run_until_parked();
            let from_b = vcx
                .debug_bounds(leak_sel(from_sel))
                .unwrap_or_else(|| panic!("missing drag source selector {from_sel}"));
            let to_b = vcx
                .debug_bounds(leak_sel(to_sel))
                .unwrap_or_else(|| panic!("missing drag target selector {to_sel}"));
            let start = from_b.center();
            let target = Point::new(to_b.center().x, to_b.top() + to_b.size.height * to_y_frac);
            vcx.simulate_mouse_move(start, None, Modifiers::none());
            vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
            // Exceed GPUI drag threshold (10px) then glide to target.
            let step1 = Point::new(start.x + px(14.0), start.y + px(14.0));
            vcx.simulate_mouse_move(step1, MouseButton::Left, Modifiers::none());
            vcx.simulate_mouse_move(target, MouseButton::Left, Modifiers::none());
            if cancel_esc {
                vcx.simulate_keystrokes("escape");
                vcx.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
            } else {
                vcx.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
            }
            vcx.run_until_parked();
        };

    // 1. Escape cancels an active drag without changing order.
    let initial_order: Vec<String> = cx
        .update_window(handle.into(), |_, _, cx| {
            view.read(cx)
                .sync_engine()
                .ordered_blocks()
                .iter()
                .map(|e| e.confirmed.id.clone())
                .collect()
        })
        .unwrap();
    assert_eq!(
        initial_order,
        vec![blk_a.clone(), blk_b.clone(), blk_c.clone(), blk_s.clone()]
    );

    drag_between(
        cx,
        &format!("blk-drag-handle:{blk_a}"),
        &format!("d-card:{blk_c}"),
        0.85,
        true,
    );
    let after_esc_order: Vec<String> = cx
        .update_window(handle.into(), |_, window, cx| {
            view.update(cx, |this, cx| this.drain_bg_events(window, cx));
            view.read(cx)
                .sync_engine()
                .ordered_blocks()
                .iter()
                .map(|e| e.confirmed.id.clone())
                .collect()
        })
        .unwrap();
    assert_eq!(
        after_esc_order, initial_order,
        "Escape must cancel drag without mutating order"
    );

    // 2. Drag block A below block C -> persists order [B, C, A, S].
    drag_between(
        cx,
        &format!("blk-drag-handle:{blk_a}"),
        &format!("d-card:{blk_c}"),
        0.85,
        false,
    );
    wait_until(
        cx,
        handle,
        &view,
        Duration::from_secs(5),
        "reorder A below C",
        |v| {
            let ids: Vec<&str> = v
                .sync_engine()
                .ordered_blocks()
                .iter()
                .map(|e| e.confirmed.id.as_str())
                .collect();
            ids == [blk_b.as_str(), blk_c.as_str(), blk_a.as_str(), blk_s.as_str()]
        },
    );
    let persisted_inbox_ids: Vec<String> = rt.block_on(async {
        peer.list_blocks(&inbox_id)
            .await
            .unwrap()
            .into_iter()
            .map(|b| b.id)
            .collect()
    });
    assert_eq!(
        persisted_inbox_ids,
        vec![blk_b.clone(), blk_c.clone(), blk_a.clone(), blk_s.clone()]
    );

    // 3. Drag block B onto Archive sidebar row -> moves B and updates both block_counts.
    drag_between(
        cx,
        &format!("blk-drag-handle:{blk_b}"),
        &format!("sb-buf-row:{archive_id}"),
        0.5,
        false,
    );
    wait_until(
        cx,
        handle,
        &view,
        Duration::from_secs(5),
        "move B to Archive",
        |v| {
            let inbox_cnt = v
                .sync_engine()
                .buffers()
                .iter()
                .find(|b| b.id == inbox_id)
                .and_then(|b| b.block_count);
            let arch_cnt = v
                .sync_engine()
                .buffers()
                .iter()
                .find(|b| b.id == archive_id)
                .and_then(|b| b.block_count);
            v.sync_engine().block(&blk_b).is_none() && inbox_cnt == Some(3) && arch_cnt == Some(1)
        },
    );

    // 4. Drag locked Tier 2 block S onto Archive while Vault stays locked -> moves cleanly with zero plaintext leak.
    drag_between(
        cx,
        &format!("blk-drag-handle:{blk_s}"),
        &format!("sb-buf-row:{archive_id}"),
        0.5,
        false,
    );
    wait_until(
        cx,
        handle,
        &view,
        Duration::from_secs(5),
        "move locked Tier 2 block S to Archive",
        |v| v.sync_engine().block(&blk_s).is_none(),
    );
    let moved_s = rt.block_on(async {
        peer.list_blocks(&archive_id)
            .await
            .unwrap()
            .into_iter()
            .find(|b| b.id == blk_s)
            .expect("locked block S must exist in Archive")
    });
    assert!(moved_s.is_locked);
    assert!(
        moved_s.content.is_none(),
        "Daemon must never leak locked Tier 2 plaintext"
    );
    assert_eq!(moved_s.public_hint.as_deref(), Some("Locked hint"));

    // 5. Fallback: collapse sidebar, focus C, open overflow menu for C, click "Move to Notebook...", pick Archive.
    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.focus_block(&blk_c, window, cx).expect("focus blk_c");
        });
        window.render_frame(cx);
    })
    .unwrap();
    {
        let mut vcx = gpui_kit::VisualTestContext::from_window(handle.into(), cx);
        vcx.dispatch_action(ToggleSidebar);
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("editorial-sidebar").is_none());

        let more_sel = format!("blk-more:{blk_c}");
        let more_b = vcx
            .debug_bounds(leak_sel(&more_sel))
            .expect("blk-more selector visible");
        vcx.simulate_click(more_b.center(), Modifiers::none());
        vcx.run_until_parked();

        let mv_b = vcx
            .debug_bounds("ov-menu-move-buf")
            .expect("ov-menu-move-buf visible in overflow menu");
        vcx.simulate_click(mv_b.center(), Modifiers::none());
        vcx.run_until_parked();

        let target_sel = format!("move-blk-target:{archive_id}");
        let target_b = vcx
            .debug_bounds(leak_sel(&target_sel))
            .expect("move-blk-target visible in modal");
        vcx.simulate_click(target_b.center(), Modifiers::none());
        vcx.run_until_parked();
    }
    wait_until(
        cx,
        handle,
        &view,
        Duration::from_secs(5),
        "move C via overflow modal",
        |v| v.sync_engine().block(&blk_c).is_none(),
    );

    let final_archive_ids: Vec<String> = rt.block_on(async {
        peer.list_blocks(&archive_id)
            .await
            .unwrap()
            .into_iter()
            .map(|b| b.id)
            .collect()
    });
    assert!(final_archive_ids.contains(&blk_b));
    assert!(final_archive_ids.contains(&blk_s));
    assert!(final_archive_ids.contains(&blk_c));
}
