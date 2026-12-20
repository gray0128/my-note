use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Entity, TestAppContext, px, size};
use mynote_core::crypto::RecoveryKeypair;
use mynote_core::plugin::PluginSlot;

use mynote_desktop::daemon_workbench::DaemonWorkbenchView;
use mynote_desktop::local_ipc_client;
#[cfg(unix)]
use mynote_desktop::platform_shell::SingleInstanceActivator;
use mynote_desktop::platform_shell::{
    DesktopOs, DesktopPlatformPolicy, HotkeyCapability, LifecycleDecision, evaluate_window_close,
    render_linux_desktop_entry, render_macos_activation_spec, windows_activation_pipe_name,
};
use mynote_desktop::protocol::{
    ClipDeleteScope, ClipItemDto, ClipListResponse, ClipPruneRequest, CreateBlockRequest,
    DeviceActionPrepareRequest, InvokeTier1PluginRequest, PatchBlockRequest, PatchClipWatchRequest,
    PostClipRequest, PromoteClipRequest, PutPluginOptionsRequest, RevertBlockRequest, SpaceCreateRequest,
    TrashActionCommitRequest, TrashActionPrepareRequest,
};
use mynote_desktop::sync_engine::ExitGuard;
use mynote_desktop::transport::{LocalDaemonClient, TransportError};
use mynote_desktop::vault_runtime::{VaultRuntime, extract_existing_key_material};
use mynote_desktop::word_diff::{DiffKind, compute_inline_word_diff};
use mynote_desktop::workbench_panels::{ActiveDrawer, ClipboardDrawerState, HistoryPanelState};

