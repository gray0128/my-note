use super::*;

fn modal_caption(text: impl Into<SharedString>, color: gpui_kit::Hsla) -> gpui_kit::Div {
    div()
        .text_size(px(SIZE_CAPTION))
        .line_height(relative(LH_UI))
        .text_color(color)
        .child(text.into())
}

#[derive(Clone, Default)]
pub struct VaultDialogActions {
    pub passphrase_input: Option<Entity<InputState>>,
    pub new_passphrase_input: Option<Entity<InputState>>,
    pub confirm_passphrase_input: Option<Entity<InputState>>,
    pub recovery_words_input: Option<Entity<InputState>>,
    pub on_select_tab: Option<Rc<dyn Fn(VaultDialogTab, &mut Window, &mut App)>>,
    pub on_biometric_unlock: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_passphrase_unlock: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_toggle_enroll_checkbox: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_init_vault: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_change_passphrase: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_recover_with_words: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_enroll_biometric: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_disable_biometric: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_lock_now: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_rekey_blocked_ops: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

pub fn render_shortcuts_modal(
    prefs: &DesktopPrefs,
    on_open_prefs: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let locale = prefs.locale;
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let os = DesktopOs::current();
    let win_hk_label = prefs.effective_window_hotkey().display_label(os, locale);
    let qc_hk_label = prefs.effective_quick_capture_hotkey().display_label(os, locale);
    let qe_hk_label = prefs.effective_quick_excerpt_hotkey().display_label(os, locale);

    let row = |label: &'static str, chord: &'static str| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py(px(5.0))
            .child(
                div()
                    .text_size(px(SIZE_UI))
                    .text_color(pal.text_secondary)
                    .child(label),
            )
            .child(ui_keycap(format_shortcut(chord), &pal))
    };

    let row_dyn = |label: &'static str, chord: String| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py(px(5.0))
            .child(
                div()
                    .text_size(px(SIZE_UI))
                    .text_color(pal.text_secondary)
                    .child(label),
            )
            .child(ui_keycap(chord, &pal))
    };

    let section = |title: &'static str, rows: Vec<(&'static str, &'static str)>| {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .pb_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(title),
            )
            .children(rows.into_iter().map(|(l, c)| row(l, c)))
    };

    let global_section = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .pb_1()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_muted)
                        .child(s.shortcuts_group_global),
                )
                .when_some(on_open_prefs, |el, cb| {
                    el.child(
                        UiButton::new("shortcuts-open-prefs")
                            .debug_selector(|| "shortcuts-open-prefs-hotkeys".to_string())
                            .soft_accent()
                            .compact()
                            .trailing_icon(IconName::ChevronRight)
                            .label(s.shortcuts_customize_in_prefs)
                            .on_click(move |_, window, cx| {
                                cb(window, cx);
                            }),
                    )
                }),
        )
        .child(row_dyn(s.prefs_global_hotkey, win_hk_label))
        .child(row_dyn(s.prefs_quick_capture_hotkey, qc_hk_label))
        .child(row_dyn(s.prefs_quick_excerpt_hotkey, qe_hk_label));

    let close_btn = on_close.clone();
    let content = div()
        .flex()
        .flex_col()
        .gap_4()
        .p_5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(SIZE_BODY))
                        .line_height(relative(LH_HEADING))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(IconName::Keyboard)
                        .child(s.shortcuts_modal_title),
                )
                .child(ui_close_button(
                    "shortcuts-close",
                    s.common_close,
                    move |_, window, cx| {
                        if let Some(ref cb) = close_btn {
                            cb(window, cx);
                        }
                    },
                )),
        )
        .child(
            div()
                .grid()
                .grid_cols(2)
                .gap_6()
                .child(section(
                    s.shortcuts_group_blocks,
                    vec![
                        (s.shortcuts_item_new_block, "Mod+Enter"),
                        (s.shortcuts_item_switch_block, "Mod+Alt+Up/Down"),
                        (s.shortcuts_item_move_block, "Mod+Alt+Shift+Up/Down"),
                        (s.shortcuts_item_focus_lang, "Mod+L"),
                        (s.shortcuts_item_toggle_markdown, "Mod+E"),
                        (s.shortcuts_item_toggle_split, "Mod+Shift+E"),
                        (s.shortcuts_item_direct_modes, "Mod+Alt+1/2/3"),
                        (s.shortcuts_item_format_block, "Mod+Shift+F"),
                        (s.shortcuts_item_copy_block, "Mod+Shift+C"),
                        (s.shortcuts_item_copy_block_id, "Mod+Alt+C"),
                        (s.shortcuts_item_collapse_all_blocks, "Mod+Alt+[/]"),
                    ],
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_5()
                        .child(section(
                            s.shortcuts_group_navigation,
                            vec![
                                (s.shortcuts_item_quick_capture, "Mod+Shift+N"),
                                (s.shortcuts_item_reader_mode, "Mod+Shift+R"),
                                (s.shortcuts_item_command_palette, "Mod+K"),
                                (s.shortcuts_item_switch_buffer, "Mod+P"),
                                (
                                    if locale == Locale::ZhCn {
                                        "切换上/下一个笔记本"
                                    } else {
                                        "Previous / Next notebook"
                                    },
                                    "Mod+[/]",
                                ),
                                (
                                    if locale == Locale::ZhCn {
                                        "折叠 / 展开侧边栏"
                                    } else {
                                        "Toggle sidebar"
                                    },
                                    "Mod+B",
                                ),
                                (s.shortcuts_item_find, "Mod+F"),
                                (s.shortcuts_item_toggle_clip, "Mod+\\"),
                                (s.shortcuts_item_show_shortcuts, "Mod+/"),
                                (s.shortcuts_item_close, "Esc"),
                            ],
                        ))
                        .child(global_section)
                        .child(section(
                            s.shortcuts_group_vault,
                            vec![(s.shortcuts_item_lock_vault, "Mod+Shift+L")],
                        )),
                ),
        )
        .child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .justify_end()
                .gap_1p5()
                .text_xs()
                .text_color(pal.text_muted)
                .child(ui_keycap("Esc", &pal))
                .child(s.shortcuts_item_close),
        );

    render_modal_backdrop("modal-shortcuts", 700.0, on_close, content.into_any_element(), cx)
}

