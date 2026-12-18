use std::collections::HashSet;
use std::fs;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use gpui_kit::base::Root;
use gpui_kit::component::input::InputState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext, Entity, TestAppContext, Window, px, size};
use mynote_desktop::actions::{
    DismissTopOverlay, ToggleBufferSwitcher, ToggleClipboardDrawer, ToggleCommandPalette,
    ToggleFindBar, ToggleVaultDialog, register_default_keybindings,
};
use mynote_desktop::buffer_match::{match_buffer_name, split_highlight_segments};
use mynote_desktop::corpus::{BlockId, BlockRecord, BlockViewMode};
use mynote_desktop::daemon_workbench::DaemonWorkbenchView;
use mynote_desktop::editor_pool::{DEFAULT_EDITOR_LRU_CAPACITY, EditorPool};
use mynote_desktop::markdown::{decode_inline_data_image, toggle_nth_task_checkbox};
use mynote_desktop::prefs::ThemePreference;
use mynote_desktop::protocol::{BlockDto, BlockVersionDto};
use mynote_desktop::sync_engine::SyncEngine;
use mynote_desktop::theme::{EditorialPalette, apply_editorial_theme};
use mynote_desktop::workbench_overlays::ActiveModal;
use mynote_desktop::workbench_panels::ActiveDrawer;

#[test]
fn editorial_themes_match_alabaster_light_and_obsidian_dark_contrast() {
    let light = EditorialPalette::for_dark(false);
    let dark = EditorialPalette::for_dark(true);
    assert!(!light.is_dark);
    assert!(dark.is_dark);
    assert_ne!(light.bg, dark.bg);
    assert_ne!(light.text, dark.text);
    assert_ne!(light.accent, dark.accent);
}

#[test]
fn five_tier_fuzzy_matcher_and_cjk_highlight_segments_work() {
    let exact = match_buffer_name("Inbox", "inbox").expect("exact");
    let prefix = match_buffer_name("Inbox Notes", "inbox").expect("prefix");
    let boundary = match_buffer_name("Project-Inbox", "inbox").expect("boundary");
    let substring = match_buffer_name("archiveinbox", "inbox").expect("substring");
    let subseq = match_buffer_name("I_n_b_o_x", "inbox").expect("subseq");

    assert!(exact.score > prefix.score);
    assert!(prefix.score > boundary.score);
    assert!(boundary.score > substring.score);
    assert!(substring.score > subseq.score);

    let cjk = match_buffer_name("架构与设计草稿", "架构草稿").expect("cjk");
    let segs = split_highlight_segments("架构与设计草稿", &cjk.ranges);
    let joined: String = segs.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(joined, "架构与设计草稿");
    assert!(segs.iter().any(|s| s.highlighted && s.text.contains("架构")));
}

#[test]
fn markdown_inline_data_image_and_checkbox_toggle() {
    // Minimal 1x1 PNG bytes encoded to base64
    let mut png_bytes = Vec::new();
    let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([20, 40, 80, 255]));
    image::DynamicImage::ImageRgba8(img)
        .write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )
        .expect("encode png");
    let data_url = format!("data:image/png;base64,{}", B64.encode(&png_bytes));
    assert!(decode_inline_data_image(&data_url).is_some());
    assert!(decode_inline_data_image("https://example.com/evil.png").is_none());
    assert!(decode_inline_data_image("data:image/svg+xml,<svg/>").is_none());

    let src = "- [ ] First\n```md\n- [ ] Inside Fence\n```\n- [x] Second\n";
    let toggled_0 = toggle_nth_task_checkbox(src, 0).expect("toggle first task");
    assert!(toggled_0.contains("- [x] First"));
    assert!(toggled_0.contains("- [ ] Inside Fence"));
    let toggled_1 = toggle_nth_task_checkbox(&toggled_0, 1).expect("toggle second task");
    assert!(toggled_1.contains("- [ ] Second"));
}

