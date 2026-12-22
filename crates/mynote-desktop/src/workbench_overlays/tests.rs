use super::*;
use gpui_kit::component::Root;
use gpui_kit::{Modifiers, point, size};

struct PaletteHoverHarness {
    state: CommandPaletteState,
}

impl Render for PaletteHoverHarness {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(render_command_palette_modal(
            &self.state,
            Locale::ZhCn,
            CommandPaletteActions::default(),
            cx,
        ))
    }
}

struct SingleLineTooltipHarness;

impl Render for SingleLineTooltipHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .id("short-tip-trigger")
                .debug_selector(|| "short-tip-trigger".to_string())
                .w(px(120.0))
                .h(px(32.0))
                .tooltip_show_delay(COMMAND_TOOLTIP_SHOW_DELAY)
                .tooltip(|window, cx| {
                    build_command_description_tooltip("".into(), "短".into(), None, window, cx)
                }),
        )
    }
}

#[gpui_kit::test]
async fn command_tooltip_wraps_long_cjk_description_and_command_palette_attaches_only_to_described_rows(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    // Measure a 1-line compact tooltip first to establish baseline height.
    let (_, short_vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|_| SingleLineTooltipHarness);
        Root::new(v, window, cx)
    });
    short_vcx.simulate_resize(size(px(800.0), px(600.0)));
    short_vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let short_pt = short_vcx
        .debug_bounds("short-tip-trigger")
        .expect("short trigger bounds")
        .center();
    short_vcx.simulate_mouse_move(short_pt, None, Modifiers::default());
    short_vcx
        .executor()
        .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(30));
    short_vcx.run_until_parked();
    short_vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let short_bounds = short_vcx
        .debug_bounds("cmd-desc-tooltip")
        .expect("short tooltip bounds");

    // Now render CommandPalette with a long CJK plugin entry + a builtin entry without subtitle.
    let entries = vec![
        CommandPaletteEntry {
            id: "plugin-query-runner-command-run-http".into(),
            group: "插件".into(),
            title: "发送 HTTP 请求并在下方插入响应".into(),
            subtitle: Some("执行块内 HTTP 请求（默认防 SSRF 拦截内网）并在当前块下方插入响应结果块。".into()),
            plugin_tag: Some("查询执行器 · 命令".into()),
            search_keywords: String::new(),
            shortcut: None,
            badge: None,
            disabled_reason: None,
            action: CommandPaletteAction::InvokePlugin {
                plugin_id: "query-runner".into(),
                slot: PluginSlot::Command,
                action_id: "run-http".into(),
                requires_vault: false,
            },
        },
        CommandPaletteEntry {
            id: "plugin-calc-command-eval-replace".into(),
            group: "插件".into(),
            title: "求值并写回表达式结果".into(),
            subtitle: Some("计算当前块中的变量与表达式，并在行尾写回/更新求值结果。".into()),
            plugin_tag: Some("计算器 · 改写".into()),
            search_keywords: String::new(),
            shortcut: None,
            badge: None,
            disabled_reason: Some("Vault 已锁定".into()),
            action: CommandPaletteAction::InvokePlugin {
                plugin_id: "calc".into(),
                slot: PluginSlot::Command,
                action_id: "eval-replace".into(),
                requires_vault: true,
            },
        },
        CommandPaletteEntry {
            id: "cmd-new-block".into(),
            group: "内置".into(),
            title: "新建块".into(),
            subtitle: None,
            plugin_tag: None,
            search_keywords: String::new(),
            shortcut: Some("⌘↵".into()),
            badge: None,
            disabled_reason: None,
            action: CommandPaletteAction::NewBlock,
        },
    ];

    let (_, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|_| PaletteHoverHarness {
            state: CommandPaletteState {
                query: String::new(),
                selected_index: 0,
                entries,
            },
        });
        Root::new(v, window, cx)
    });
    vcx.simulate_resize(size(px(900.0), px(680.0)));
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let plugin_pt = vcx
        .debug_bounds("cmd-row:plugin-query-runner-command-run-http")
        .expect("plugin command row bounds")
        .center();
    vcx.simulate_mouse_move(plugin_pt, None, Modifiers::default());
    vcx.executor()
        .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(30));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let long_bounds = vcx
        .debug_bounds("cmd-desc-tooltip")
        .expect("plugin command tooltip should appear in command palette");
    assert!(
        long_bounds.size.width <= px(COMMAND_TOOLTIP_MAX_WIDTH),
        "long tooltip width must stay within max width, got {:?}",
        long_bounds.size
    );
    assert!(
        long_bounds.size.height > short_bounds.size.height * 1.8,
        "long CJK tooltip should wrap across multiple lines: long={:?} vs short={:?}",
        long_bounds.size,
        short_bounds.size
    );

    // Move to builtin row without subtitle: tooltip must disappear and stay absent
    vcx.simulate_mouse_move(point(px(4.0), px(4.0)), None, Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let builtin_pt = vcx
        .debug_bounds("cmd-row:cmd-new-block")
        .expect("builtin row bounds")
        .center();
    vcx.simulate_mouse_move(builtin_pt, None, Modifiers::default());
    vcx.executor()
        .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(50));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        vcx.debug_bounds("cmd-desc-tooltip").is_none(),
        "builtin row without subtitle must not show a redundant tooltip"
    );

    // Disabled plugin row still reveals its full tooltip (including disabled reason) on hover
    let disabled_pt = vcx
        .debug_bounds("cmd-row:plugin-calc-command-eval-replace")
        .expect("disabled plugin row bounds")
        .center();
    vcx.simulate_mouse_move(disabled_pt, None, Modifiers::default());
    vcx.executor()
        .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(30));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        vcx.debug_bounds("cmd-desc-tooltip").is_some(),
        "disabled plugin row with subtitle/reason must still show tooltip on hover"
    );
}

struct VaultHintModalHarness {
    mode: VaultBlockHintMode,
    locale: Locale,
    input: Entity<InputState>,
}

impl Render for VaultHintModalHarness {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(render_vault_block_hint_modal(
            &self.mode,
            &self.input,
            self.locale,
            None,
            None,
            cx,
        ))
    }
}

#[gpui_kit::test]
fn vault_block_hint_modal_renders_all_modes_and_locales(cx: &mut gpui_kit::TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    for locale in [Locale::ZhCn, Locale::En] {
        for mode in [
            VaultBlockHintMode::CreateNew { after_id: None },
            VaultBlockHintMode::LockExisting {
                block_id: "blk-1".to_string(),
            },
            VaultBlockHintMode::EditHint {
                block_id: "blk-1".to_string(),
            },
        ] {
            let (_, vcx) = cx.add_window_view(|window, cx| {
                let input = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(t(locale).block_lock_modal_hint_placeholder)
                });
                let v = cx.new(|_| VaultHintModalHarness { mode, locale, input });
                Root::new(v, window, cx)
            });
            vcx.simulate_resize(size(px(800.0), px(600.0)));
            vcx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    }
}