#[allow(clippy::too_many_arguments)]
pub fn render_vault_dialog(
    is_locked: bool,
    has_header: bool,
    active_tab: VaultDialogTab,
    vault_panel: &VaultPanelState,
    blocked_ops: &[BlockedTier2OpDto],
    locale: Locale,
    actions: VaultDialogActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let avail: &BiometricAvailability = &vault_panel.availability;
    let enrolled = vault_panel.enrolled;
    let auth_loading = vault_panel.auth_in_flight.is_some();

    let close_top = actions.on_close.clone();
    let mut box_col = div().flex().flex_col().gap_3().p_5();

    box_col = box_col.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(SIZE_BODY))
                    .line_height(relative(LH_HEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(if is_locked {
                        IconName::Lock
                    } else {
                        IconName::LockOpen
                    })
                    .child(if !has_header {
                        s.vault_init_title
                    } else if is_locked {
                        s.vault_unlock_title
                    } else {
                        s.vault_unlocked_title
                    }),
            )
            .child(ui_close_button(
                "vault-dlg-close",
                s.common_close,
                move |_, window, cx| {
                    if let Some(ref cb) = close_top {
                        cb(window, cx);
                    }
                },
            )),
    );

    if has_header {
        let on_tab_1 = actions.on_select_tab.clone();
        let on_tab_2 = actions.on_select_tab.clone();
        let on_tab_3 = actions.on_select_tab.clone();
        box_col = box_col.child(
            div()
                .flex()
                .items_center()
                .pb_2p5()
                .border_b_1()
                .border_color(pal.border_subtle)
                .child(
                    ui_segmented_track(false, &pal)
                        .child(
                            ui_segmented_item(
                                "vault-tab-main",
                                s.vault_tab_unlock,
                                active_tab == VaultDialogTab::UnlockOrStatus,
                                false,
                                &pal,
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_tab_1 {
                                    cb(VaultDialogTab::UnlockOrStatus, window, cx);
                                }
                            }),
                        )
                        .child(
                            ui_segmented_item(
                                "vault-tab-recover",
                                s.vault_forgot_btn,
                                active_tab == VaultDialogTab::Recovery,
                                false,
                                &pal,
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_tab_2 {
                                    cb(VaultDialogTab::Recovery, window, cx);
                                }
                            }),
                        )
                        .when(!is_locked, |el| {
                            el.child(
                                ui_segmented_item(
                                    "vault-tab-pass",
                                    s.vault_tab_change_pass,
                                    active_tab == VaultDialogTab::Passphrase,
                                    false,
                                    &pal,
                                )
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_tab_3 {
                                        cb(VaultDialogTab::Passphrase, window, cx);
                                    }
                                }),
                            )
                        }),
                ),
        );
    }

    if !blocked_ops.is_empty() {
        let on_rekey = actions.on_rekey_blocked_ops.clone();
        box_col = box_col.child(
            div()
                .p_3()
                .rounded(px(10.0))
                .bg(pal.amber_soft)
                .border_1()
                .border_color(pal.vault_border)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(modal_caption(s.alert_needs_vault_rekey, pal.amber))
                .when(!is_locked, |el| {
                    el.child(
                        UiButton::new("vault-rekey-rescue")
                            .primary()
                            .compact()
                            .label(s.alert_unlock_rekey)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_rekey {
                                    cb(window, cx);
                                }
                            }),
                    )
                }),
        );
    }

    if !has_header {
        let on_init = actions.on_init_vault.clone();
        box_col = box_col
            .child(modal_caption(s.vault_init_note, pal.text_secondary))
            .when_some(actions.passphrase_input.clone(), |el, input| {
                el.child(
                    Input::new(&input)
                        .mask_toggle()
                        .content_type(InputContentType::Password),
                )
            })
            .when_some(actions.confirm_passphrase_input.clone(), |el, input| {
                el.child(
                    Input::new(&input)
                        .mask_toggle()
                        .content_type(InputContentType::Password),
                )
            })
            .child(
                div().flex().justify_end().child(
                    UiButton::new("vault-init-submit")
                        .primary()
                        .medium()
                        .label(s.vault_init_submit)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_init {
                                cb(window, cx);
                            }
                        }),
                ),
            );
    } else {
        match active_tab {
            VaultDialogTab::UnlockOrStatus => {
                if is_locked {
                    let on_bio = actions.on_biometric_unlock.clone();
                    let on_pass = actions.on_passphrase_unlock.clone();
                    let on_toggle_enroll = actions.on_toggle_enroll_checkbox.clone();
                    let enroll_after = vault_panel.enroll_on_passphrase_unlock;
                    let bio_primary = avail.available && enrolled;

                    box_col = box_col.child(modal_caption(s.vault_unlock_note, pal.text_secondary));

                    if bio_primary {
                        box_col = box_col.child(
                            UiButton::new("vault-dlg-bio-unlock")
                                .primary()
                                .large()
                                .w_full()
                                .icon(IconName::ShieldCheck)
                                .label(avail.unlock_label_for(locale))
                                .loading(auth_loading)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_bio {
                                        cb(window, cx);
                                    }
                                }),
                        );
                    }

                    box_col = box_col.when_some(actions.passphrase_input.clone(), |el, input| {
                        el.child(
                            Input::new(&input)
                                .mask_toggle()
                                .content_type(InputContentType::Password),
                        )
                    });

                    if avail.available && !enrolled {
                        box_col = box_col.child(
                            Checkbox::new("vault-dlg-enroll-check")
                                .checked(enroll_after)
                                .label(s.vault_touch_id_enable)
                                .on_click(move |checked, window, cx| {
                                    if let Some(ref cb) = on_toggle_enroll {
                                        cb(*checked, window, cx);
                                    }
                                }),
                        );
                    }

                    box_col = box_col.child(
                        div().flex().justify_end().gap_2().child(
                            UiButton::new("vault-dlg-pass-unlock")
                                .tone(if bio_primary {
                                    ActionTone::Secondary
                                } else {
                                    ActionTone::Primary
                                })
                                .medium()
                                .label(s.vault_unlock_submit)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_pass {
                                        cb(enroll_after, window, cx);
                                    }
                                }),
                        ),
                    );
                } else {
                    let on_lock = actions.on_lock_now.clone();
                    let on_disable_bio = actions.on_disable_biometric.clone();
                    let on_enroll_bio = actions.on_enroll_biometric.clone();

                    box_col = box_col.child(modal_caption(s.vault_unlocked_note, pal.text_secondary));

                    if avail.available {
                        if enrolled {
                            box_col = box_col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .py_2()
                                    .rounded(px(10.0))
                                    .bg(pal.bg_inset)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.green)
                                            .child(IconName::ShieldCheck)
                                            .child(s.vault_touch_id_enabled),
                                    )
                                    .child(
                                        UiButton::new("vault-dlg-bio-disable")
                                            .danger_ghost()
                                            .compact()
                                            .label(s.vault_touch_id_disable)
                                            .on_click(move |_, window, cx| {
                                                if let Some(ref cb) = on_disable_bio {
                                                    cb(window, cx);
                                                }
                                            }),
                                    ),
                            );
                        } else {
                            box_col = box_col
                                .when_some(actions.passphrase_input.clone(), |el, input| {
                                    el.child(
                                        Input::new(&input)
                                            .mask_toggle()
                                            .content_type(InputContentType::Password),
                                    )
                                })
                                .child(
                                    UiButton::new("vault-dlg-bio-enable")
                                        .secondary()
                                        .medium()
                                        .label(s.vault_touch_id_enable)
                                        .on_click(move |_, window, cx| {
                                            if let Some(ref cb) = on_enroll_bio {
                                                cb(window, cx);
                                            }
                                        }),
                                );
                        }
                    }

                    box_col = box_col.child(
                        div().flex().justify_end().child(
                            UiButton::new("vault-dlg-lock-now")
                                .danger()
                                .medium()
                                .label(s.vault_lock_now_btn)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_lock {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                    );
                }
            }
            VaultDialogTab::Recovery => {
                let on_recover = actions.on_recover_with_words.clone();
                box_col = box_col
                    .child(modal_caption(s.vault_recover_note, pal.text_secondary))
                    .when_some(actions.recovery_words_input.clone(), |el, input| {
                        el.child(Input::new(&input))
                    })
                    .child(
                        div().flex().justify_end().child(
                            UiButton::new("vault-dlg-recover-submit")
                                .primary()
                                .medium()
                                .label(s.vault_recover_submit)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_recover {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                    );
            }
            VaultDialogTab::Passphrase => {
                let on_change = actions.on_change_passphrase.clone();
                box_col = box_col
                    .child(modal_caption(s.vault_change_pass_note, pal.text_secondary))
                    .when_some(actions.new_passphrase_input.clone(), |el, input| {
                        el.child(
                            Input::new(&input)
                                .mask_toggle()
                                .content_type(InputContentType::Password),
                        )
                    })
                    .when_some(actions.confirm_passphrase_input.clone(), |el, input| {
                        el.child(
                            Input::new(&input)
                                .mask_toggle()
                                .content_type(InputContentType::Password),
                        )
                    })
                    .child(
                        div().flex().justify_end().child(
                            UiButton::new("vault-dlg-change-pass")
                                .primary()
                                .medium()
                                .label(s.vault_update_pass_btn)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_change {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                    );
            }
        }
    }

    if let Some(err) = &vault_panel.error_message {
        box_col = box_col.child(modal_caption(err.clone(), pal.red));
    } else if let Some(info) = &vault_panel.info_message {
        box_col = box_col.child(modal_caption(info.clone(), pal.green));
    }

    render_modal_backdrop(
        "modal-vault-dialog",
        460.0,
        actions.on_close,
        box_col.into_any_element(),
        cx,
    )
}

pub fn render_fresh_onboarding_view(
    data_dir: &str,
    locale: Locale,
    actions: OnboardingActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let on_local = actions.on_start_local.clone();
    let on_pair = actions.on_open_pair.clone();
    let on_recover = actions.on_open_recover.clone();
    let on_retry = actions.on_retry_connect.clone();

    div()
        .w_full()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            div()
                .w_full()
                .max_w(px(620.0))
                .flex()
                .flex_col()
                .gap_4()
                .p_6()
                .rounded(px(R_MODAL))
                .bg(pal.bg_card)
                .border_1()
                .border_color(pal.border)
                .shadow(shadow_card_focus(&pal))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(16.0))
                                .line_height(relative(LH_HEADING))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text)
                                .child(s.onboard_title),
                        )
                        .child(
                            div()
                                .text_size(px(SIZE_UI))
                                .line_height(relative(LH_UI))
                                .text_color(pal.text_secondary)
                                .child(s.onboard_subtitle),
                        )
                        .child(modal_caption(data_dir.to_string(), pal.text_muted)),
                )
                .child(
                    div()
                        .p_4()
                        .rounded(px(10.0))
                        .bg(pal.bg_elev)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .text_size(px(SIZE_UI))
                                .line_height(relative(LH_HEADING))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text)
                                .child(s.onboard_local_only_title),
                        )
                        .child(modal_caption(s.onboard_local_only_body, pal.text_secondary))
                        .child(
                            div().flex().items_center().gap_2().child(
                                UiButton::new("onboard-start-local")
                                    .primary()
                                    .large()
                                    .label(s.onboard_local_only_btn)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = on_local {
                                            cb(window, cx);
                                        }
                                    }),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    UiButton::new("onboard-open-pair")
                                        .secondary()
                                        .medium()
                                        .label(s.onboard_tab_join)
                                        .on_click(move |_, window, cx| {
                                            if let Some(ref cb) = on_pair {
                                                cb(window, cx);
                                            }
                                        }),
                                )
                                .child(
                                    UiButton::new("onboard-open-recover")
                                        .secondary()
                                        .medium()
                                        .label(s.onboard_tab_recover)
                                        .on_click(move |_, window, cx| {
                                            if let Some(ref cb) = on_recover {
                                                cb(window, cx);
                                            }
                                        }),
                                ),
                        )
                        .child(
                            UiButton::new("onboard-retry")
                                .ghost()
                                .compact()
                                .icon(IconName::RefreshCw)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_retry {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                ),
        )
        .into_any_element()
}