#[gpui_kit::test]
fn editor_pool_lru_capacity_enforces_limit_while_pinning_dirty_or_focused(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = cx.open_window(size(px(800.), px(600.)), |window, cx| {
        let view = cx.new(|_| DummyRoot);
        Root::new(view, window, cx)
    });

    cx.update_window(handle.into(), |_, window, cx| {
        let mut pool = EditorPool::new(DEFAULT_EDITOR_LRU_CAPACITY);
        let dirty_ids: HashSet<BlockId> = [BlockId(1), BlockId(2)].into_iter().collect();

        for i in 1..=22u64 {
            let rec = BlockRecord::new(
                BlockId(i),
                "markdown",
                format!("block content {i}"),
                BlockViewMode::Source,
            );
            pool.ensure_editor(&rec, window, cx, |ed, app| {
                app.observe(ed, |_, _| {})
            });
            let _ = pool.evict_lru_with(Some(BlockId(i)), cx, |cand, _state| {
                dirty_ids.contains(&cand)
            });
            assert!(
                pool.active_count() <= DEFAULT_EDITOR_LRU_CAPACITY,
                "pool size exceeded capacity after block {i}: {}",
                pool.active_count()
            );
        }
        assert!(pool.contains(BlockId(1)), "dirty block must stay pinned");
        assert!(pool.contains(BlockId(2)), "dirty block must stay pinned");
        assert!(pool.contains(BlockId(22)), "focused block must stay pinned");
    })
    .unwrap();
}

#[test]
fn sync_engine_resolve_ok_with_plaintext_preserves_tier2_draft() {
    let mut engine = SyncEngine::new();
    let conn_gen = engine.generation();
    engine.set_vault_unlocked(true);

    let dto = BlockDto {
        id: "blk-tier2".to_string(),
        buffer_id: "buf-1".to_string(),
        buffer_name: Some("Inbox".to_string()),
        position: "a0".to_string(),
        lang: "markdown".to_string(),
        is_locked: true,
        has_unlocked_concurrent_version: false,
        public_hint: Some("hint".to_string()),
        head_op_ids: vec!["op-1".to_string(), "op-2".to_string()],
        display_op_id: Some("op-1".to_string()),
        has_conflict: true,
        content: None,
        versions: vec![
            BlockVersionDto {
                op_id: "op-1".to_string(),
                hlc: String::new(),
                device_id: String::new(),
                actor: "human".to_string(),
                is_display: true,
                is_locked: true,
                key_id: None,
                content: None,
                mnb1_b64: None,
                mnw1_b64: None,
            },
            BlockVersionDto {
                op_id: "op-2".to_string(),
                hlc: String::new(),
                device_id: String::new(),
                actor: "human".to_string(),
                is_display: false,
                is_locked: true,
                key_id: None,
                content: None,
                mnb1_b64: None,
                mnw1_b64: None,
            },
        ],
        updated_at_ms: 1000,
    };
    let resolved = BlockDto {
        head_op_ids: vec!["op-merged".to_string()],
        display_op_id: Some("op-merged".to_string()),
        has_conflict: false,
        content: None, // Daemon never holds Tier 2 plaintext
        versions: vec![],
        ..dto
    };

    let _ = engine.on_ws_frame(
        conn_gen,
        mynote_desktop::protocol::LocalWsFrame::BlocksChanged {
            upserted: vec![resolved.clone()],
            deleted_ids: vec![],
        },
    );
    let _ = engine.on_resolve_ok_with_plaintext(
        conn_gen,
        resolved,
        Some("decrypted merged tier2 text".to_string()),
    );
    let blk = engine.block("blk-tier2").expect("resolved block exists");
    assert_eq!(blk.draft_text, "decrypted merged tier2 text");
}

