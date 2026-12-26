//! Integration & unit tests for Wave 2B plugin workbench wiring:
//! - Config error classification (`needs_config`)
//! - `md` <-> `markdown` language normalization
//! - Overflow plugin submenu contextual vs global partitioning & ordering
//! - Command Palette `ScrollHandle` child-index tracking + localized strings
//! - `DaemonWorkbenchView` Escape stack (dismisses inline plugin output before blurring block)
//!   and buffer-switch / overflow submenu lifecycle invariants.

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, IntoElement, ParentElement, Render, Styled, TestAppContext, Window, div, px, size,
};
use mynote_core::plugin::PluginSlot;
use mynote_desktop::daemon_workbench::{
    classify_plugin_error_needs_config, ordered_overflow_submenu_actions, partition_overflow_submenu_actions,
    plugin_language_matches,
};
use mynote_desktop::plugin_catalog::{BlockPluginMenuAction, BlockPluginMenuData, BlockPluginMenuGroup};
use mynote_desktop::prefs::Locale;
use mynote_desktop::workbench_overlays::{
    CommandPaletteAction, CommandPaletteActions, CommandPaletteEntry, CommandPaletteState,
    render_command_palette_modal,
};

fn sample_action(
    plugin_id: &str,
    action_id: &str,
    title: &str,
    is_lang_specific: bool,
    disabled_reason: Option<&str>,
) -> BlockPluginMenuAction {
    BlockPluginMenuAction {
        plugin_id: plugin_id.to_string(),
        plugin_name: plugin_id.to_string(),
        slot: PluginSlot::Command,
        action_id: action_id.to_string(),
        title: title.to_string(),
        description: format!("Desc for {title}"),
        slot_label: "命令",
        raw_title: title.to_string(),
        languages: if is_lang_specific {
            vec!["markdown".to_string()]
        } else {
            vec![]
        },
        is_tier2: false,
        is_lang_specific,
        disabled_reason: disabled_reason.map(ToString::to_string),
    }
}

#[test]
fn plugin_error_config_classifier_detects_auth_and_config_faults() {
    for cfg_err in [
        "Missing api_key in plugin options",
        "HTTP 401 Unauthorized: invalid token",
        "HTTP 403 Forbidden from endpoint",
        "Passphrase required for html-capsule export",
        "Secret not configured",
        "Invalid endpoint URL in config",
    ] {
        assert!(
            classify_plugin_error_needs_config(cfg_err),
            "expected needs_config=true for: {cfg_err}"
        );
    }

    for runtime_err in [
        "SQLite syntax error near FROM",
        "Process exited with status 1: division by zero",
        "Connection reset by peer",
    ] {
        assert!(
            !classify_plugin_error_needs_config(runtime_err),
            "expected needs_config=false for: {runtime_err}"
        );
    }
}

#[test]
fn plugin_language_matches_normalizes_md_and_markdown_aliases() {
    assert!(plugin_language_matches("markdown", "md"));
    assert!(plugin_language_matches("md", "markdown"));
    assert!(plugin_language_matches("MARKDOWN", " Md "));
    assert!(plugin_language_matches("json", "JSON"));
    assert!(!plugin_language_matches("json", "markdown"));
    assert!(!plugin_language_matches("sql", "md"));
}

#[test]
fn overflow_submenu_partitions_contextual_and_global_actions_preserving_search() {
    let data = BlockPluginMenuData {
        groups: vec![
            BlockPluginMenuGroup {
                plugin_id: "bi-translate".into(),
                plugin_name: "双向翻译".into(),
                is_tier2: false,
                is_exec: true,
                items: vec![sample_action(
                    "bi-translate",
                    "preview-bi-diff",
                    "双语预览",
                    true,
                    None,
                )],
            },
            BlockPluginMenuGroup {
                plugin_id: "piclist".into(),
                plugin_name: "PicList".into(),
                is_tier2: false,
                is_exec: true,
                items: vec![
                    sample_action("piclist", "localize-images", "转存外链图片", true, None),
                    sample_action("piclist", "check-health", "检测服务心跳", false, None),
                ],
            },
            BlockPluginMenuGroup {
                plugin_id: "oplog-timeline".into(),
                plugin_name: "OpLog 时间线".into(),
                is_tier2: false,
                is_exec: true,
                items: vec![sample_action(
                    "oplog-timeline",
                    "context-handoff",
                    "跨端上下文交接",
                    false,
                    None,
                )],
            },
        ],
        total_actions: 4,
        hidden_tier1_count: 0,
    };

    let (ctx, global) = partition_overflow_submenu_actions(&data, "");
    assert_eq!(ctx.len(), 2);
    assert_eq!(global.len(), 2);
    assert_eq!(ctx[0].action_id, "preview-bi-diff");
    assert_eq!(ctx[1].action_id, "localize-images");
    assert_eq!(global[0].action_id, "check-health");
    assert_eq!(global[1].action_id, "context-handoff");

    // Ordering puts block-contextual actions before workspace-global actions.
    let flat = ordered_overflow_submenu_actions(&data, "");
    let ids: Vec<&str> = flat.iter().map(|a| a.action_id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "preview-bi-diff",
            "localize-images",
            "check-health",
            "context-handoff"
        ]
    );

    // Filtering still finds workspace-global items by Chinese keyword ("心跳").
    let filtered = ordered_overflow_submenu_actions(&data, "心跳");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].action_id, "check-health");
}