pub fn render_buffer_name_modal(
    is_rename: bool,
    input: &Entity<InputState>,
    locale: Locale,
    on_submit: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let close_top = on_close.clone();
    let close_cancel = on_close.clone();
    let title = if is_rename {
        s.sidebar_rename
    } else {
        s.sidebar_create
    };
    let prompt = if is_rename {
        s.sidebar_rename_prompt
    } else {
        s.sidebar_new_placeholder
    };

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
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
                        .child(title),
                )
                .child(ui_close_button(
                    "buf-name-close",
                    s.common_close,
                    move |_, window, cx| {
                        if let Some(ref cb) = close_top {
                            cb(window, cx);
                        }
                    },
                )),
        )
        .child(modal_caption(prompt, pal.text_secondary))
        .child(Input::new(input).cleanable(true))
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    UiButton::new("buf-name-cancel")
                        .secondary()
                        .medium()
                        .label(s.common_cancel)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = close_cancel {
                                cb(window, cx);
                            }
                        }),
                )
                .child(
                    UiButton::new("buf-name-submit")
                        .primary()
                        .medium()
                        .label(s.common_save)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_submit {
                                cb(window, cx);
                            }
                        }),
                ),
        );

    render_modal_backdrop("modal-buffer-name", 400.0, on_close, body.into_any_element(), cx)
}

