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
    DismissTopOverlay, ToggleBufferSwitcher, ToggleClipboardDrawer, ToggleCommandPalette, ToggleFindBar,
    ToggleVaultDialog, register_default_keybindings,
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
        .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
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
            pool.ensure_editor(&rec, window, cx, |ed, app| app.observe(ed, |_, _| {}));
            let _ = pool.evict_lru_with(Some(BlockId(i)), cx, |cand, _state| dirty_ids.contains(&cand));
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

    let mut fb = FindBarState {
        query: "vault".to_string(),
        ..Default::default()
    };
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
    let mut palette = CommandPaletteState {
        entries: build_command_palette_entries(Locale::ZhCn, None, true, true, &mgr.catalog),
        ..Default::default()
    };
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
    use mynote_core::plugin::PluginSlot;
    use mynote_desktop::prefs::Locale;
    use mynote_desktop::protocol::PluginDiscoveryReportDto;
    use mynote_desktop::workbench_overlays::{CommandPaletteState, build_command_palette_entries};
    use mynote_desktop::workbench_panels::{
        PluginManagerState, build_block_plugin_menu_groups, deduplicated_plugin_actions,
        filter_block_plugin_menu_groups,
    };
    use std::collections::HashSet;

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
    assert!(
        pic_dedup
            .iter()
            .any(|a| a.action_id == "localize-images" && a.slot == PluginSlot::Command)
    );

    // oplog-timeline keeps both global command:preview-timeline and block-scoped inspector:preview-timeline
    let oplog_dedup = deduplicated_plugin_actions(&mgr.catalog[2].actions);
    assert_eq!(oplog_dedup.len(), 3);

    // Command palette on markdown block: piclist entries have 3 distinct titles & descriptions
    let mut palette = CommandPaletteState {
        entries: build_command_palette_entries(Locale::ZhCn, Some("markdown"), false, false, &mgr.catalog),
        ..Default::default()
    };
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
        palette
            .filtered_entries()
            .iter()
            .filter(|(_, e)| e.id.starts_with("plugin-piclist-"))
            .count(),
        3
    );
    palette.query = "心跳".into();
    assert_eq!(palette.filtered_entries().len(), 1);
    palette.query = "转存".into();
    assert!(!palette.filtered_entries().is_empty());

    // On a `text` block, markdown-only piclist actions are disabled while check-health stays enabled
    let text_entries = build_command_palette_entries(Locale::ZhCn, Some("text"), false, false, &mgr.catalog);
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

#[test]
fn tier1_new_official_plugins_localize_options_and_scenarios() {
    use mynote_desktop::protocol::PluginDiscoveryReportDto;
    use mynote_desktop::workbench_panels::{
        PluginManagerState, PluginOptionKind, PluginOptionSpec, localized_plugin_option_meta,
    };

    let report: PluginDiscoveryReportDto = serde_json::from_value(serde_json::json!({
        "plugins_dir": "/tmp/plugins",
        "plugins": [
            {
                "id": "quick-excerpt",
                "name": "Quick Excerpt to Default Buffer",
                "version": "0.1.0",
                "runtime": "exec",
                "tier2_capable": false,
                "slots": ["command"],
                "options": [
                    { "key": "default_buffer", "label": "Default Buffer", "kind": "string", "required": false, "default": "inbox" }
                ],
                "contributes": {
                    "commands": [{ "id": "add-to-default-buffer", "title": "Add Selection or Block to Default Buffer", "languages": [] }]
                }
            },
            {
                "id": "bi-translate",
                "name": "LLM Bidirectional Translator & Dictionary",
                "version": "0.2.0",
                "runtime": "exec",
                "tier2_capable": false,
                "slots": ["transform", "inspector"],
                "options": [
                    { "key": "base_url", "label": "API Base URL", "kind": "string", "required": false, "default": "https://api.openai.com/v1" },
                    { "key": "api_key", "label": "API Key", "kind": "secret", "required": false }
                ],
                "contributes": {
                    "transforms": [{ "id": "interleave-translate", "title": "Bidirectional Translate & Interleave", "languages": ["markdown", "text"] }],
                    "inspectors": [
                        { "id": "preview-bi-diff", "title": "Preview Bilingual Translation Diff", "languages": ["markdown", "text"] },
                        { "id": "dict-lookup", "title": "Dictionary Lookup (Word / Phrase)", "languages": ["markdown", "text"] },
                        { "id": "explain-english", "title": "Explain Grammar & Expressions", "languages": ["markdown", "text"] }
                    ]
                }
            }
        ],
        "errors": []
    }))
    .unwrap();

    let mut mgr = PluginManagerState::default();
    mgr.apply_discovery_report(&report);
    assert_eq!(mgr.catalog.len(), 2);

    let (qe_label, qe_desc, _) = localized_plugin_option_meta(
        "quick-excerpt",
        &PluginOptionSpec {
            key: "default_buffer".to_string(),
            label: "Default Buffer".to_string(),
            description: None,
            kind: PluginOptionKind::String,
            required: false,
            default_value: Some(serde_json::json!("inbox")),
        },
        true,
    );
    assert_eq!(qe_label, "默认目标笔记本");
    assert!(qe_desc.is_some());

    let (bt_label, bt_desc, _) = localized_plugin_option_meta(
        "bi-translate",
        &PluginOptionSpec {
            key: "base_url".to_string(),
            label: "API Base URL".to_string(),
            description: None,
            kind: PluginOptionKind::String,
            required: false,
            default_value: Some(serde_json::json!("https://api.openai.com/v1")),
        },
        true,
    );
    assert_eq!(bt_label, "API 基础地址");
    assert!(bt_desc.is_some());
}

