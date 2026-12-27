use super::*;

#[derive(Clone, Default)]
pub struct AppearancePopoverActions {
    pub default_buffer_input: Option<Entity<InputState>>,
    pub on_save_default_buffer: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_set_theme: Option<Rc<dyn Fn(ThemePreference, &mut Window, &mut App)>>,
    pub on_set_palette: Option<Rc<dyn Fn(ThemePalette, &mut Window, &mut App)>>,
    pub on_set_locale: Option<Rc<dyn Fn(Locale, &mut Window, &mut App)>>,
    pub on_set_line_numbers: Option<Rc<dyn Fn(LineNumberMode, &mut Window, &mut App)>>,
    pub on_toggle_vim: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_set_hotkey: Option<Rc<dyn Fn(HotkeyPreset, &mut Window, &mut App)>>,
    pub recording_hotkey_slot: Option<GlobalHotkeySlot>,
    pub on_toggle_record_hotkey: Option<Rc<dyn Fn(GlobalHotkeySlot, &mut Window, &mut App)>>,
    pub on_set_global_hotkey:
        Option<Rc<dyn Fn(GlobalHotkeySlot, GlobalHotkeyBinding, &mut Window, &mut App)>>,
    pub on_copy_cli_command: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_toggle_hide_dock: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_diagnostics: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_open_shortcuts: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_open_plugins: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_open_devices: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

pub fn render_appearance_popover(
    prefs: &DesktopPrefs,
    actions: AppearancePopoverActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(prefs.locale);

    let on_sys = actions.on_set_theme.clone();
    let on_light = actions.on_set_theme.clone();
    let on_dark = actions.on_set_theme.clone();
    let on_warm = actions.on_set_palette.clone();
    let on_quartz = actions.on_set_palette.clone();
    let on_zh = actions.on_set_locale.clone();
    let on_en = actions.on_set_locale.clone();
    let on_ln_code = actions.on_set_line_numbers.clone();
    let on_ln_all = actions.on_set_line_numbers.clone();
    let on_ln_off = actions.on_set_line_numbers.clone();
    let on_vim = actions.on_toggle_vim.clone();
    let on_dock = actions.on_toggle_hide_dock.clone();
    let _ = (
        &actions.on_set_hotkey,
        &actions.on_toggle_diagnostics,
        &actions.on_open_shortcuts,
        &actions.on_open_plugins,
        &actions.on_open_devices,
    );
    let on_close = actions.on_close.clone();
    let close_bg = actions.on_close.clone();

    let appearance_group = div()
        .flex()
        .flex_col()
        .gap(px(GAP_ROW_PX))
        // Theme segmented row (inset pill track, right-aligned)
        .child(
            div()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_size(px(SIZE_UI))
                        .line_height(relative(LH_UI))
                        .text_color(pal.text_secondary)
                        .child(s.theme_label),
                )
                .child({
                    let seg = |id: &'static str,
                               label: &'static str,
                               active: bool,
                               target: ThemePreference,
                               cb: Option<Rc<dyn Fn(ThemePreference, &mut Window, &mut App)>>| {
                        ui_segmented_item(id, label, active, true, &pal).on_click(
                            move |_, window, cx| {
                                if let Some(ref f) = cb {
                                    f(target, window, cx);
                                }
                            },
                        )
                    };
                    ui_segmented_track(true, &pal)
                        .child(seg(
                            "theme-sys",
                            s.theme_system,
                            prefs.theme == ThemePreference::System,
                            ThemePreference::System,
                            on_sys,
                        ))
                        .child(seg(
                            "theme-light",
                            s.theme_light,
                            prefs.theme == ThemePreference::Light,
                            ThemePreference::Light,
                            on_light,
                        ))
                        .child(seg(
                            "theme-dark",
                            s.theme_dark,
                            prefs.theme == ThemePreference::Dark,
                            ThemePreference::Dark,
                            on_dark,
                        ))
                }),
        )
        // Color tone palette segmented row (Warm Alabaster vs Cool Quartz)
        .child(
            div()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_size(px(SIZE_UI))
                        .line_height(relative(LH_UI))
                        .text_color(pal.text_secondary)
                        .child(s.palette_label),
                )
                .child({
                    let p_seg = |id: &'static str,
                                 label: &'static str,
                                 dot_color: gpui_kit::Hsla,
                                 active: bool,
                                 target: ThemePalette,
                                 cb: Option<Rc<dyn Fn(ThemePalette, &mut Window, &mut App)>>| {
                        ui_segmented_item_with_dot(id, dot_color, label, active, true, &pal)
                            .on_click(move |_, window, cx| {
                                if let Some(ref f) = cb {
                                    f(target, window, cx);
                                }
                            })
                    };
                    let warm_dot = gpui_kit::Hsla::from(gpui_kit::rgb(0x8F5100));
                    let quartz_dot = gpui_kit::Hsla::from(gpui_kit::rgb(0x2563EB));
                    ui_segmented_track(true, &pal)
                        .child(p_seg(
                            "palette-warm",
                            s.palette_warm,
                            warm_dot,
                            prefs.palette == ThemePalette::EditorialWarm,
                            ThemePalette::EditorialWarm,
                            on_warm,
                        ))
                        .child(p_seg(
                            "palette-quartz",
                            s.palette_quartz,
                            quartz_dot,
                            prefs.palette == ThemePalette::QuartzCool,
                            ThemePalette::QuartzCool,
                            on_quartz,
                        ))
                }),
        )
        // Language row (matching inset pill track)
        .child(
            div()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_size(px(SIZE_UI))
                        .line_height(relative(LH_UI))
                        .text_color(pal.text_secondary)
                        .child(s.lang_label),
                )
                .child({
                    let seg =
                        |id: &'static str,
                         label: &'static str,
                         active: bool,
                         target: Locale,
                         cb: Option<Rc<dyn Fn(Locale, &mut Window, &mut App)>>| {
                            ui_segmented_item(id, label, active, true, &pal).on_click(move |_, window, cx| {
                                if let Some(ref f) = cb {
                                    f(target, window, cx);
                                }
                            })
                        };
                    ui_segmented_track(true, &pal)
                        .child(seg(
                            "locale-zh",
                            "中文",
                            prefs.locale == Locale::ZhCn,
                            Locale::ZhCn,
                            on_zh,
                        ))
                        .child(seg(
                            "locale-en",
                            "English",
                            prefs.locale == Locale::En,
                            Locale::En,
                            on_en,
                        ))
                }),
        )
        // Line numbers segmented row (Code / All / Off)
        .child(
            div()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_size(px(SIZE_UI))
                        .line_height(relative(LH_UI))
                        .text_color(pal.text_secondary)
                        .child(s.prefs_line_numbers),
                )
                .child({
                    let seg = |id: &'static str,
                               label: &'static str,
                               active: bool,
                               target: LineNumberMode,
                               cb: Option<Rc<dyn Fn(LineNumberMode, &mut Window, &mut App)>>| {
                        ui_segmented_item(id, label, active, true, &pal).on_click(
                            move |_, window, cx| {
                                if let Some(ref f) = cb {
                                    f(target, window, cx);
                                }
                            },
                        )
                    };
                    ui_segmented_track(true, &pal)
                        .child(seg(
                            "ln-code",
                            s.prefs_line_numbers_code,
                            prefs.line_numbers == LineNumberMode::CodeOnly,
                            LineNumberMode::CodeOnly,
                            on_ln_code,
                        ))
                        .child(seg(
                            "ln-all",
                            s.prefs_line_numbers_all,
                            prefs.line_numbers == LineNumberMode::All,
                            LineNumberMode::All,
                            on_ln_all,
                        ))
                        .child(seg(
                            "ln-off",
                            s.prefs_line_numbers_off,
                            prefs.line_numbers == LineNumberMode::Off,
                            LineNumberMode::Off,
                            on_ln_off,
                        ))
                }),
        )
        // Vim mode
        .child(
            div()
                .min_h(px(26.0))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(SIZE_UI))
                        .line_height(relative(LH_UI))
                        .text_color(pal.text_secondary)
                        .child(s.topbar_vim),
                )
                .child(
                    Switch::new("prefs-vim-switch")
                        .checked(prefs.vim_enabled)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_vim {
                                cb(window, cx);
                            }
                        }),
                ),
        );

    let capture_group = div()
        .flex()
        .flex_col()
        .gap(px(GAP_ROW_PX))
        // Default Quick-Capture / Excerpt Notebook (compact inline row)
        .child({
            let on_save_buf = actions.on_save_default_buffer.clone();
            div()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(SIZE_UI))
                        .line_height(relative(LH_UI))
                        .text_color(pal.text_secondary)
                        .child(s.prefs_default_buffer_label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .debug_selector(|| "prefs-default-buffer-input".to_string())
                                .w(px(124.0))
                                .when_some(actions.default_buffer_input.clone(), |el, inp| {
                                    el.child(Input::new(&inp).small().cleanable(false))
                                })
                                .when(actions.default_buffer_input.is_none(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(SIZE_CAPTION))
                                            .line_height(relative(LH_UI))
                                            .text_color(pal.text)
                                            .child(prefs.effective_default_buffer()),
                                    )
                                }),
                        )
                        .child(
                            UiButton::new("prefs-save-default-buf")
                                .debug_selector(|| "prefs-default-buffer-save".to_string())
                                .secondary()
                                .compact()
                                .label(s.common_save)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_save_buf {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                )
        })
        // Global hotkeys: interactive click-to-record on macOS/Windows; copyable CLI commands on Linux/Wayland.
        .when(cfg!(any(target_os = "macos", target_os = "windows")), |el| {
            let render_hotkey_row = |slot: GlobalHotkeySlot,
                                     label: &'static str,
                                     rec_id: &'static str,
                                     clear_id: &'static str,
                                     reset_id: &'static str| {
                let binding = prefs.effective_hotkey(slot);
                let default_binding = GlobalHotkeyBinding::default_for_slot(slot);
                let is_recording = actions.recording_hotkey_slot == Some(slot);
                let on_toggle = actions.on_toggle_record_hotkey.clone();
                let on_clear = actions.on_set_global_hotkey.clone();
                let on_reset = actions.on_set_global_hotkey.clone();
                let rec_label = if is_recording {
                    s.prefs_hotkey_recording.to_string()
                } else {
                    binding.display_label(DesktopOs::current(), prefs.locale)
                };

                div()
                    .min_h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(SIZE_UI))
                            .line_height(relative(LH_UI))
                            .text_color(pal.text_secondary)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(binding != default_binding, |row| {
                                row.child(
                                    UiButton::new(reset_id)
                                        .ghost()
                                        .compact()
                                        .label(s.prefs_hotkey_reset)
                                        .on_click(move |_, window, cx| {
                                            if let Some(ref cb) = on_reset {
                                                cb(slot, default_binding, window, cx);
                                            }
                                        }),
                                )
                            })
                            .child(
                                UiButton::new(rec_id)
                                    .debug_selector(move || format!("prefs-{rec_id}"))
                                    .tone(if is_recording {
                                        ActionTone::Primary
                                    } else {
                                        ActionTone::Secondary
                                    })
                                    .compact()
                                    .label(rec_label)
                                    .tooltip(s.prefs_hotkey_click_hint)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = on_toggle {
                                            cb(slot, window, cx);
                                        }
                                    }),
                            )
                            .when(!binding.is_disabled(), |row| {
                                row.child(
                                    div().mr(px(-5.0)).child(
                                        UiButton::new(clear_id)
                                            .ghost()
                                            .compact()
                                            .icon(IconName::X)
                                            .tooltip(s.prefs_hotkey_disable)
                                            .on_click(move |_, window, cx| {
                                                if let Some(ref cb) = on_clear {
                                                    cb(slot, GlobalHotkeyBinding::Disabled, window, cx);
                                                }
                                            }),
                                    ),
                                )
                            }),
                    )
            };

            el.child(render_hotkey_row(
                GlobalHotkeySlot::ToggleWindow,
                s.prefs_global_hotkey,
                "hk-rec-window",
                "hk-clear-window",
                "hk-reset-window",
            ))
            .child(render_hotkey_row(
                GlobalHotkeySlot::QuickCapture,
                s.prefs_quick_capture_hotkey,
                "hk-rec-qc",
                "hk-clear-qc",
                "hk-reset-qc",
            ))
            .child(render_hotkey_row(
                GlobalHotkeySlot::QuickExcerpt,
                s.prefs_quick_excerpt_hotkey,
                "hk-rec-qe",
                "hk-clear-qe",
                "hk-reset-qe",
            ))
        })
        .when(cfg!(not(any(target_os = "macos", target_os = "windows"))), |el| {
            let on_copy_win = actions.on_copy_cli_command.clone();
            let on_copy_qc = actions.on_copy_cli_command.clone();
            let on_copy_qe = actions.on_copy_cli_command.clone();
            el.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(SIZE_UI))
                            .line_height(relative(LH_UI))
                            .text_color(pal.text_secondary)
                            .child(s.prefs_global_hotkey),
                    )
                    .child(
                        UiButton::new("hk-copy-activate-cmd")
                            .debug_selector(|| "prefs-hk-copy-window".to_string())
                            .secondary()
                            .compact()
                            .icon(IconName::Copy)
                            .label("--activate")
                            .tooltip(s.prefs_hotkey_linux_copy_hint)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_copy_win {
                                    cb("mynote-desktop --activate".to_string(), window, cx);
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(SIZE_UI))
                            .line_height(relative(LH_UI))
                            .text_color(pal.text_secondary)
                            .child(s.prefs_quick_capture_hotkey),
                    )
                    .child(
                        UiButton::new("hk-copy-qc-cmd")
                            .debug_selector(|| "prefs-hk-copy-qc".to_string())
                            .secondary()
                            .compact()
                            .icon(IconName::Copy)
                            .label("--quick-capture")
                            .tooltip(s.prefs_hotkey_linux_copy_hint)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_copy_qc {
                                    cb("mynote-desktop --quick-capture".to_string(), window, cx);
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(SIZE_UI))
                            .line_height(relative(LH_UI))
                            .text_color(pal.text_secondary)
                            .child(s.prefs_quick_excerpt_hotkey),
                    )
                    .child(
                        UiButton::new("hk-copy-qe-cmd")
                            .debug_selector(|| "prefs-hk-copy-qe".to_string())
                            .secondary()
                            .compact()
                            .icon(IconName::Copy)
                            .label("--quick-excerpt")
                            .tooltip(s.prefs_hotkey_linux_copy_hint)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_copy_qe {
                                    cb("mynote-desktop --quick-excerpt".to_string(), window, cx);
                                }
                            }),
                    ),
            )
        });

    let body = div()
        .flex()
        .flex_col()
        .gap(px(GAP_GROUP_PX))
        .p_4()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(SIZE_BODY))
                        .line_height(relative(LH_HEADING))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(s.prefs_title),
                )
                .child(ui_close_button(
                    "pop-close",
                    s.common_close,
                    move |_, window, cx| {
                        if let Some(ref cb) = on_close {
                            cb(window, cx);
                        }
                    },
                )),
        )
        .child(appearance_group)
        .child(capture_group)
        // macOS-only Dock visibility
        .when(cfg!(target_os = "macos"), |el| {
            el.child(
                div()
                    .min_h(px(26.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(SIZE_UI))
                            .line_height(relative(LH_UI))
                            .text_color(pal.text_secondary)
                            .child(s.prefs_hide_dock),
                    )
                    .child(
                        Switch::new("prefs-dock-switch")
                            .checked(prefs.hide_dock_icon)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_dock {
                                    cb(window, cx);
                                }
                            }),
                    ),
            )
        });

    // Top-right anchored popover directly beneath the toolbar button (no heavy backdrop wash)
    div()
        .id("modal-appearance-popover")
        .absolute()
        .inset_0()
        .flex()
        .items_start()
        .justify_end()
        .pt(px(46.0))
        .pr_3()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if let Some(ref cb) = close_bg {
                cb(window, cx);
            }
        })
        .child(
            ui_popover_surface("appearance-popover-surface", 14.0, &pal)
                .debug_selector(|| "appearance-popover".to_string())
                .w(px(388.0))
                .child(body),
        )
        .into_any_element()
}