pub fn render_confirm_delete_buffer_modal(
    name: &str,
    block_count: usize,
    locale: Locale,
    on_confirm: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let title = format_placeholders(s.sidebar_delete_dialog_title, &[("name", name)]);
    let count_str = block_count.to_string();
    let desc = if block_count > 0 {
        format_placeholders(
            s.sidebar_delete_dialog_body_with_blocks,
            &[("name", name), ("count", &count_str)],
        )
    } else {
        format_placeholders(s.sidebar_delete_dialog_body_empty, &[("name", name)])
    };
    let close_top = on_close.clone();
    let close_cancel = on_close.clone();

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(SIZE_BODY))
                        .line_height(relative(LH_HEADING))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .text_color(pal.red)
                                .child(IconName::TriangleAlert),
                        )
                        .child(title),
                )
                .child(ui_close_button(
                    "del-buf-close",
                    s.common_close,
                    move |_, window, cx| {
                        if let Some(ref cb) = close_top {
                            cb(window, cx);
                        }
                    },
                )),
        )
        .child(
            div()
                .text_size(px(SIZE_UI))
                .line_height(relative(LH_UI))
                .text_color(pal.text_secondary)
                .child(desc),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    UiButton::new("del-buf-cancel")
                        .secondary()
                        .medium()
                        .label(s.common_cancel)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = close_cancel {
                                cb(window, cx);
                            }
                        }),
                )
                .child(
                    UiButton::new("del-buf-confirm")
                        .danger_solid()
                        .medium()
                        .label(s.sidebar_delete_dialog_confirm)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_confirm {
                                cb(window, cx);
                            }
                        }),
                ),
        );

    render_modal_backdrop(
        "modal-confirm-delete-buffer",
        440.0,
        on_close,
        body.into_any_element(),
        cx,
    )
}