static PREFS_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[gpui_kit::test]
fn appearance_popover_global_hotkey_recorder_cancel_duplicate_rebind_and_clear(cx: &mut TestAppContext) {
    use mynote_desktop::platform_shell::{GlobalHotkeyBinding, GlobalHotkeySlot, HotkeyChord, HotkeyKey};

    let _env_guard = PREFS_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp_dir = std::env::temp_dir().join(format!(
        "mynote-hotkey-rec-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).expect("create tmp dir");
    let prefs_path = tmp_dir.join("prefs.json");
    unsafe {
        std::env::set_var("MYNOTE_DESKTOP_PREFS_PATH", &prefs_path);
    }

    cx.update(|cx| {
        gpui_kit::init(cx);
        register_default_keybindings(cx);
    });

    let mut view_handle: Option<Entity<DaemonWorkbenchView>> = None;
    let data_dir = tmp_dir.clone();
    let win = cx.open_window(size(px(1180.0), px(780.0)), |window, cx| {
        apply_editorial_theme(ThemePreference::Dark, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        view_handle = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = view_handle.expect("view");

    // 1. Open AppearancePopover and start recording ToggleWindow hotkey.
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.open_appearance_popover(cx);
            this.begin_or_toggle_hotkey_recording(GlobalHotkeySlot::ToggleWindow, window, cx);
            assert_eq!(this.recording_hotkey_slot(), Some(GlobalHotkeySlot::ToggleWindow));
        });
    })
    .unwrap();
    cx.run_until_parked();

    // 2. Pressing Escape while recording exits recording WITHOUT closing AppearancePopover.
    cx.simulate_keystrokes(win.into(), "escape");
    cx.run_until_parked();
    cx.update(|cx| {
        let this = view.read(cx);
        assert_eq!(this.recording_hotkey_slot(), None);
        assert_eq!(this.active_modal(), &ActiveModal::AppearancePopover);
    });

    // 3. Re-enter recording for ToggleWindow and press QuickCapture's chord (ctrl-alt-n) -> rejected as duplicate.
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.begin_or_toggle_hotkey_recording(GlobalHotkeySlot::ToggleWindow, window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(win.into(), "ctrl-alt-n");
    cx.run_until_parked();
    cx.update(|cx| {
        let this = view.read(cx);
        assert_eq!(
            this.prefs().effective_window_hotkey(),
            GlobalHotkeyBinding::default_toggle_window()
        );
        // Remains in recording mode so the user can immediately try another chord.
        assert_eq!(this.recording_hotkey_slot(), Some(GlobalHotkeySlot::ToggleWindow));
    });

    // 4. Press a valid new chord (ctrl-alt-k) -> saved and persisted to prefs.json.
    cx.simulate_keystrokes(win.into(), "ctrl-alt-k");
    cx.run_until_parked();
    let expected_k = GlobalHotkeyBinding::Chord(HotkeyChord {
        ctrl: true,
        alt: true,
        shift: false,
        meta: false,
        key: HotkeyKey::K,
    });
    cx.update(|cx| {
        let this = view.read(cx);
        assert_eq!(this.recording_hotkey_slot(), None);
        assert_eq!(this.prefs().effective_window_hotkey(), expected_k);
    });

    // 5. Enter recording for QuickCapture and press Backspace -> disabled and persisted.
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.begin_or_toggle_hotkey_recording(GlobalHotkeySlot::QuickCapture, window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(win.into(), "backspace");
    cx.run_until_parked();

    let saved_raw = fs::read_to_string(&prefs_path).expect("read saved prefs.json");
    let saved: mynote_desktop::prefs::DesktopPrefs =
        serde_json::from_str(&saved_raw).expect("parse saved prefs.json");
    assert_eq!(saved.effective_window_hotkey(), expected_k);
    assert_eq!(
        saved.effective_quick_capture_hotkey(),
        GlobalHotkeyBinding::Disabled
    );
    assert_eq!(
        saved.effective_quick_excerpt_hotkey(),
        GlobalHotkeyBinding::default_quick_excerpt()
    );

    // 6. QuickExcerpt slot: duplicate against ToggleWindow (ctrl-alt-k) rejected, custom ctrl-alt-e saved.
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.begin_or_toggle_hotkey_recording(GlobalHotkeySlot::QuickExcerpt, window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(win.into(), "ctrl-alt-k");
    cx.run_until_parked();
    cx.update(|cx| {
        let this = view.read(cx);
        assert_eq!(
            this.prefs().effective_quick_excerpt_hotkey(),
            GlobalHotkeyBinding::default_quick_excerpt()
        );
        assert_eq!(this.recording_hotkey_slot(), Some(GlobalHotkeySlot::QuickExcerpt));
    });
    cx.simulate_keystrokes(win.into(), "ctrl-alt-e");
    cx.run_until_parked();
    let expected_e = GlobalHotkeyBinding::Chord(HotkeyChord {
        ctrl: true,
        alt: true,
        shift: false,
        meta: false,
        key: HotkeyKey::E,
    });
    let saved_raw2 = fs::read_to_string(&prefs_path).expect("read saved prefs2.json");
    let saved2: mynote_desktop::prefs::DesktopPrefs =
        serde_json::from_str(&saved_raw2).expect("parse saved prefs2.json");
    assert_eq!(saved2.effective_quick_excerpt_hotkey(), expected_e);

    unsafe {
        std::env::remove_var("MYNOTE_DESKTOP_PREFS_PATH");
    }
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[gpui_kit::test]
fn markdown_block_cmd_e_cycles_continuously_across_all_three_modes_and_direct_shortcuts(
    cx: &mut TestAppContext,
) {
    use mynote_desktop::actions::{
        CycleViewMode, SetBlockModePreview, SetBlockModeSource, SetBlockModeSplit, ToggleBlockSplitMode,
    };

    cx.update(|cx| {
        gpui_kit::init(cx);
        register_default_keybindings(cx);
    });

    let tmp_dir = std::env::temp_dir().join(format!(
        "mynote-view-cycle-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).expect("create tmp dir");

    let mut view_handle: Option<Entity<DaemonWorkbenchView>> = None;
    let data_dir = tmp_dir.clone();
    let win = cx.open_window(size(px(1180.0), px(780.0)), |window, cx| {
        apply_editorial_theme(ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        view_handle = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = view_handle.expect("view");

    // Seed a single unlocked Markdown block without manually setting focused_block_id first.
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let (conn_gen, req_seq) = sync.begin_buffer_load("buf-1".to_string());
            let blk = BlockDto {
                id: "blk-md-1".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Inbox".to_string()),
                position: "a0".to_string(),
                lang: "markdown".to_string(),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec!["op-1".to_string()],
                display_op_id: Some("op-1".to_string()),
                has_conflict: false,
                content: Some("# Title\n\nHello world\n".to_string()),
                updated_at_ms: 0,
                versions: vec![BlockVersionDto {
                    op_id: "op-1".to_string(),
                    hlc: String::new(),
                    device_id: String::new(),
                    actor: "human".to_string(),
                    is_display: true,
                    is_locked: false,
                    key_id: None,
                    content: Some("# Title\n\nHello world\n".to_string()),
                    mnb1_b64: None,
                    mnw1_b64: None,
                }],
            };
            sync.apply_buffer_blocks(conn_gen, "buf-1", req_seq, vec![blk])
                .expect("apply buffer blocks");
            cx.notify();
        });
        window.refresh();
    })
    .unwrap();
    cx.run_until_parked();

    let expect_mode = |cx: &mut TestAppContext, expected: BlockViewMode, step: &str| {
        cx.update(|cx| {
            let this = view.read(cx);
            assert_eq!(
                this.block_view_mode("blk-md-1"),
                expected,
                "unexpected mode at step: {step}"
            );
        });
    };

    // Initial: Source. Even with focused_block_id == None, Cmd+E auto-picks first rich block -> Split.
    expect_mode(cx, BlockViewMode::Source, "initial");

    // 4 consecutive Cmd+E cycles: Source -> Split -> Preview -> Source -> Split.
    for (expected, label) in [
        (BlockViewMode::Split, "1st Cmd+E -> Split"),
        (BlockViewMode::Preview, "2nd Cmd+E -> Preview"),
        (BlockViewMode::Source, "3rd Cmd+E -> Source"),
        (BlockViewMode::Split, "4th Cmd+E -> Split"),
    ] {
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_action(Box::new(CycleViewMode), cx);
        })
        .unwrap();
        cx.run_until_parked();
        expect_mode(cx, expected, label);
    }

    // ToggleBlockSplitMode (Cmd+Shift+E): Split -> Source -> Split.
    cx.update_window(win.into(), |_, window, cx| {
        window.dispatch_action(Box::new(ToggleBlockSplitMode), cx);
    })
    .unwrap();
    cx.run_until_parked();
    expect_mode(cx, BlockViewMode::Source, "Cmd+Shift+E -> Source");
    cx.update_window(win.into(), |_, window, cx| {
        window.dispatch_action(Box::new(ToggleBlockSplitMode), cx);
    })
    .unwrap();
    cx.run_until_parked();
    expect_mode(cx, BlockViewMode::Split, "Cmd+Shift+E -> Split");

    // Direct mode shortcuts (Cmd+Alt+1/2/3).
    cx.update_window(win.into(), |_, window, cx| {
        window.dispatch_action(Box::new(SetBlockModePreview), cx);
    })
    .unwrap();
    cx.run_until_parked();
    expect_mode(cx, BlockViewMode::Preview, "Cmd+Alt+3 -> Preview");

    cx.update_window(win.into(), |_, window, cx| {
        window.dispatch_action(Box::new(SetBlockModeSource), cx);
    })
    .unwrap();
    cx.run_until_parked();
    expect_mode(cx, BlockViewMode::Source, "Cmd+Alt+1 -> Source");

    cx.update_window(win.into(), |_, window, cx| {
        window.dispatch_action(Box::new(SetBlockModeSplit), cx);
    })
    .unwrap();
    cx.run_until_parked();
    expect_mode(cx, BlockViewMode::Split, "Cmd+Alt+2 -> Split");

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[gpui_kit::test]
async fn e2e_ux_walkthrough_popover_modals_floating_qc_reader_and_zh_plugins(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, Modifiers, Styled as _, point};
    use mynote_core::plugin::PluginSlot;
    use mynote_desktop::actions::{OpenPluginsDialog, ToggleReaderMode, ToggleShortcutsDialog};
    use mynote_desktop::daemon_workbench::QuickCaptureFloatingView;
    use mynote_desktop::platform_shell::ShellCommand;
    use mynote_desktop::protocol::{BufferDto, LocalWsFrame, PluginDiscoveryReportDto};
    use mynote_desktop::workbench_panels::{
        PluginManagerState, localized_plugin_action_meta, localized_plugin_option_meta,
        localized_plugin_title_and_desc,
    };
    use std::cell::RefCell;
    use std::process::Command;
    use std::rc::Rc;

    let _env_guard = PREFS_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp_dir = std::env::temp_dir().join(format!(
        "mynote-e2e-ux-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).expect("create tmp dir");
    let prefs_path = tmp_dir.join("prefs.json");
    fs::write(
        &prefs_path,
        r#"{"theme":"light","vim_enabled":false,"window_hotkey":{"mode":"disabled"},"quick_capture_hotkey":{"mode":"disabled"},"hide_dock_icon":false,"locale":"zh_cn","default_buffer":"inbox"}"#,
    )
    .expect("write zh prefs");
    unsafe {
        std::env::set_var("MYNOTE_DESKTOP_PREFS_PATH", &prefs_path);
    }

    cx.update(|cx| {
        gpui_kit::init(cx);
        register_default_keybindings(cx);
    });

    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = tmp_dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        apply_editorial_theme(ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        *slot_init.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");
    let main_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1180.0), px(780.0)));
    vcx.simulate_resize(size(px(1180.0), px(780.0)));

    let draw_main = |vcx: &mut gpui_kit::VisualTestContext| {
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    };

    // Seed buffer + unlocked Markdown block (with headings + LLMTranslate keyword) + locked Vault block.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let (conn_gen, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                conn_gen,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![
                        BufferDto {
                            id: "buf-1".to_string(),
                            name: "notes".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(3),
                            updated_at_ms: 1,
                        },
                        BufferDto {
                            id: "buf-inbox".to_string(),
                            name: "inbox".to_string(),
                            position: "a1".to_string(),
                            block_count: Some(0),
                            updated_at_ms: 1,
                        },
                    ],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-1".to_string());
            let md_body = "# 架构评估\n\n大模型 LLMTranslate 自动双向翻译测试正文\n\n## 细节验证\n\n```rust\nfn ok() {}\n```\n";
            sync.apply_buffer_blocks(
                cg,
                "buf-1",
                req_seq,
                vec![
                    BlockDto {
                        id: "blk-md-1".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("notes".to_string()),
                        position: "a0".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".to_string()],
                        display_op_id: Some("op-1".to_string()),
                        has_conflict: false,
                        content: Some(md_body.to_string()),
                        updated_at_ms: 1,
                        versions: vec![BlockVersionDto {
                            op_id: "op-1".to_string(),
                            hlc: String::new(),
                            device_id: String::new(),
                            actor: "human".to_string(),
                            is_display: true,
                            is_locked: false,
                            key_id: None,
                            content: Some(md_body.to_string()),
                            mnb1_b64: None,
                            mnw1_b64: None,
                        }],
                    },
                    BlockDto {
                        id: "blk-md-2".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("notes".to_string()),
                        position: "a0z".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-2".to_string()],
                        display_op_id: Some("op-2".to_string()),
                        has_conflict: false,
                        content: Some("第二块独立内容".to_string()),
                        updated_at_ms: 1,
                        versions: vec![BlockVersionDto {
                            op_id: "op-2".to_string(),
                            hlc: String::new(),
                            device_id: String::new(),
                            actor: "human".to_string(),
                            is_display: true,
                            is_locked: false,
                            key_id: None,
                            content: Some("第二块独立内容".to_string()),
                            mnb1_b64: None,
                            mnw1_b64: None,
                        }],
                    },
                    BlockDto {
                        id: "blk-vault-1".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("notes".to_string()),
                        position: "a1".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: true,
                        has_unlocked_concurrent_version: false,
                        public_hint: Some("secret-hint".to_string()),
                        head_op_ids: vec!["op-v1".to_string()],
                        display_op_id: Some("op-v1".to_string()),
                        has_conflict: false,
                        content: None,
                        updated_at_ms: 2,
                        versions: vec![],
                    },
                ],
            )
            .expect("apply buffer blocks");
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();

    // 1. AppearancePopover geometry & single-row Default Notebook input + Save button.
    let toggle_pt = vcx
        .debug_bounds("toggle-appearance-popover")
        .expect("toggle-appearance-popover bounds")
        .center();
    vcx.simulate_click(toggle_pt, Modifiers::default());
    vcx.run_until_parked();
    draw_main(vcx);

    let pop = vcx
        .debug_bounds("appearance-popover")
        .expect("appearance-popover bounds");
    let inp = vcx
        .debug_bounds("prefs-default-buffer-input")
        .expect("prefs-default-buffer-input bounds");
    let save_btn = vcx
        .debug_bounds("prefs-default-buffer-save")
        .expect("prefs-default-buffer-save bounds");
    let (hk_win_sel, hk_qc_sel, hk_qe_sel) = if cfg!(any(target_os = "macos", target_os = "windows")) {
        ("prefs-hk-rec-window", "prefs-hk-rec-qc", "prefs-hk-rec-qe")
    } else {
        ("prefs-hk-copy-window", "prefs-hk-copy-qc", "prefs-hk-copy-qe")
    };
    let hk_win = vcx
        .debug_bounds(hk_win_sel)
        .unwrap_or_else(|| panic!("{hk_win_sel} bounds"));
    let hk_qc = vcx
        .debug_bounds(hk_qc_sel)
        .unwrap_or_else(|| panic!("{hk_qc_sel} bounds"));
    let hk_qe = vcx
        .debug_bounds(hk_qe_sel)
        .unwrap_or_else(|| panic!("{hk_qe_sel} bounds"));

    for (name, b) in [
        ("appearance-popover", pop),
        ("prefs-default-buffer-input", inp),
        ("prefs-default-buffer-save", save_btn),
        (hk_win_sel, hk_win),
        (hk_qc_sel, hk_qc),
        (hk_qe_sel, hk_qe),
    ] {
        assert!(
            b.size.width > px(0.0) && b.size.height > px(0.0),
            "{name} must have non-empty bounds: {b:?}"
        );
        assert!(
            b.left() >= main_bounds.left()
                && b.right() <= main_bounds.right()
                && b.top() >= main_bounds.top()
                && b.bottom() <= main_bounds.bottom(),
            "{name} out of window bounds: {b:?}"
        );
    }
    assert!(
        (inp.center().y - save_btn.center().y).abs() < px(6.0),
        "default buffer input and save button must align on one row: inp={inp:?}, save={save_btn:?}"
    );
    assert!(
        inp.right() <= save_btn.left(),
        "default buffer input must sit to the left of save button: inp={inp:?}, save={save_btn:?}"
    );

    // 2. Shortcuts (Cmd+/) -> click "shortcuts-open-prefs-hotkeys" -> switches to AppearancePopover.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleShortcutsDialog), cx);
    });
    vcx.run_until_parked();
    draw_main(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_modal(), &ActiveModal::Shortcuts);
    });

    let jump_pt = vcx
        .debug_bounds("shortcuts-open-prefs-hotkeys")
        .expect("shortcuts-open-prefs-hotkeys bounds")
        .center();
    vcx.simulate_click(jump_pt, Modifiers::default());
    vcx.run_until_parked();
    draw_main(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_modal(), &ActiveModal::AppearancePopover);
    });

    // Close popover via Esc.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    vcx.run_until_parked();

    // 3. Parse every real workspace plugins/*/plugin.toml (+ ahub-routines) and inspect PluginsManager under ZhCn.
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().unwrap().parent().unwrap();
    let py_bin = if cfg!(windows) { "python" } else { "python3" };
    let py_out = Command::new(py_bin)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .arg("-c")
        .arg(
            r#"
import json, pathlib, sys, tomllib
root = pathlib.Path(sys.argv[1]) / "plugins"
plugins = []
for p in sorted(root.glob("*/plugin.toml")):
    d = tomllib.loads(p.read_text(encoding="utf-8"))
    plugins.append({
        "id": d["id"],
        "name": d.get("name", d["id"]),
        "version": d.get("version", "0.1.0"),
        "description": d.get("description"),
        "runtime": d.get("runtime", "exec"),
        "tier2_capable": bool(d.get("tier2_capable", False)),
        "slots": d.get("slots", ["command"]),
        "contributes": d.get("contributes", {}),
        "options": d.get("options", []),
    })
plugins.append({
    "id": "ahub-routines",
    "name": "Agent Hub Routines Manager",
    "version": "0.1.0",
    "description": "Manage, validate, and inspect ahub-assistant declarative cron routines",
    "runtime": "exec",
    "tier2_capable": False,
    "slots": ["command", "inspector"],
    "contributes": {
        "commands": [
            {"id": "new-routine", "title": "New Agent Routine Block", "languages": ["markdown"]},
            {"id": "toggle-routine", "title": "Toggle Routine Enabled/Paused", "languages": ["markdown"]},
        ],
        "inspectors": [
            {"id": "inspect-routines-table", "title": "Inspect All Routines Overview", "languages": ["markdown"]},
            {"id": "inspect-routine-kv", "title": "Validate & Inspect Routine", "languages": ["markdown"]},
        ],
    },
    "options": [],
})
print(json.dumps({"plugins_dir": str(root), "plugins": plugins, "errors": []}, ensure_ascii=True))
"#,
        )
        .arg(repo_root)
        .output()
        .expect("run python3 tomllib parser");
    assert!(
        py_out.status.success(),
        "failed to parse plugin manifests: {}",
        String::from_utf8_lossy(&py_out.stderr)
    );
    let report: PluginDiscoveryReportDto =
        serde_json::from_slice(&py_out.stdout).expect("deserialize PluginDiscoveryReportDto");
    assert_eq!(report.plugins.len(), 14, "expected 14 real+ahub plugins");

    let mut mgr = PluginManagerState::default();
    mgr.apply_discovery_report(&report);
    assert_eq!(mgr.catalog.len(), 14);

    // Verify Chinese localization coverage for all 14 plugins & their real manifest options/actions.
    for item in &mgr.catalog {
        let p = &item.summary;
        let (zh_title, zh_desc) =
            localized_plugin_title_and_desc(&p.id, &p.name, p.description.as_deref(), true);
        assert!(
            zh_title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) || p.id == "piclist",
            "plugin `{}` title not localized in ZhCn: {zh_title}",
            p.id
        );
        assert!(
            zh_desc
                .as_deref()
                .unwrap_or("")
                .chars()
                .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
            "plugin `{}` desc not localized in ZhCn",
            p.id
        );
        for opt in &item.options {
            let (zh_l, zh_d, _) = localized_plugin_option_meta(&p.id, opt, true);
            assert!(
                zh_l.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) || opt.key == "api_key",
                "plugin `{}` option `{}` label not localized: {zh_l}",
                p.id,
                opt.key
            );
            assert!(
                zh_d.as_deref()
                    .unwrap_or("")
                    .chars()
                    .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "plugin `{}` option `{}` desc not localized",
                p.id,
                opt.key
            );
        }
        for cmd in &p.contributes.commands {
            let meta = localized_plugin_action_meta(
                &p.id,
                PluginSlot::Command,
                &cmd.id,
                &cmd.title,
                &cmd.languages,
                None,
                true,
            );
            assert!(
                meta.title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "plugin `{}` command `{}` not localized: {}",
                p.id,
                cmd.id,
                meta.title
            );
        }
    }

    // Verify quick-excerpt is excluded from in-app Command Palette and block overflow plugin menu.
    let palette_items = mynote_desktop::workbench_overlays::build_command_palette_entries(
        mynote_desktop::prefs::Locale::ZhCn,
        Some("markdown"),
        false,
        false,
        &mgr.catalog,
    );
    assert!(
        palette_items
            .iter()
            .all(|e| e.id != "cmd-quick-excerpt" && !e.id.starts_with("plugin-quick-excerpt-")),
        "quick-excerpt must not appear in in-app Command Palette"
    );
    let menu_groups = mynote_desktop::workbench_panels::build_block_plugin_menu_groups(
        mynote_desktop::prefs::Locale::ZhCn,
        "markdown",
        false,
        false,
        &mgr.catalog,
    );
    assert!(
        menu_groups.groups.iter().all(|g| g.plugin_id != "quick-excerpt"),
        "quick-excerpt must not appear in in-app block overflow Plugins submenu"
    );

    // Open PluginsManager modal and assert panel bounds fit cleanly inside the main window.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(OpenPluginsDialog), cx);
    });
    vcx.run_until_parked();
    draw_main(vcx);

    let pm_bounds = vcx
        .debug_bounds("plugin-manager-panel")
        .expect("plugin-manager-panel bounds");
    assert!(
        pm_bounds.size.width > px(400.0) && pm_bounds.size.height > px(300.0),
        "plugin-manager-panel too small: {pm_bounds:?}"
    );
    assert!(
        pm_bounds.left() >= main_bounds.left()
            && pm_bounds.right() <= main_bounds.right()
            && pm_bounds.top() >= main_bounds.top()
            && pm_bounds.bottom() <= main_bounds.bottom(),
        "plugin-manager-panel overflows main window: {pm_bounds:?}"
    );

    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    vcx.run_until_parked();

    // 4. Feature 2 (Single-Block Reader Mode) & Feature 4 (Excerpt to default buffer).
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleReaderMode), cx);
    });
    vcx.run_until_parked();
    draw_main(vcx);
    vcx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader_block_id(),
            Some("blk-md-1"),
            "ToggleReaderMode must target a single standard block"
        );
    });
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    vcx.run_until_parked();
    draw_main(vcx);
    vcx.update(|window, cx| {
        assert_eq!(view.read(cx).reader_block_id(), None);
        view.update(cx, |this, cx| {
            this.open_reader_for_block("blk-vault-1", window, cx);
        });
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader_block_id(),
            None,
            "open_reader_for_block must refuse locked Tier 2 blocks"
        );
    });

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.apply_shell_command_from_bus(
                ShellCommand::QuickExcerpt("来自全局热键的摘录内容".to_string()),
                window,
                cx,
            );
        });
    });
    vcx.run_until_parked();

    // 4b. Embedded Quick Capture modal supports multi-line Enter + Cmd/Ctrl+Enter save.
    let save_chord = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.open_quick_capture_from_shell(false, window, cx);
        });
    });
    vcx.run_until_parked();
    draw_main(vcx);
    vcx.simulate_keystrokes("f i r s t enter s e c o n d");
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(*view.read(cx).active_modal(), ActiveModal::QuickCapture);
        assert_eq!(view.read(cx).quick_capture_state().query, "first\nsecond");
    });
    vcx.simulate_keystrokes(save_chord);
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(
            *view.read(cx).active_modal(),
            ActiveModal::None,
            "Cmd/Ctrl+Enter in embedded Quick Capture modal must save and close"
        );
    });

    // 5. Standalone QuickCaptureFloatingView compact vs expanded geometry & outcomes.
    let finish_outcomes: Rc<RefCell<Vec<Option<(String, String)>>>> = Rc::new(RefCell::new(Vec::new()));
    let outcomes_cb = finish_outcomes.clone();
    let wb_for_qc = view.clone();
    let (_qc_root, qc_vcx) = cx.add_window_view(|window, cx| {
        apply_editorial_theme(ThemePreference::Light, Some(window), cx);
        let qv = cx.new(|cx| {
            QuickCaptureFloatingView::new(
                wb_for_qc,
                true,
                Rc::new(move |jump, _focus_lost, _, _| {
                    outcomes_cb.borrow_mut().push(jump);
                }),
                window,
                cx,
            )
        });
        Root::new(qv, window, cx).bg(gpui_kit::transparent_black())
    });
    qc_vcx.simulate_resize(size(px(652.0), px(420.0)));

    let draw_qc = |qc_vcx: &mut gpui_kit::VisualTestContext| {
        qc_vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    };

    qc_vcx.run_until_parked();
    draw_qc(qc_vcx);
    let compact_card = qc_vcx
        .debug_bounds("qc-floating-card")
        .expect("qc-floating-card compact bounds");
    assert!(
        compact_card.size.height < px(140.0),
        "empty floating Quick Capture card must be compact (<140px), got {:?}",
        compact_card.size
    );
    let leading_icon = qc_vcx
        .debug_bounds("qc-flt-leading-icon")
        .expect("qc-flt-leading-icon bounds");
    let input_wrap = qc_vcx
        .debug_bounds("qc-flt-input-wrap")
        .expect("qc-flt-input-wrap bounds");
    let trailing_meta = qc_vcx
        .debug_bounds("qc-flt-trailing-meta")
        .expect("qc-flt-trailing-meta bounds");
    assert!(
        (leading_icon.center().y - input_wrap.center().y).abs() <= px(1.5),
        "leading icon center y ({:?}) must align with single-line textarea center y ({:?})",
        leading_icon,
        input_wrap
    );
    assert!(
        (trailing_meta.center().y - input_wrap.center().y).abs() <= px(1.5),
        "trailing meta center y ({:?}) must align with single-line textarea center y ({:?})",
        trailing_meta,
        input_wrap
    );

    // Query matching seeded Tier-1 block expands the card downward.
    qc_vcx.update(|_window, cx| {
        view.update(cx, |wb, cx| {
            wb.set_quick_capture_query("LLMTranslate".to_string(), cx);
        });
    });
    qc_vcx.run_until_parked();
    draw_qc(qc_vcx);
    let expanded_card = qc_vcx
        .debug_bounds("qc-floating-card")
        .expect("qc-floating-card expanded bounds");
    assert!(
        expanded_card.size.height > compact_card.size.height + px(80.0)
            && expanded_card.size.height > px(160.0),
        "floating Quick Capture card must expand when showing hits (compact={:?}, expanded={:?})",
        compact_card.size,
        expanded_card.size
    );

    // Pressing Down selects the search hit, then pressing Enter emits Some((buf_id, blk_id)).
    qc_vcx.simulate_keystrokes("down");
    qc_vcx.run_until_parked();
    qc_vcx.simulate_keystrokes("enter");
    qc_vcx.run_until_parked();
    assert_eq!(
        finish_outcomes.borrow().as_slice(),
        &[Some(("buf-1".to_string(), "blk-md-1".to_string()))],
        "Down + Enter on search hit must return jump target"
    );

    // Second floating window instance: typing multi-line text with Enter inserts a newline without
    // submitting; Up/Down move cursor across lines; Cmd/Ctrl+Enter saves and returns None.
    let outcomes_cb2 = finish_outcomes.clone();
    let wb_for_qc2 = view.clone();
    let (_qc_root2, qc_vcx2) = cx.add_window_view(|window, cx| {
        apply_editorial_theme(ThemePreference::Light, Some(window), cx);
        let qv = cx.new(|cx| {
            QuickCaptureFloatingView::new(
                wb_for_qc2,
                true,
                Rc::new(move |jump, _focus_lost, _, _| {
                    outcomes_cb2.borrow_mut().push(jump);
                }),
                window,
                cx,
            )
        });
        Root::new(qv, window, cx).bg(gpui_kit::transparent_black())
    });
    qc_vcx2.simulate_resize(size(px(652.0), px(480.0)));
    qc_vcx2.run_until_parked();
    draw_qc(qc_vcx2);

    qc_vcx2.simulate_keystrokes("l i n e 1 enter l i n e 2");
    qc_vcx2.run_until_parked();
    draw_qc(qc_vcx2);
    assert_eq!(
        finish_outcomes.borrow().len(),
        1,
        "plain Enter must insert a newline instead of submitting Quick Capture"
    );
    qc_vcx2.update(|_, cx| {
        assert_eq!(
            view.read(cx).quick_capture_state().query,
            "line1\nline2",
            "Quick Capture editor must preserve multi-line edits"
        );
    });

    // Moving cursor up to line 1 and inserting a character must edit line 1 (not be swallowed by list nav).
    qc_vcx2.simulate_keystrokes("up !");
    qc_vcx2.run_until_parked();
    qc_vcx2.update(|_, cx| {
        assert_eq!(
            view.read(cx).quick_capture_state().query,
            "line1!\nline2",
            "Up arrow inside multi-line Quick Capture must move cursor to previous line"
        );
    });

    qc_vcx2.simulate_keystrokes(save_chord);
    qc_vcx2.run_until_parked();
    assert_eq!(
        finish_outcomes.borrow().as_slice(),
        &[Some(("buf-1".to_string(), "blk-md-1".to_string())), None],
        "Cmd/Ctrl+Enter must save multi-line note and return None so main window stays hidden"
    );

    unsafe {
        std::env::remove_var("MYNOTE_DESKTOP_PREFS_PATH");
    }
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[gpui_kit::test]
async fn quick_excerpt_always_emits_feedback_on_success_and_failure(cx: &mut TestAppContext) {
    use gpui_kit::Styled as _;
    use mynote_desktop::daemon_workbench::QuickExcerptHudView;
    use mynote_desktop::platform_shell::{HudTone, ShellCommand};
    use std::cell::RefCell;
    use std::rc::Rc;

    let _env_guard = PREFS_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp_dir = std::env::temp_dir().join(format!(
        "mynote-qe-feedback-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).expect("create tmp dir");
    let prefs_path = tmp_dir.join("prefs.json");
    fs::write(
        &prefs_path,
        r#"{"theme":"light","vim_enabled":false,"window_hotkey":{"mode":"disabled"},"quick_capture_hotkey":{"mode":"disabled"},"hide_dock_icon":false,"locale":"zh_cn","default_buffer":"inbox"}"#,
    )
    .expect("write zh prefs");
    unsafe {
        std::env::set_var("MYNOTE_DESKTOP_PREFS_PATH", &prefs_path);
    }

    cx.update(|cx| {
        gpui_kit::init(cx);
        register_default_keybindings(cx);
    });

    let (shell_tx, mut shell_rx) = tokio::sync::mpsc::unbounded_channel::<ShellCommand>();
    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = tmp_dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        apply_editorial_theme(ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| {
            let mut v = DaemonWorkbenchView::new(data_dir, window, cx);
            v.set_shell_command_sender(shell_tx);
            v
        });
        *slot_init.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");
    vcx.simulate_resize(size(px(960.0), px(640.0)));

    // 1. Empty quick excerpt immediately emits Warning HUD feedback.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.apply_shell_command_from_bus(ShellCommand::QuickExcerpt("   ".to_string()), window, cx);
        });
    });
    match shell_rx.try_recv().expect("empty excerpt must emit HUD") {
        ShellCommand::ShowFloatingHud { tone, message } => {
            assert_eq!(tone, HudTone::Warning);
            assert!(
                message.contains("未检测到") || message.contains("No selected"),
                "unexpected empty excerpt HUD: {message}"
            );
        }
        other => panic!("unexpected shell command: {other:?}"),
    }

    // 2. Excerpting with no focused editable block emits Warning feedback.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.add_selection_to_default_buffer(window, cx);
        });
    });
    match shell_rx.try_recv().expect("unfocused excerpt must emit HUD") {
        ShellCommand::ShowFloatingHud { tone, message } => {
            assert_eq!(tone, HudTone::Warning);
            assert!(
                message.contains("未检测到") || message.contains("No selected"),
                "unexpected unfocused excerpt HUD: {message}"
            );
        }
        other => panic!("unexpected shell command: {other:?}"),
    }

    // 3. Unconnected background excerpt asynchronously emits Error HUD (never silent).
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.apply_shell_command_from_bus(
                ShellCommand::QuickExcerpt("来自测试的摘录片段".to_string()),
                window,
                cx,
            );
        });
    });
    let mut got_err = None;
    for _ in 0..80 {
        vcx.executor().advance_clock(std::time::Duration::from_millis(60));
        vcx.run_until_parked();
        if let Ok(cmd) = shell_rx.try_recv() {
            got_err = Some(cmd);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    match got_err.expect("unconnected excerpt must emit Error HUD") {
        ShellCommand::ShowFloatingHud { tone, message } => {
            assert_eq!(tone, HudTone::Error);
            assert!(
                message.contains("一键摘录失败"),
                "expected localized failure message, got: {message}"
            );
        }
        other => panic!("unexpected shell command: {other:?}"),
    }

    // 4. Floating HUD pill renders pill and status dot for Success, Warning, and Error tones.
    let hud_slot: Rc<RefCell<Option<Entity<QuickExcerptHudView>>>> = Rc::new(RefCell::new(None));
    let hud_slot_init = hud_slot.clone();
    let (_hud_root, hud_vcx) = cx.add_window_view(|window, cx| {
        apply_editorial_theme(ThemePreference::Light, Some(window), cx);
        let hv = cx.new(|_| QuickExcerptHudView::new(HudTone::Success, "已摘录".to_string()));
        *hud_slot_init.borrow_mut() = Some(hv.clone());
        Root::new(hv, window, cx).bg(gpui_kit::transparent_black())
    });
    let hv = hud_slot.borrow().clone().expect("hud view");
    hud_vcx.simulate_resize(size(px(460.0), px(84.0)));

    for (tone, msg, dot_selector) in [
        (
            HudTone::Success,
            "已摘录至「inbox」（rust）",
            "qe-hud-dot-success",
        ),
        (HudTone::Warning, "未检测到选中文本", "qe-hud-dot-warning"),
        (
            HudTone::Error,
            "一键摘录失败：本地后台服务未连接",
            "qe-hud-dot-error",
        ),
    ] {
        hud_vcx.update(|window, cx| {
            hv.update(cx, |v, cx| v.set_feedback(tone, msg.to_string(), cx));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let pill = hud_vcx
            .debug_bounds("qe-hud-pill")
            .expect("qe-hud-pill must render");
        let dot = hud_vcx.debug_bounds(dot_selector).expect("tone dot must render");
        assert!(pill.size.width > px(0.0) && pill.size.height > px(0.0));
        assert!(dot.size.width > px(0.0) && dot.size.height > px(0.0));
    }

    unsafe {
        std::env::remove_var("MYNOTE_DESKTOP_PREFS_PATH");
    }
    let _ = fs::remove_dir_all(&tmp_dir);
}