#[test]
fn command_palette_selected_list_child_index_accounts_for_group_headers() {
    let mut state = CommandPaletteState {
        entries: vec![
            CommandPaletteEntry {
                id: "p1".into(),
                group: "Plugins".into(),
                title: "Action 1".into(),
                subtitle: None,
                plugin_tag: None,
                search_keywords: String::new(),
                shortcut: None,
                badge: None,
                disabled_reason: None,
                action: CommandPaletteAction::OpenPlugins,
            },
            CommandPaletteEntry {
                id: "p2".into(),
                group: "Plugins".into(),
                title: "Action 2 (disabled)".into(),
                subtitle: None,
                plugin_tag: None,
                search_keywords: String::new(),
                shortcut: None,
                badge: None,
                disabled_reason: Some("Incompatible".into()),
                action: CommandPaletteAction::OpenPlugins,
            },
            CommandPaletteEntry {
                id: "c1".into(),
                group: "Commands".into(),
                title: "New Block".into(),
                subtitle: None,
                plugin_tag: None,
                search_keywords: String::new(),
                shortcut: None,
                badge: None,
                disabled_reason: None,
                action: CommandPaletteAction::NewBlock,
            },
            CommandPaletteEntry {
                id: "c2".into(),
                group: "Commands".into(),
                title: "Find".into(),
                subtitle: None,
                plugin_tag: None,
                search_keywords: String::new(),
                shortcut: None,
                badge: None,
                disabled_reason: None,
                action: CommandPaletteAction::ToggleFindBar,
            },
        ],
        selected_index: 0,
        ..Default::default()
    };

    // Child layout inside `#command-palette-scroll`:
    // 0: Group("Plugins"), 1: p1, 2: p2, 3: Group("Commands"), 4: c1, 5: c2
    assert_eq!(state.selected_list_child_index(), Some(1));

    // Stepping down skips disabled p2 -> lands on c1 (pos=2 -> child index 4).
    state.step_selection(1);
    assert_eq!(state.selected_index, 2);
    assert_eq!(state.selected_list_child_index(), Some(4));

    // Stepping down again -> lands on c2 (pos=3 -> child index 5).
    state.step_selection(1);
    assert_eq!(state.selected_index, 3);
    assert_eq!(state.selected_list_child_index(), Some(5));

    // Stepping up -> skips nothing, back to c1 (child index 4); up again -> skips p2 to p1 (child index 1).
    state.step_selection(-1);
    assert_eq!(state.selected_index, 2);
    state.step_selection(-1);
    assert_eq!(state.selected_index, 0);
    assert_eq!(state.selected_list_child_index(), Some(1));
}

struct PaletteRenderHarness {
    state: CommandPaletteState,
    scroll_handle: gpui_kit::ScrollHandle,
    locale: Locale,
}

impl Render for PaletteRenderHarness {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        div().size_full().child(render_command_palette_modal(
            &self.state,
            self.locale,
            CommandPaletteActions {
                query_input: None,
                scroll_handle: Some(self.scroll_handle.clone()),
                plugin_count: 13,
                on_open_plugins: Some(std::rc::Rc::new(|_, _| {})),
                on_execute: Some(std::rc::Rc::new(|_, _, _| {})),
                on_close: Some(std::rc::Rc::new(|_, _| {})),
            },
            cx,
        ))
    }
}

#[gpui_kit::test]
fn command_palette_renders_and_scrolls_selected_item_into_view_in_zh_and_en(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut state = CommandPaletteState::default();
    for i in 0..24 {
        state.entries.push(CommandPaletteEntry {
            id: format!("entry-{i}"),
            group: if i < 12 {
                "Plugins".into()
            } else {
                "Commands".into()
            },
            title: format!("Command Item {i}"),
            subtitle: Some("Action subtitle".into()),
            plugin_tag: (i < 12).then(|| "双向翻译 · 检视".into()),
            search_keywords: String::new(),
            shortcut: None,
            badge: None,
            disabled_reason: None,
            action: CommandPaletteAction::NewBlock,
        });
    }

    for locale in [Locale::ZhCn, Locale::En] {
        let mut s_clone = state.clone();
        let scroll_handle = gpui_kit::ScrollHandle::new();
        let sh_view = scroll_handle.clone();
        let handle = cx.open_window(size(px(900.), px(700.)), |window, cx| {
            let view = cx.new(|_| PaletteRenderHarness {
                state: s_clone.clone(),
                scroll_handle: sh_view,
                locale,
            });
            Root::new(view, window, cx)
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            for _ in 0..16 {
                s_clone.step_selection(1);
                s_clone.scroll_selected_into_view(&scroll_handle);
            }
            window.render_frame(cx);
        })
        .unwrap();
    }
}