pub fn render_language_picker_modal(
    current_lang: &str,
    locale: Locale,
    on_select: Option<Rc<dyn Fn(&'static str, &mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let close_top = on_close.clone();

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(SIZE_BODY))
                        .line_height(relative(LH_HEADING))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(IconName::Code)
                        .child(s.block_lang_label),
                )
                .child(ui_close_button(
                    "lang-pick-close",
                    s.common_close,
                    move |_, window, cx| {
                        if let Some(ref cb) = close_top {
                            cb(window, cx);
                        }
                    },
                )),
        )
        .child(
            div()
                .grid()
                .grid_cols(3)
                .gap_2()
                .children(SUPPORTED_LANGUAGES.iter().enumerate().map(|(ix, (id, label))| {
                    let active = current_lang.eq_ignore_ascii_case(id);
                    let on_sel = on_select.clone();
                    let lang_id = *id;
                    UiButton::new(("lang-opt", ix))
                        .tone(if active {
                            ActionTone::SoftAccent
                        } else {
                            ActionTone::Secondary
                        })
                        .medium()
                        .w_full()
                        .label(*label)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_sel {
                                cb(lang_id, window, cx);
                            }
                        })
                })),
        );

    render_modal_backdrop(
        "modal-language-picker",
        420.0,
        on_close,
        body.into_any_element(),
        cx,
    )
}