// Valid 1x1 transparent PNG bytes.
const TINY_PNG_BYTES: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00,
    0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00,
    0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01,
    0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn find_mynote_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    let root = repo_root();
    let exe = format!("mynote{}", std::env::consts::EXE_SUFFIX);
    for profile in ["debug", "release"] {
        let candidate = root.join("target").join(profile).join(&exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn install_calc_plugin(plugins_dir: &Path) {
    let src = repo_root().join("plugins").join("calc");
    let dst = plugins_dir.join("calc");
    fs::create_dir_all(&dst).unwrap();
    for entry in fs::read_dir(&src).unwrap() {
        let entry = entry.unwrap();
        let p = entry.path();
        if p.is_file() {
            fs::copy(&p, dst.join(entry.file_name())).unwrap();
        }
    }
}

struct TempDaemon {
    data_dir: PathBuf,
    child: Option<Child>,
}

impl TempDaemon {
    fn start(bin: &Path, tag: &str) -> Self {
        let unique = format!(
            "mn-d-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                % 1_000_000_000
        );
        let tmp_root = if cfg!(windows) {
            std::env::temp_dir()
        } else {
            PathBuf::from("/tmp")
        };
        let base = tmp_root.join(unique);
        let data_dir = base.join("d");
        let plugins_dir = base.join("p");
        let home = data_dir.join("h");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&plugins_dir).unwrap();
        install_calc_plugin(&plugins_dir);

        let mut child = Command::new(bin)
            .args(["daemon", "--port", "0", "--no-cloud-sync"])
            .env("MYNOTE_DATA_DIR", &data_dir)
            .env("MYNOTE_PLUGINS_DIR", &plugins_dir)
            .env("MYNOTE_KEYCHAIN", "file")
            .env("MYNOTE_DISABLE_CLIP_WATCH", "1")
            .env("HOME", &home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn isolated mynote daemon");

        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline {
            if local_ipc_client::ping(&data_dir).is_ok() {
                return Self {
                    data_dir,
                    child: Some(child),
                };
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let _ = child.kill();
        let _ = child.wait();
        panic!("isolated mynote daemon failed to start within 25s");
    }
}

impl Drop for TempDaemon {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(parent) = self.data_dir.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_d_clipboard_drawer_pagination_search_svg_rejection_promote_and_watch_toggle() {
    let bin = find_mynote_binary().expect("built mynote binary");
    let daemon = TempDaemon::start(&bin, "clip");
    let client = LocalDaemonClient::new(&daemon.data_dir).unwrap();
    client.authenticate().await.expect("SEC-05 auth");

    let boot = client.bootstrap().await.unwrap();
    let buf_id = boot.buffers[0].id.clone();

    // 1. Push 3 text clips + 1 valid PNG bitmap clip.
    for text in [
        "alpha note snippet",
        "beta searchable_kw_42 payload",
        "gamma final clip entry",
    ] {
        client
            .post_clip(&PostClipRequest {
                kind: "text".to_string(),
                text: Some(text.to_string()),
                ephemeral: false,
                mime: None,
                data_b64: None,
                width: None,
                height: None,
            })
            .await
            .expect("push text clip");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    client
        .post_clip(&PostClipRequest {
            kind: "image".to_string(),
            text: None,
            ephemeral: false,
            mime: Some("image/png".to_string()),
            data_b64: Some(B64.encode(TINY_PNG_BYTES)),
            width: Some(1),
            height: Some(1),
        })
        .await
        .expect("push PNG bitmap clip");

    // 2. Strict bitmap MIME whitelist MUST reject `image/svg+xml` on both client & drawer & Daemon!
    let svg_err = client
        .post_clip(&PostClipRequest {
            kind: "image".to_string(),
            text: None,
            ephemeral: false,
            mime: Some("image/svg+xml".to_string()),
            data_b64: Some(B64.encode(b"<svg xmlns='http://www.w3.org/2000/svg'/>")),
            width: Some(10),
            height: Some(10),
        })
        .await
        .expect_err("image/svg+xml MUST be rejected");
    assert!(matches!(svg_err, TransportError::Api { status: 400, .. }));

    // Also verify Daemon itself refuses raw SVG payload.
    let raw_svg_err = client
        .post_raw_json(
            "/v1/local/clip",
            &serde_json::json!({
                "kind": "image",
                "mime": "image/svg+xml",
                "data_b64": B64.encode(b"<svg/>")
            }),
        )
        .await
        .expect_err("Daemon MUST also reject SVG clip");
    assert!(matches!(raw_svg_err, TransportError::Api { .. }));

    // 3. Pagination (`limit = 2` -> page 1 + cursor page 2 -> total 4 unique items).
    let mut drawer = ClipboardDrawerState::default();
    let page1 = client
        .list_clips(Some(2), None, None, None)
        .await
        .expect("page 1");
    assert_eq!(page1.items.len(), 2);
    assert!(page1.has_more);
    assert_eq!(page1.total_count, 4);
    drawer.apply_page(page1, false);
    let cursor = drawer.next_cursor().expect("cursor for page 2").to_string();

    let page2 = client
        .list_clips(Some(2), Some(&cursor), None, None)
        .await
        .expect("page 2");
    drawer.apply_page(page2, true);
    assert_eq!(drawer.items.len(), 4);
    assert!(!drawer.has_more);

    // Drawer sanitizer rejects injected malicious SVG entries/thumbnails.
    drawer.apply_page(
        ClipListResponse {
            items: vec![ClipItemDto {
                clip_id: "evil-svg".to_string(),
                clip_kid: "k".to_string(),
                device_id: "d".to_string(),
                kind: "image".to_string(),
                mime: "image/svg+xml".to_string(),
                source_mode: "explicit".to_string(),
                created_at_ms: 1,
                expires_at_ms: 2,
                text_preview: None,
                has_blob: true,
                blob_bytes: Some(12),
                blob_sha256: None,
                width: Some(10),
                height: Some(10),
                thumb_mime: Some("image/svg+xml".to_string()),
                thumb_data_url: Some("data:image/svg+xml;base64,PHN2Zy8+".to_string()),
                cached_locally: true,
            }],
            has_more: false,
            total_count: 1,
            ..Default::default()
        },
        true,
    );
    assert_eq!(drawer.rejected_svg_count, 1);
    assert!(!drawer.items.iter().any(|i| i.clip_id == "evil-svg"));

    // 4. Search & kind filtering.
    let search_res = client
        .list_clips(Some(20), None, Some("text"), Some("searchable_kw_42"))
        .await
        .expect("search clips");
    assert_eq!(search_res.items.len(), 1);
    let target_clip_id = search_res.items[0].clip_id.clone();

    let img_res = client
        .list_clips(Some(20), None, Some("image"), None)
        .await
        .expect("filter image clips");
    assert_eq!(img_res.items.len(), 1);
    assert_eq!(img_res.items[0].mime, "image/png");

    // 5. Promote text clip to a real note block and verify it persists in `/v1/local/blocks`.
    let promoted = client
        .promote_clip(
            &target_clip_id,
            &PromoteClipRequest {
                buffer_id: Some(buf_id.clone()),
                lang: Some("markdown".to_string()),
            },
        )
        .await
        .expect("promote clip to block");
    assert_eq!(
        promoted.block.content.as_deref(),
        Some("beta searchable_kw_42 payload")
    );
    let blocks = client.list_blocks(&buf_id).await.unwrap();
    assert!(blocks.iter().any(|b| b.id == promoted.block.id));

    // 6. Clipboard watch toggle (`PATCH /v1/local/clip/watch`) & undo endpoint reachability.
    let watch_on = client
        .patch_clip_watch(&PatchClipWatchRequest {
            enabled: Some(true),
            paused: Some(false),
            auto_apply_mirror: Some("inbox-only".to_string()),
        })
        .await
        .expect("enable clip watch");
    assert!(watch_on.watch_enabled);
    assert!(!watch_on.watch_paused);

    let watch_paused = client
        .patch_clip_watch(&PatchClipWatchRequest {
            enabled: None,
            paused: Some(true),
            auto_apply_mirror: None,
        })
        .await
        .expect("pause clip watch");
    assert!(watch_paused.watch_paused);

    let undo_resp = client.undo_clip().await.expect("undo clip");
    assert!(!undo_resp.restored, "fresh daemon has no prior apply to undo");

    // 7. Delete single clip item.
    let del = client.delete_clip(&target_clip_id).await.expect("delete clip");
    assert_eq!(del["deleted_count"], 1);

    // 8. Prune images (dry_run then execute) + clear local clipboard archive.
    let prune_preview = client
        .prune_clips(&ClipPruneRequest {
            scope: Some(ClipDeleteScope::Local),
            kind: Some("image".to_string()),
            dry_run: true,
            ..Default::default()
        })
        .await
        .expect("prune clips dry_run");
    assert!(prune_preview.dry_run);
    assert_eq!(prune_preview.matched_count, 1);

    let prune_exec = client
        .prune_clips(&ClipPruneRequest {
            scope: Some(ClipDeleteScope::Local),
            kind: Some("image".to_string()),
            dry_run: false,
            ..Default::default()
        })
        .await
        .expect("prune clips execute");
    assert!(!prune_exec.dry_run);
    assert_eq!(prune_exec.deleted_count, 1);

    let after_prune_imgs = client
        .list_clips(Some(20), None, Some("image"), None)
        .await
        .expect("list images after prune");
    assert_eq!(after_prune_imgs.items.len(), 0);

    let cleared = client.clear_clips("local").await.expect("clear local clips");
    assert_eq!(cleared.scope, "local");

    let after_clear = client
        .list_clips(Some(20), None, None, None)
        .await
        .expect("list after clear");
    assert_eq!(after_clear.total_count, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_d_block_history_inline_word_diff_and_revert_for_tier1_and_tier2() {
    let bin = find_mynote_binary().expect("built mynote binary");
    let daemon = TempDaemon::start(&bin, "history");
    let client = LocalDaemonClient::new(&daemon.data_dir).unwrap();
    client.authenticate().await.expect("SEC-05 auth");
    let boot = client.bootstrap().await.unwrap();
    let buf_id = boot.buffers[0].id.clone();

    // 1. Tier 1 history timeline + inline word-level diff + revert.
    let blk = client
        .create_block(&CreateBlockRequest::tier1(
            buf_id.clone(),
            "markdown".to_string(),
            "hello world 初始版本".to_string(),
        ))
        .await
        .unwrap();
    let v1_op = blk.head_op_ids[0].clone();

    let blk2 = client
        .patch_block(
            &blk.id,
            &PatchBlockRequest {
                expected_heads: blk.head_op_ids.clone(),
                content: Some("hello rust 修订版本".to_string()),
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
        .unwrap();

    let hist = client.block_history(&blk.id, Some(20)).await.unwrap();
    assert!(hist.len() >= 2);
    let snap = client.block_history_op(&blk.id, &v1_op).await.unwrap();
    assert_eq!(snap.content.as_deref(), Some("hello world 初始版本"));

    let diff = compute_inline_word_diff(snap.content.as_deref().unwrap(), blk2.content.as_deref().unwrap());
    assert!(diff.removed_tokens > 0 && diff.added_tokens > 0);
    assert!(
        diff.segments
            .iter()
            .any(|s| s.kind == DiffKind::Removed && s.text.contains("world"))
    );
    assert!(
        diff.segments
            .iter()
            .any(|s| s.kind == DiffKind::Added && s.text.contains("rust"))
    );

    let reverted = client
        .revert_block(
            &blk.id,
            &RevertBlockRequest {
                to_op_id: Some(v1_op),
                expected_heads: Some(blk2.head_op_ids.clone()),
                ..Default::default()
            },
        )
        .await
        .expect("Tier 1 revert");
    assert_eq!(reverted.content.as_deref(), Some("hello world 初始版本"));

    // 2. Tier 2 history decryption, word-level diff, encrypted revert, and post-lock scrub!
    let (kp, _) = RecoveryKeypair::from_entropy(&[0x31; 32]).unwrap();
    let mut vault = VaultRuntime::new();
    let init_hdr = vault
        .build_init_vault_header("hist-pass", &kp.recovery_pk)
        .unwrap();
    let saved_hdr = client.put_vault_header(&init_hdr).await.unwrap();
    vault.update_vault_header(saved_hdr);
    vault.unlock_with_passphrase("hist-pass").unwrap();

    let t2_v1 = "vault_canary_v1 alpha";
    let t2_v2 = "vault_canary_v2 beta";
    let (create_t2, _) = vault
        .seal_new_tier2_block(&buf_id, t2_v1, "text", Some("hist-t2".into()), None, None)
        .unwrap();
    let t2_blk1 = client.create_block(&create_t2).await.unwrap();
    let t2_op1 = t2_blk1.head_op_ids[0].clone();

    let (kid, mnw1) = extract_existing_key_material(&t2_blk1).unwrap();
    let patch_t2 = vault
        .seal_same_key_update(
            &t2_blk1.id,
            t2_blk1.head_op_ids.clone(),
            &kid,
            &mnw1,
            t2_v2,
            None,
            None,
            None,
        )
        .unwrap();
    let t2_blk2 = client.patch_block(&t2_blk1.id, &patch_t2).await.unwrap();

    let t2_hist_op = client.block_history_op(&t2_blk1.id, &t2_op1).await.unwrap();
    assert!(t2_hist_op.is_locked);
    assert!(t2_hist_op.content.is_none());
    let decrypted_old = vault
        .decrypt_raw_b64(
            &t2_blk1.id,
            &t2_hist_op.op_id,
            &t2_hist_op.key_id,
            t2_hist_op.mnb1_b64.as_deref().unwrap(),
            t2_hist_op.mnw1_b64.as_deref().unwrap(),
        )
        .unwrap();
    assert_eq!(decrypted_old.as_str(), t2_v1);

    let mut panel = HistoryPanelState {
        block_id: Some(t2_blk1.id.clone()),
        is_locked_block: true,
        ..Default::default()
    };
    panel.load_comparison(
        t2_op1.clone(),
        decrypted_old.as_str().to_string(),
        t2_v2.to_string(),
    );
    assert!(panel.contains_canary("vault_canary_v1"));

    // Encrypted Tier 2 revert back to `t2_v1` using shared `VaultRuntime`.
    let revert_seal = vault
        .seal_same_key_update(
            &t2_blk1.id,
            t2_blk2.head_op_ids.clone(),
            &kid,
            &mnw1,
            t2_v1,
            None,
            None,
            None,
        )
        .unwrap();
    let t2_reverted = client
        .revert_block(
            &t2_blk1.id,
            &RevertBlockRequest {
                expected_heads: Some(t2_blk2.head_op_ids.clone()),
                op_id: revert_seal.op_id,
                key_id: revert_seal.key_id,
                mnb1_b64: revert_seal.mnb1_b64,
                mnw1_b64: revert_seal.mnw1_b64,
                ..Default::default()
            },
        )
        .await
        .expect("Tier 2 encrypted revert");
    assert_eq!(vault.decrypt_block_dto(&t2_reverted).unwrap().as_str(), t2_v1);

    // Locking vault scrubs all locked-block history plaintext & diff segments!
    panel.scrub_if_locked_block();
    assert!(!panel.contains_canary("vault_canary_v1"));
    assert!(!panel.contains_canary("vault_canary_v2"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_d_trash_and_devices_two_phase_confirm_nonce_enforcement() {
    let bin = find_mynote_binary().expect("built mynote binary");
    let daemon = TempDaemon::start(&bin, "nonce");

    // Two distinct authenticated sessions to test cross-session nonce binding!
    let client_a = LocalDaemonClient::new(&daemon.data_dir).unwrap();
    let client_b = LocalDaemonClient::new(&daemon.data_dir).unwrap();
    client_a.authenticate().await.unwrap();
    client_b.authenticate().await.unwrap();

    let boot = client_a.bootstrap().await.unwrap();
    let buf_id = boot.buffers[0].id.clone();

    // Create & delete a block so Trash lists it and Tier 1 restore works end-to-end.
    let blk = client_a
        .create_block(&CreateBlockRequest::tier1(
            buf_id.clone(),
            "markdown".to_string(),
            "trash confirm target".to_string(),
        ))
        .await
        .unwrap();
    client_a
        .delete_block(&blk.id, blk.head_op_ids.clone())
        .await
        .unwrap();
    let trash_items = client_a.list_trash().await.unwrap();
    assert!(trash_items.iter().any(|t| t.id == blk.id));
    let restored = client_a
        .restore_trash_tier1(&blk.id)
        .await
        .expect("restore Tier 1 block from trash");
    assert_eq!(restored.content.as_deref(), Some("trash confirm target"));

    // Create a second active block with history to test two-phase `purge_history` `confirm_nonce`
    // binding (forged nonce -> 428, cross-session nonce -> 428, owning session -> OK, replay -> 428).
    let active_blk = client_a
        .create_block(&CreateBlockRequest::tier1(
            buf_id,
            "markdown".to_string(),
            "history v1".to_string(),
        ))
        .await
        .unwrap();
    let active_blk2 = client_a
        .patch_block(
            &active_blk.id,
            &PatchBlockRequest {
                expected_heads: active_blk.head_op_ids.clone(),
                content: Some("history v2".to_string()),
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
        .unwrap();

    // 1. Trash commit with forged nonce MUST fail with HTTP 428 UI_CONFIRMATION_REQUIRED.
    let forged_err = client_a
        .commit_trash_action(&TrashActionCommitRequest {
            confirm_nonce: "forged-nonce-000".to_string(),
            expected_heads: Some(active_blk2.head_op_ids.clone()),
            tier2: None,
        })
        .await
        .expect_err("forged trash nonce must fail");
    assert!(
        matches!(forged_err, TransportError::Api { status: 428, ref body } if body.code == "UI_CONFIRMATION_REQUIRED"),
        "expected 428 UI_CONFIRMATION_REQUIRED, got {forged_err:?}"
    );

    // 2. Prepare nonce in session A -> cross-session commit in session B MUST fail (428)!
    let prep_trash = client_a
        .prepare_trash_action(&TrashActionPrepareRequest {
            action: "purge_history".to_string(),
            block_ids: Some(vec![active_blk2.id.clone()]),
            grace_ms: None,
        })
        .await
        .expect("prepare trash purge_history");

    let cross_sess_err = client_b
        .commit_trash_action(&TrashActionCommitRequest {
            confirm_nonce: prep_trash.confirm_nonce.clone(),
            expected_heads: Some(active_blk2.head_op_ids.clone()),
            tier2: None,
        })
        .await
        .expect_err("cross-session trash nonce must fail");
    assert!(
        matches!(cross_sess_err, TransportError::Api { status: 428, ref body } if body.code == "UI_CONFIRMATION_REQUIRED"),
        "expected 428 for cross-session nonce, got {cross_sess_err:?}"
    );

    // Valid commit in session A succeeds, and single-use replay immediately fails (428).
    client_a
        .commit_trash_action(&TrashActionCommitRequest {
            confirm_nonce: prep_trash.confirm_nonce.clone(),
            expected_heads: Some(active_blk2.head_op_ids.clone()),
            tier2: None,
        })
        .await
        .expect("valid trash commit in owning session");

    let replay_err = client_a
        .commit_trash_action(&TrashActionCommitRequest {
            confirm_nonce: prep_trash.confirm_nonce,
            expected_heads: Some(active_blk2.head_op_ids.clone()),
            tier2: None,
        })
        .await
        .expect_err("replayed trash nonce must fail");
    assert!(matches!(replay_err, TransportError::Api { status: 428, .. }));

    // 3. Devices / Space two-phase `prepare` -> session-bound `confirm_nonce` -> action-mismatch & cross-session checks.
    let prep_claim = client_a
        .prepare_device_action(&DeviceActionPrepareRequest {
            action: "space_claim".to_string(),
            ..Default::default()
        })
        .await
        .expect("prepare space_claim");
    assert!(!prep_claim.confirm_nonce.is_empty());

    // Wrong session attempting to use session A's space_claim nonce -> 428.
    let cross_space_err = client_b
        .space_create(&SpaceCreateRequest {
            confirm_nonce: prep_claim.confirm_nonce.clone(),
            invite_code: "mynote-invite:v1:invalid".to_string(),
            device_name: Some("mac".to_string()),
        })
        .await
        .expect_err("cross-session space nonce must fail");
    assert!(matches!(cross_space_err, TransportError::Api { status: 428, .. }));

    // Owning session trying to use a `space_claim` nonce for `space_create` -> 428 (action binding!).
    let wrong_action_err = client_a
        .space_create(&SpaceCreateRequest {
            confirm_nonce: prep_claim.confirm_nonce,
            invite_code: "mynote-invite:v1:invalid".to_string(),
            device_name: Some("mac".to_string()),
        })
        .await
        .expect_err("wrong-action space nonce must fail");
    assert!(
        matches!(wrong_action_err, TransportError::Api { status: 428, ref body } if body.code == "UI_CONFIRMATION_REQUIRED"),
        "expected 428 for wrong-action nonce, got {wrong_action_err:?}"
    );

    // Prepare `space_recover` and `space_create` succeed cleanly on unbound Daemon.
    let prep_rec = client_a
        .prepare_device_action(&DeviceActionPrepareRequest {
            action: "space_recover".to_string(),
            device_name: Some("gpui-desk".to_string()),
            ..Default::default()
        })
        .await
        .expect("prepare space_recover");
    assert_eq!(prep_rec.summary["action"], "space_recover");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_d_tier1_plugin_options_and_invoke() {
    let bin = find_mynote_binary().expect("built mynote binary");
    let daemon = TempDaemon::start(&bin, "plug-t1");
    let client = LocalDaemonClient::new(&daemon.data_dir).unwrap();
    client.authenticate().await.unwrap();

    // Update & read back calc plugin options.
    let mut values = BTreeMap::new();
    values.insert("precision".to_string(), serde_json::json!(4));
    let updated = client
        .put_plugin_options(
            "calc",
            &PutPluginOptionsRequest {
                values,
                secrets: BTreeMap::new(),
                unset: Vec::new(),
            },
        )
        .await
        .expect("PUT /v1/local/plugins/calc/options");
    assert_eq!(updated["values"]["precision"], 4);
    assert_eq!(updated["effective_values"]["precision"], 4);

    let fetched = client
        .get_plugin_options("calc")
        .await
        .expect("GET /v1/local/plugins/calc/options");
    assert_eq!(fetched["values"]["precision"], 4);
    assert_eq!(fetched["effective_values"]["precision"], 4);

    // Invoke Tier 1 calc plugin via Daemon `/invoke` on an unlocked Tier 1 snippet.
    let invoked = client
        .invoke_tier1_plugin(
            "calc",
            &InvokeTier1PluginRequest {
                slot: Some(PluginSlot::Command),
                action: Some("eval-table".to_string()),
                content: Some("a = 10\nb = a * 3\nb + 5".to_string()),
                lang: Some("calc".to_string()),
                ..Default::default()
            },
        )
        .await
        .expect("POST /v1/local/plugins/calc/invoke");
    assert_eq!(invoked["result"]["kind"], "view");
    assert_eq!(invoked["result"]["view"]["kind"], "table");
}

#[test]
fn stage_d_platform_single_instance_activation_wayland_fallback_and_exit_guard() {
    // 1. Three-platform + Wayland policy matrix.
    let mac = DesktopPlatformPolicy::detect_from_env(DesktopOs::MacOs, None, None);
    assert!(!mac.is_wayland);
    assert!(matches!(
        mac.hotkey,
        HotkeyCapability::NativeGlobalShortcut {
            backend: "macos-carbon-hotkey",
            ..
        }
    ));

    let win = DesktopPlatformPolicy::detect_from_env(DesktopOs::Windows, None, None);
    assert_eq!(win.daemon_transport_kind, "windows-named-pipe-owner-sddl");
    assert!(matches!(
        win.hotkey,
        HotkeyCapability::NativeGlobalShortcut {
            backend: "win32-register-hotkey",
            ..
        }
    ));

    let x11 = DesktopPlatformPolicy::detect_from_env(DesktopOs::Linux, None, Some("x11"));
    assert!(!x11.is_wayland);
    assert!(matches!(
        x11.hotkey,
        HotkeyCapability::NativeGlobalShortcut {
            backend: "x11-xgrabkey",
            ..
        }
    ));

    let wayland =
        DesktopPlatformPolicy::detect_from_env(DesktopOs::Linux, Some("wayland-0"), Some("wayland"));
    assert!(wayland.is_wayland);
    assert!(wayland.supports_system_tray);
    assert!(matches!(
        wayland.hotkey,
        HotkeyCapability::UnavailableWaylandFallback {
            tray_supported: true,
            ..
        }
    ));

    // Delivery metadata descriptors for macOS / Windows / Linux.
    let desktop_entry = render_linux_desktop_entry("/usr/local/bin/mynote-desktop");
    assert!(desktop_entry.contains("Exec=/usr/local/bin/mynote-desktop --activate"));
    let mac_spec = render_macos_activation_spec("/Applications/MyNote.app/Contents/MacOS/mynote-desktop");
    assert!(mac_spec.contains("hide_keeps_resident=true"));
    let win_pipe = windows_activation_pipe_name(Path::new(r"C:\Users\alice\AppData\Local\mynote"));
    assert!(win_pipe.starts_with(r"\\.\pipe\mynote-desktop-"));

    // 2. Exit guard vs Hide window distinction.
    assert_eq!(
        evaluate_window_close(false, ExitGuard::PendingSealedCommits { count: 2 }),
        LifecycleDecision::HideWindowAndKeepResident
    );
    assert_eq!(
        evaluate_window_close(true, ExitGuard::Clean),
        LifecycleDecision::QuitAllowed
    );
    assert!(matches!(
        evaluate_window_close(true, ExitGuard::PendingInFlight { count: 1 }),
        LifecycleDecision::QuitBlocked { .. }
    ));
    assert!(matches!(
        evaluate_window_close(true, ExitGuard::PendingSealedCommits { count: 1 }),
        LifecycleDecision::QuitBlocked { .. }
    ));
    assert!(matches!(
        evaluate_window_close(
            true,
            ExitGuard::UnsavedDrafts {
                block_ids: vec!["b1".into()]
            }
        ),
        LifecycleDecision::QuitBlocked { .. }
    ));

    // 3. Single-instance Unix `0600` activation socket test.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = PathBuf::from("/tmp").join(format!("mn-d-act-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        assert!(!SingleInstanceActivator::try_activate_existing(&dir).unwrap());
        let activations = Arc::new(AtomicUsize::new(0));
        let counter = activations.clone();
        let server = SingleInstanceActivator::bind(&dir, move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })
        .expect("bind single-instance activation socket");

        let mode = fs::metadata(server.socket_path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "activation socket MUST have strict 0600 permissions");

        assert!(SingleInstanceActivator::try_activate_existing(&dir).unwrap());
        assert!(SingleInstanceActivator::try_activate_existing(&dir).unwrap());
        assert_eq!(activations.load(Ordering::SeqCst), 2);
        drop(server);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[gpui_kit::test]
fn stage_d_gpui_workbench_drawer_navigation_hide_lock_and_live_rendering(cx: &mut TestAppContext) {
    let bin = find_mynote_binary().expect("built mynote binary");
    let daemon = TempDaemon::start(&bin, "gui-d");

    cx.update(gpui_kit::init);
    let mut created_view: Option<Entity<DaemonWorkbenchView>> = None;
    let handle = cx.open_window(size(px(1240.), px(800.)), |window, cx| {
        let view = cx.new(|cx| DaemonWorkbenchView::new(daemon.data_dir.clone(), window, cx));
        created_view = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = created_view.expect("DaemonWorkbenchView created");

    // Wait for bootstrap.
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let ready = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                window.render_frame(cx);
                view.read(cx).connected_port().is_some()
            })
            .unwrap();
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "bootstrap timeout");
        std::thread::sleep(Duration::from_millis(40));
    }

    // Cycle through all 4 Stage D drawers and render frames cleanly, then prove HideWindow scrubs
    // locked-block history diff canary while preserving resident process lifecycle!
    let history_canary = "STAGE_D_HISTORY_CANARY_8899aabb";
    cx.update_window(handle.into(), |_, window, cx| {
        for drawer in [
            ActiveDrawer::Clipboard,
            ActiveDrawer::History,
            ActiveDrawer::Trash,
            ActiveDrawer::DevicesAndSpace,
        ] {
            view.update(cx, |this, cx| {
                this.open_drawer(drawer, cx);
            });
            window.render_frame(cx);
            if drawer == ActiveDrawer::DevicesAndSpace {
                assert_eq!(
                    *view.read(cx).active_modal(),
                    mynote_desktop::workbench_overlays::ActiveModal::DevicesAndSpace
                );
            } else {
                assert_eq!(view.read(cx).active_drawer(), drawer);
            }
        }

        // Load a locked-block history diff containing a canary, then trigger hide-window lock.
        view.update(cx, |this, cx| {
            this.history_panel_mut().is_locked_block = true;
            this.history_panel_mut().load_comparison(
                "op-1".to_string(),
                format!("old {history_canary}"),
                format!("new {history_canary}"),
            );
            assert!(this.contains_canary_in_reachable_state(history_canary, cx));
            let _ = this.hide_or_lock_atomic(window, cx);
            assert!(
                !this.contains_canary_in_reachable_state(history_canary, cx),
                "Vault lock MUST scrub locked-block history diff plaintext"
            );
            assert_eq!(
                this.handle_window_close_request(false, window, cx),
                LifecycleDecision::HideWindowAndKeepResident
            );
            assert_eq!(
                this.handle_window_close_request(true, window, cx),
                LifecycleDecision::QuitAllowed
            );
        });
        window.render_frame(cx);
    })
    .unwrap();
}