#[gpui_kit::test]
fn fresh_uninitialized_dir_never_creates_sqlite_and_enters_onboarding(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "mn-fresh-onboard-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    cx.update(gpui_kit::init);
    let mut created_view: Option<Entity<DaemonWorkbenchView>> = None;
    let dir_clone = dir.clone();
    let handle = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
        let view = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir_clone, true, window, cx));
        created_view = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = created_view.expect("view created");

    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let onboard = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                window.render_frame(cx);
                view.read(cx).is_fresh_onboarding()
            })
            .unwrap();
        if onboard {
            break;
        }
        assert!(Instant::now() < deadline, "did not enter FreshOnboarding in time");
        std::thread::sleep(Duration::from_millis(30));
    }

    assert!(
        !dir.join("mynote.db").exists(),
        "FreshUninitialized launch must NEVER auto-create mynote.db"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn gpui_action_dispatch_modals_drawers_and_canary_scrub(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "mn-actions-scrub-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    cx.update(|app| {
        gpui_kit::init(app);
        register_default_keybindings(app);
    });
    let mut created_view: Option<Entity<DaemonWorkbenchView>> = None;
    let dir_clone = dir.clone();
    let handle = cx.open_window(size(px(1200.), px(780.)), |window, cx| {
        apply_editorial_theme(ThemePreference::Dark, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(dir_clone, window, cx));
        created_view = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = created_view.expect("view created");

    cx.update_window(handle.into(), |_, window, cx| {
        apply_editorial_theme(ThemePreference::Light, Some(window), cx);
        window.render_frame(cx);
        window.dispatch_action(Box::new(ToggleCommandPalette), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(*view.read(cx).active_modal(), ActiveModal::CommandPalette);
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(*view.read(cx).active_modal(), ActiveModal::None);
        window.dispatch_action(Box::new(ToggleBufferSwitcher), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(*view.read(cx).active_modal(), ActiveModal::BufferSwitcher);
        window.dispatch_action(Box::new(ToggleVaultDialog), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(*view.read(cx).active_modal(), ActiveModal::VaultDialog);
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_action(Box::new(ToggleFindBar), cx);
        window.dispatch_action(Box::new(ToggleClipboardDrawer), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).active_drawer(), ActiveDrawer::Clipboard);

        // Canary scrub verification across Find + History + atomic hide/lock
        let canary = "UI_CANARY_Z99_SECRET";
        view.update(cx, |this, cx| {
            this.history_panel_mut().is_locked_block = true;
            this.history_panel_mut().load_comparison(
                "op-x".to_string(),
                format!("before {canary}"),
                format!("after {canary}"),
            );
            this.set_search_hits(vec![canary.to_string()]);
            assert!(this.contains_canary_in_reachable_state(canary, cx));

            let _ = this.hide_or_lock_atomic(window, cx);
            assert!(!this.contains_canary_in_reachable_state(canary, cx));
        });

        let _dummy_input = cx.new(|cx| InputState::new(window, cx));
    })
    .unwrap();

    let _ = fs::remove_dir_all(&dir);
}

struct DummyRoot;

impl gpui_kit::Render for DummyRoot {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        gpui_kit::div()
    }
}

#[test]
fn find_bar_first_jump_and_multibyte_case_folding_stay_safe() {
    use mynote_desktop::workbench_overlays::FindBarState;

    let mut fb = FindBarState::default();
    fb.query = "vault".to_string();
    let sample = "İstanbul VAULT notes and Vault second";
    fb.recompute([("b1", sample)]);
    assert_eq!(fb.matches.len(), 2);
    for m in &fb.matches {
        assert!(sample.is_char_boundary(m.byte_start));
        assert!(sample.is_char_boundary(m.byte_end));
        assert!(sample[m.byte_start..m.byte_end].eq_ignore_ascii_case("vault"));
    }
    // First step_next lands on index 0 rather than skipping to index 1.
    let first = fb.step_next().unwrap().clone();
    assert_eq!(fb.current_idx, 0);
    assert_eq!(&sample[first.byte_start..first.byte_end], "VAULT");
    let second = fb.step_next().unwrap().clone();
    assert_eq!(fb.current_idx, 1);
    assert_eq!(&sample[second.byte_start..second.byte_end], "Vault");
    // step_prev steps back to index 0 cleanly.
    let back = fb.step_prev().unwrap().clone();
    assert_eq!(fb.current_idx, 0);
    assert_eq!(back.byte_start, first.byte_start);
}

#[test]
fn vim_normal_mode_blocks_unmapped_chars_and_editing_keys() {
    use mynote_desktop::vim::{VimCommand, VimState};

    let mut vim = VimState::new(true);
    for key in ["c", "q", "r", "z", "backspace", "delete", "enter", "tab", "space"] {
        assert_eq!(
            vim.handle_key(key, false, false, false, false, false, 0, false, false),
            VimCommand::ConsumePending,
            "Normal mode must consume unmapped key `{key}` so it never mutates editor text"
        );
    }
    // Cmd/Ctrl shortcuts still pass through.
    assert_eq!(
        vim.handle_key("k", false, false, true, false, false, 0, false, false),
        VimCommand::PassThrough
    );
}

#[test]
fn command_palette_puts_plugins_first_and_skips_disabled_rows() {
    use mynote_desktop::prefs::Locale;
    use mynote_desktop::protocol::{PluginDiscoveryReportDto, PluginSummaryDto};
    use mynote_desktop::workbench_overlays::{CommandPaletteState, build_command_palette_entries};
    use mynote_desktop::workbench_panels::PluginManagerState;

    let report: PluginDiscoveryReportDto = serde_json::from_value(serde_json::json!({
        "plugins_dir": "/tmp/plugins",
        "plugins": [
            {
                "id": "agent-board",
                "name": "Cross-Device Agent Handoff Board",
                "version": "0.1.0",
                "runtime": "exec",
                "tier2_capable": false,
                "slots": ["command"],
                "contributes": {
                    "commands": [{ "id": "init-board", "title": "Init Board", "languages": [] }]
                },
                "scopes": ["block:read", "block:write"]
            },
            {
                "id": "calc",
                "name": "Scratchpad Calculator",
                "version": "0.1.0",
                "runtime": "wasm",
                "tier2_capable": true,
                "slots": ["command"],
                "contributes": {
                    "commands": [{ "id": "eval-table", "title": "Eval Table", "languages": [] }]
                }
            }
        ],
        "errors": [
            { "plugin_id": "broken", "manifest_path": "/tmp/plugins/broken/plugin.toml", "message": "bad toml" }
        ]
    }))
    .unwrap();
    let _summary_check: &PluginSummaryDto = &report.plugins[0];
    assert_eq!(report.plugins_dir.as_deref(), Some("/tmp/plugins"));
    assert_eq!(report.errors.len(), 1);

    let mut mgr = PluginManagerState::default();
    mgr.apply_discovery_report(&report);
    assert_eq!(mgr.catalog[0].actions.len(), 1);
    assert_eq!(mgr.catalog[0].actions[0].action_id, "init-board");

    // On a locked block with unlocked vault, exec plugin is disabled while wasm tier2 plugin is enabled.
    let mut palette = CommandPaletteState::default();
    palette.entries =
        build_command_palette_entries(Locale::ZhCn, None, true, true, &mgr.catalog);
    // Plugin entries appear first, enabled sorted ahead of disabled.
    assert!(palette.entries[0].id.starts_with("plugin-calc-"));
    assert!(palette.entries[0].disabled_reason.is_none());
    palette.clamp_selection();
    assert_eq!(palette.selected_index, 0);
    palette.step_selection(1);
    let sel_entry = palette.filtered_entries()[palette.selected_index].1;
    assert!(
        sel_entry.disabled_reason.is_none(),
        "keyboard navigation must skip disabled plugin actions"
    );
}

#[test]
fn shortcut_formatter_renders_arrows_and_return_glyphs() {
    use mynote_desktop::actions::format_shortcut;

    let s = format_shortcut("Mod+Alt+Up/Down");
    assert!(s.contains("↑/↓"), "expected arrow glyphs, got {s}");
    let enter = format_shortcut("Mod+Enter");
    assert!(enter.contains('↵'), "expected return glyph, got {enter}");
}

#[test]
fn plugin_actions_deduplicate_and_distinguish_titles_and_descriptions() {
    use std::collections::HashSet;
    use mynote_core::plugin::PluginSlot;
    use mynote_desktop::prefs::Locale;
    use mynote_desktop::protocol::PluginDiscoveryReportDto;
    use mynote_desktop::workbench_overlays::{CommandPaletteState, build_command_palette_entries};
    use mynote_desktop::workbench_panels::{
        PluginManagerState, build_block_plugin_menu_groups, deduplicated_plugin_actions,
        filter_block_plugin_menu_groups,
    };

    let report: PluginDiscoveryReportDto = serde_json::from_value(serde_json::json!({
        "plugins_dir": "/tmp/plugins",
        "plugins": [
            {
                "id": "piclist",
                "name": "PicList Image Auto-Uploader",
                "version": "0.1.0",
                "runtime": "exec",
                "tier2_capable": false,
                "slots": ["transform", "command", "inspector"],
                "contributes": {
                    "transforms": [{ "id": "localize-images", "title": "Download & Upload External Article Images to PicList", "languages": ["markdown", "md"] }],
                    "commands": [
                        { "id": "localize-images", "title": "Download & Upload External Article Images to PicList", "languages": ["markdown", "md"] },
                        { "id": "check-health", "title": "Check PicList Server Heartbeat & Configuration", "languages": [] }
                    ],
                    "inspectors": [{ "id": "inspect-images", "title": "Inspect Markdown Article Image Links", "languages": ["markdown", "md"] }]
                }
            },
            {
                "id": "calc",
                "name": "Scratchpad Calculator",
                "version": "0.1.0",
                "runtime": "wasm",
                "tier2_capable": true,
                "slots": ["transform", "command", "inspector"],
                "contributes": {
                    "transforms": [{ "id": "eval-replace", "title": "Evaluate Math Expressions", "languages": ["calc"] }],
                    "commands": [
                        { "id": "eval-replace", "title": "Append Inline Math Results", "languages": ["text", "markdown", "calc"] },
                        { "id": "eval-table", "title": "Evaluate Expressions as Table", "languages": ["text", "markdown", "calc"] }
                    ],
                    "inspectors": [{ "id": "eval-gutter", "title": "Inline Math Gutter", "languages": ["text", "markdown", "calc"] }]
                }
            },
            {
                "id": "oplog-timeline",
                "name": "OpLog Timeline & Context Handoff",
                "version": "0.1.0",
                "runtime": "exec",
                "tier2_capable": false,
                "slots": ["command", "inspector"],
                "contributes": {
                    "commands": [
                        { "id": "context-handoff", "title": "Context Handoff Digest", "languages": [] },
                        { "id": "preview-timeline", "title": "Preview OpLog Session Timeline", "languages": [] }
                    ],
                    "inspectors": [
                        { "id": "preview-timeline", "title": "Inspect Block Session Timeline", "languages": ["text", "markdown"] }
                    ]
                }
            }
        ],
        "errors": []
    }))
    .unwrap();

    let mut mgr = PluginManagerState::default();
    mgr.apply_discovery_report(&report);

    // piclist had 4 entries (transform+command localize-images, check-health, inspect-images) -> 3 after dedup
    let pic_dedup = deduplicated_plugin_actions(&mgr.catalog[0].actions);
    assert_eq!(pic_dedup.len(), 3);
    assert!(pic_dedup.iter().any(|a| a.action_id == "localize-images" && a.slot == PluginSlot::Command));

    // oplog-timeline keeps both global command:preview-timeline and block-scoped inspector:preview-timeline
    let oplog_dedup = deduplicated_plugin_actions(&mgr.catalog[2].actions);
    assert_eq!(oplog_dedup.len(), 3);

    // Command palette on markdown block: piclist entries have 3 distinct titles & descriptions
    let mut palette = CommandPaletteState::default();
    palette.entries =
        build_command_palette_entries(Locale::ZhCn, Some("markdown"), false, false, &mgr.catalog);
    let pic_entries: Vec<_> = palette
        .entries
        .iter()
        .filter(|e| e.id.starts_with("plugin-piclist-"))
        .collect();
    assert_eq!(pic_entries.len(), 3);
    let titles: HashSet<_> = pic_entries.iter().map(|e| e.title.as_str()).collect();
    let subs: HashSet<_> = pic_entries.iter().filter_map(|e| e.subtitle.as_deref()).collect();
    assert_eq!(titles.len(), 3, "piclist titles must be distinct: {titles:?}");
    assert_eq!(subs.len(), 3, "piclist descriptions must be distinct: {subs:?}");
    assert!(pic_entries.iter().all(|e| e.disabled_reason.is_none()));

    // Keyword search works for plugin id ("pic") and Chinese action terms ("心跳", "转存")
    palette.query = "pic".into();
    assert_eq!(
        palette.filtered_entries().iter().filter(|(_, e)| e.id.starts_with("plugin-piclist-")).count(),
        3
    );
    palette.query = "心跳".into();
    assert_eq!(palette.filtered_entries().len(), 1);
    palette.query = "转存".into();
    assert!(!palette.filtered_entries().is_empty());

    // On a `text` block, markdown-only piclist actions are disabled while check-health stays enabled
    let text_entries =
        build_command_palette_entries(Locale::ZhCn, Some("text"), false, false, &mgr.catalog);
    let text_pic: Vec<_> = text_entries
        .iter()
        .filter(|e| e.id.starts_with("plugin-piclist-"))
        .collect();
    assert_eq!(text_pic.len(), 3);
    let health_row = text_pic.iter().find(|e| e.id.ends_with("check-health")).unwrap();
    assert_eq!(health_row.disabled_reason, None);
    for md_only in text_pic.iter().filter(|e| !e.id.ends_with("check-health")) {
        assert_eq!(md_only.disabled_reason.as_deref(), Some("仅支持 markdown/md 块"));
    }

    // Block overflow plugin menu groups: markdown block includes piclist, calc, oplog; specific before universal
    let md_menu = build_block_plugin_menu_groups(Locale::ZhCn, "markdown", false, false, &mgr.catalog);
    assert_eq!(md_menu.total_actions, 9);
    assert_eq!(md_menu.hidden_tier1_count, 0);
    assert_eq!(md_menu.groups[0].plugin_id, "piclist");
    let filtered = filter_block_plugin_menu_groups(&md_menu, "心跳");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].items[0].action_id, "check-health");

    // Locked Tier 2 block hides Tier 1 exec/standard actions and counts them cleanly
    let locked_menu = build_block_plugin_menu_groups(Locale::ZhCn, "markdown", true, true, &mgr.catalog);
    assert_eq!(locked_menu.hidden_tier1_count, 6);
    assert_eq!(locked_menu.groups.len(), 1);
    assert_eq!(locked_menu.groups[0].plugin_id, "calc");
    assert_eq!(locked_menu.total_actions, 3);
}