pub fn render_vault_block_hint_modal(
    mode: &VaultBlockHintMode,
    input: &Entity<InputState>,
    locale: Locale,
    on_submit: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let (title, note, confirm_label) = match mode {
        VaultBlockHintMode::CreateNew { .. } => (
            s.new_vault_modal_title,
            s.new_vault_modal_note,
            s.new_vault_modal_confirm,
        ),
        VaultBlockHintMode::LockExisting { .. } => (
            s.block_lock_modal_title,
            s.block_lock_modal_note,
            s.block_lock_modal_confirm,
        ),
        VaultBlockHintMode::EditHint { .. } => (
            s.block_vault_hint_edit,
            s.block_vault_hint_modal_note,
            s.common_save,
        ),
    };
    let close_top = on_close.clone();
    let close_cancel = on_close.clone();

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(SIZE_BODY))
                        .line_height(relative(LH_HEADING))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(
                            Icon::new(IconName::Lock)
                                .with_size(px(15.0))
                                .text_color(pal.amber),
                        )
                        .child(title),
                )
                .child(ui_close_button(
                    "vault-hint-close",
                    s.common_close,
                    move |_, window, cx| {
                        if let Some(ref cb) = close_top {
                            cb(window, cx);
                        }
                    },
                )),
        )
        .child(modal_caption(note, pal.text_secondary))
        .child(Input::new(input).cleanable(true))
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    UiButton::new("vault-hint-cancel")
                        .secondary()
                        .medium()
                        .label(s.common_cancel)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = close_cancel {
                                cb(window, cx);
                            }
                        }),
                )
                .child(
                    UiButton::new("vault-hint-submit")
                        .primary()
                        .medium()
                        .label(confirm_label)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_submit {
                                cb(window, cx);
                            }
                        }),
                ),
        );

    render_modal_backdrop(
        "modal-vault-block-hint",
        440.0,
        on_close,
        body.into_any_element(),
        cx,
    )
}
