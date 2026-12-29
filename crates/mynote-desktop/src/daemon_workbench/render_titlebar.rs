use super::*;

pub(super) struct TitleBarProps {
    pub(super) active_buf_pill: gpui_kit::Stateful<gpui_kit::Div>,
    pub(super) sidebar_visible: bool,
    pub(super) sidebar_tb_width: f32,
    pub(super) compact_topbar: bool,
    pub(super) is_local_only: bool,
    pub(super) sync_dot_color: gpui_kit::Hsla,
    pub(super) sync_dot_halo: gpui_kit::Hsla,
    pub(super) sync_label: SharedString,
    pub(super) vault_locked_callout: bool,
    pub(super) bio_enrolled_ready: bool,
    pub(super) collapsible_block_count: usize,
    pub(super) all_blocks_collapsed: bool,
}

pub(super) struct FocusTitleBarProps {
    pub(super) toc_mode: ReaderTocMode,
    pub(super) toc_popover_open: bool,
    pub(super) active_toc_pos: usize,
    pub(super) toc_len: usize,
    pub(super) active_heading_title: String,
    pub(super) docked_rail_cap_width: f32,
    pub(super) actions_menu_open: bool,
    pub(super) modal_open: bool,
}

impl DaemonWorkbenchView {
    pub(super) fn render_title_bar(
        &self,
        props: TitleBarProps,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let s = t(self.prefs.locale);
        let trailing_divider_color = pal.border_subtle;
        let TitleBarProps {
            active_buf_pill,
            sidebar_visible,
            sidebar_tb_width,
            compact_topbar,
            is_local_only,
            sync_dot_color,
            sync_dot_halo,
            sync_label,
            vault_locked_callout,
            bio_enrolled_ready,
            collapsible_block_count,
            all_blocks_collapsed,
        } = props;

        // Integrated 42px Optical Instrument TitleBar (continuous sidebar under traffic lights + floating glass controls)

        TitleBar::new()
            .h(px(42.0))
            .bg(linear_gradient(
                180.0,
                linear_color_stop(pal.glass_surface_top, 0.0),
                linear_color_stop(pal.bg_elev, 1.0),
            ))
            .border_b_0()
            .child(
                div()
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .when(sidebar_visible, |el| {
                                el.w(px(sidebar_tb_width))
                                    .flex_shrink_0()
                                    .border_r_1()
                                    .border_color(pal.border_subtle)
                            })
                            .when(!sidebar_visible, |el| {
                                el.h_full().border_b_1().border_color(pal.border_subtle).pr_2()
                            })
                            .h_full()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                UiButton::new("tb-sidebar-toggle")
                                    .ghost()
                                    .medium()
                                    .icon(IconName::PanelLeft)
                                    .tooltip(s.sidebar_title)
                                    .in_titlebar()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.is_reader_open() {
                                            this.toggle_reader_toc(cx);
                                            return;
                                        }
                                        this.clear_overflow_menu_state();
                                        this.menus.sidebar_menu_buffer_id = None;
                                        this.sidebar_open = !this.sidebar_open;
                                        this.prefs.sidebar_collapsed = !this.sidebar_open;
                                        this.prefs.save();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .pl_3()
                            .pr_3()
                            .border_b_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .child(active_buf_pill),
                            )
                            .child(attach_test_card_probe(
                                div()
                                    .id("tb-cmd-pill")
                                    .debug_selector(|| "tb-cmd-pill".to_string())
                                    .flex_1()
                                    .min_w(px(120.0))
                                    .max_w(px(284.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .h(px(28.0))
                                    .pl(px(10.0))
                                    .pr(px(5.0))
                                    .rounded(px(999.0))
                                    .bg(pal.bg_control)
                                    .border_1()
                                    .border_color(pal.border_control)
                                    .shadow(shadow_control(pal))
                                    .cursor_pointer()
                                    .hover({
                                        let hbg = pal.bg_control_hover;
                                        let hbd = pal.border_control_hover;
                                        let hsh = shadow_control_hover(pal);
                                        move |h| h.bg(hbg).border_color(hbd).shadow(hsh.clone())
                                    })
                                    .active({
                                        let abg = pal.bg_control_active;
                                        let ash = shadow_control_active(pal);
                                        move |a| a.bg(abg).shadow(ash.clone())
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                        window.prevent_default();
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_command_palette(window, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                Icon::new(IconName::Search)
                                                    .with_size(px(13.5))
                                                    .text_color(pal.text_muted),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child(s.cmd_filter_placeholder),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .child(ui_keycap_pill(format_shortcut("Mod+K"), pal)),
                                    ),
                                "tb-cmd-pill",
                            ))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(4.0))
                                    .child(
                                        // Single fixed-width status cluster keeps `tb-cmd-pill` and
                                        // `tb-new-block` strictly stationary across sync text changes,
                                        // while keeping symmetric spacing around both vertical dividers.
                                        div()
                                            .w(px(if compact_topbar { 76.0 } else { 256.0 }))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .id("tb-sync-pill")
                                                    .debug_selector(|| "tb-sync-pill".to_string())
                                                    .max_w(px(if compact_topbar { 28.0 } else { 120.0 }))
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .h(px(28.0))
                                                    .px(px(9.5))
                                                    .rounded(px(999.0))
                                                    .bg(pal.bg_hover.alpha(if pal.is_dark {
                                                        0.42
                                                    } else {
                                                        0.40
                                                    }))
                                                    .border_1()
                                                    .border_color(pal.border_subtle)
                                                    .cursor_pointer()
                                                    .hover(|h| {
                                                        h.bg(pal.bg_hover).border_color(pal.border_control)
                                                    })
                                                    .active(|a| {
                                                        a.bg(pal.bg_active)
                                                            .border_color(pal.border_control_hover)
                                                            .shadow(shadow_control_active(pal))
                                                    })
                                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                                        window.prevent_default();
                                                    })
                                                    .when(
                                                        self.overlays.active_modal
                                                            != ActiveModal::DevicesAndSpace,
                                                        |el| {
                                                            let tip = sync_label.clone();
                                                            el.tooltip(move |window, cx| {
                                                                gpui_kit::component::tooltip::Tooltip::new(
                                                                    tip.clone(),
                                                                )
                                                                .build(window, cx)
                                                            })
                                                        },
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.sync.daemon_connected() {
                                                            this.bridge.send(BgCommand::SyncNow);
                                                        }
                                                        this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                                                    }))
                                                    .when(is_local_only, |el| {
                                                        el.child(
                                                            Icon::new(IconName::Laptop)
                                                                .with_size(px(13.5))
                                                                .text_color(pal.text_secondary),
                                                        )
                                                    })
                                                    .when(!is_local_only, |el| {
                                                        el.child(ui_status_dot(sync_dot_color, sync_dot_halo))
                                                    })
                                                    .when(!compact_topbar, |el| {
                                                        el.child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .whitespace_nowrap()
                                                                .text_color(pal.text_secondary)
                                                                .child(sync_label),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w(px(1.0))
                                                    .h(px(14.0))
                                                    .mx(px(6.0))
                                                    .flex_shrink_0()
                                                    .bg(pal.border_subtle),
                                            )
                                            .child({
                                                let (
                                                    v_bg,
                                                    v_hover_bg,
                                                    v_active_bg,
                                                    v_border,
                                                    v_hover_border,
                                                    v_fg,
                                                ) = if vault_locked_callout {
                                                    (
                                                        pal.amber_soft,
                                                        pal.amber_soft_hover,
                                                        pal.amber_soft_active,
                                                        pal.vault_border,
                                                        pal.amber.alpha(0.55),
                                                        pal.amber,
                                                    )
                                                } else if !self.vault.is_locked() {
                                                    (
                                                        pal.green_soft,
                                                        pal.green_soft_hover,
                                                        pal.green_soft_active,
                                                        pal.green.alpha(0.32),
                                                        pal.green.alpha(0.52),
                                                        pal.green,
                                                    )
                                                } else {
                                                    (
                                                        pal.bg_hover.alpha(if pal.is_dark {
                                                            0.42
                                                        } else {
                                                            0.40
                                                        }),
                                                        pal.bg_hover,
                                                        pal.bg_active,
                                                        pal.border_subtle,
                                                        pal.border_control,
                                                        pal.text_secondary,
                                                    )
                                                };
                                                let vault_label_text: &'static str =
                                                    if !self.vault.is_locked() {
                                                        s.vault_badge_unlocked
                                                    } else if bio_enrolled_ready {
                                                        self.bridge
                                                            .vault_panel
                                                            .availability
                                                            .unlock_label_for(self.prefs.locale)
                                                    } else if vault_locked_callout {
                                                        s.vault_badge_vault_locked
                                                    } else {
                                                        s.vault_badge_locked
                                                    };
                                                let vault_icon = if self.vault.is_locked() {
                                                    if bio_enrolled_ready {
                                                        IconName::ShieldCheck
                                                    } else {
                                                        IconName::Lock
                                                    }
                                                } else {
                                                    IconName::LockOpen
                                                };
                                                let v_tip = SharedString::from(vault_label_text);
                                                let v_press = shadow_control_active(pal);
                                                div()
                                                    .id("tb-vault-smart")
                                                    .max_w(px(if compact_topbar { 28.0 } else { 126.0 }))
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .h(px(28.0))
                                                    .px(px(9.5))
                                                    .rounded(px(999.0))
                                                    .bg(v_bg)
                                                    .border_1()
                                                    .border_color(v_border)
                                                    .cursor_pointer()
                                                    .hover(move |h| {
                                                        h.bg(v_hover_bg).border_color(v_hover_border)
                                                    })
                                                    .active(move |a| {
                                                        a.bg(v_active_bg)
                                                            .border_color(v_hover_border)
                                                            .shadow(v_press.clone())
                                                    })
                                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                                        window.prevent_default();
                                                    })
                                                    .when(
                                                        self.overlays.active_modal
                                                            != ActiveModal::VaultDialog,
                                                        |el| {
                                                            el.tooltip(move |window, cx| {
                                                                gpui_kit::component::tooltip::Tooltip::new(
                                                                    v_tip.clone(),
                                                                )
                                                                .build(window, cx)
                                                            })
                                                        },
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        if !this.vault.is_locked() {
                                                            this.open_vault_panel(window, cx);
                                                        } else if bio_enrolled_ready {
                                                            let _ = this.trigger_biometric_unlock(cx);
                                                        } else {
                                                            this.open_vault_panel(window, cx);
                                                        }
                                                    }))
                                                    .child(
                                                        Icon::new(vault_icon)
                                                            .with_size(px(13.5))
                                                            .text_color(v_fg),
                                                    )
                                                    .when(!compact_topbar, |el| {
                                                        el.child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .whitespace_nowrap()
                                                                .text_color(v_fg)
                                                                .child(vault_label_text),
                                                        )
                                                    })
                                            }),
                                    )
                                    .when(bio_enrolled_ready, |el| {
                                        el.child(
                                            UiButton::new("tb-vault-pass-btn")
                                                .ghost()
                                                .medium()
                                                .icon(IconName::Key)
                                                .tooltip(s.vault_unlock_action)
                                                .in_titlebar()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_vault_panel(window, cx);
                                                })),
                                        )
                                    })
                                    .child(
                                        div()
                                            .w(px(1.0))
                                            .h(px(14.0))
                                            .mx(px(5.0))
                                            .flex_shrink_0()
                                            .bg(trailing_divider_color),
                                    )
                                    .child(attach_test_card_probe(
                                        {
                                            let nb_bounds_cell = self.menus.new_block_anchor_bounds.clone();
                                            let cta_rest_bg = linear_gradient(
                                                180.0,
                                                linear_color_stop(pal.accent_top, 0.0),
                                                linear_color_stop(pal.accent_solid, 1.0),
                                            );
                                            let cta_hover_bg = linear_gradient(
                                                180.0,
                                                linear_color_stop(pal.accent_hover_top, 0.0),
                                                linear_color_stop(pal.accent_hover, 1.0),
                                            );
                                            let cta_active_bg = pal.accent_active;
                                            let cta_shadow_rest = shadow_primary_cta(pal, pal.accent_solid);
                                            let cta_shadow_hover =
                                                shadow_primary_cta_hover(pal, pal.accent_hover);
                                            let cta_shadow_active = shadow_primary_cta_active(pal);
                                            div()
                                                .id("tb-new-block-wrap")
                                                .debug_selector(|| "tb-new-block".to_string())
                                                .relative()
                                                .flex_shrink_0()
                                                .h(px(28.0))
                                                .flex()
                                                .items_center()
                                                .rounded(px(999.0))
                                                .bg(cta_rest_bg)
                                                .border_1()
                                                .border_color(pal.accent_active.alpha(if pal.is_dark {
                                                    0.45
                                                } else {
                                                    0.36
                                                }))
                                                .shadow(cta_shadow_rest)
                                                .hover(move |h| h.shadow(cta_shadow_hover.clone()))
                                                .child(
                                                    canvas(
                                                        move |bounds, _, _| {
                                                            *nb_bounds_cell.borrow_mut() = Some(bounds);
                                                        },
                                                        |_, _, _, _| {},
                                                    )
                                                    .absolute()
                                                    .inset_0(),
                                                )
                                                .child(
                                                    div()
                                                        .id("tb-new-block")
                                                        .h_full()
                                                        .pl(px(10.5))
                                                        .pr(px(8.5))
                                                        .rounded_l(px(999.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .hover(move |h| h.bg(cta_hover_bg))
                                                        .active({
                                                            let sh = cta_shadow_active.clone();
                                                            move |a| a.bg(cta_active_bg).shadow(sh.clone())
                                                        })
                                                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                                                            window.prevent_default();
                                                        })
                                                        .tooltip({
                                                            let tip = SharedString::from(s.topbar_new_block);
                                                            move |window, cx| {
                                                                gpui_kit::component::tooltip::Tooltip::new(
                                                                    tip.clone(),
                                                                )
                                                                .build(window, cx)
                                                            }
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.menus.new_block_menu_open = false;
                                                            this.create_new_block(cx);
                                                        }))
                                                        .child(
                                                            Icon::new(IconName::Plus)
                                                                .with_size(px(14.5))
                                                                .text_color(pal.accent_fg),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(1.0))
                                                        .h(px(14.0))
                                                        .flex_shrink_0()
                                                        .bg(pal.accent_fg.opacity(0.28)),
                                                )
                                                .child(
                                                    div()
                                                        .id("tb-new-block-caret")
                                                        .h_full()
                                                        .pl(px(6.5))
                                                        .pr(px(8.5))
                                                        .rounded_r(px(999.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .when(self.menus.new_block_menu_open, |el| {
                                                            el.bg(pal.accent_hover)
                                                        })
                                                        .hover(move |h| h.bg(cta_hover_bg))
                                                        .active(move |a| {
                                                            a.bg(cta_active_bg)
                                                                .shadow(cta_shadow_active.clone())
                                                        })
                                                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                                                            window.prevent_default();
                                                        })
                                                        .when(!self.menus.new_block_menu_open, |el| {
                                                            let tip =
                                                                SharedString::from(s.topbar_new_block_menu);
                                                            el.tooltip(move |window, cx| {
                                                                gpui_kit::component::tooltip::Tooltip::new(
                                                                    tip.clone(),
                                                                )
                                                                .build(window, cx)
                                                            })
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            let next_open = !this.menus.new_block_menu_open;
                                                            this.clear_overflow_menu_state();
                                                            this.menus.sidebar_menu_buffer_id = None;
                                                            this.menus.new_block_menu_open = next_open;
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            Icon::new(IconName::ChevronDown)
                                                                .with_size(px(12.5))
                                                                .text_color(pal.accent_fg),
                                                        ),
                                                )
                                        },
                                        "tb-new-block",
                                    ))
                                    .child(
                                        UiButton::new("tb-quick-capture")
                                            .ghost()
                                            .medium()
                                            .icon(IconName::SquarePen)
                                            .tooltip(s.topbar_quick_capture)
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                if let Some(ref tx) = this.shell_cmd_tx {
                                                    let _ = tx.send(ShellCommand::ToggleQuickCapture);
                                                } else {
                                                    this.open_quick_capture_from_shell(false, window, cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        UiButton::new("tb-find-toggle")
                                            .ghost()
                                            .medium()
                                            .selected(self.overlays.find_bar.open)
                                            .icon(IconName::Search)
                                            .tooltip(s.topbar_find)
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_find_bar_action(window, cx);
                                            })),
                                    )
                                    .child({
                                        let can_toggle_collapse =
                                            collapsible_block_count > 0 && !self.conn.fresh_onboarding;
                                        let collapse_all_active = can_toggle_collapse && all_blocks_collapsed;
                                        let collapse_tip = if collapse_all_active {
                                            format!(
                                                "{} ({})",
                                                s.topbar_expand_all_blocks,
                                                format_shortcut("Mod+Alt+]")
                                            )
                                        } else {
                                            format!(
                                                "{} ({})",
                                                s.topbar_collapse_all_blocks,
                                                format_shortcut("Mod+Alt+[")
                                            )
                                        };
                                        UiButton::new("tb-collapse-all")
                                            .debug_selector(|| "tb-collapse-all".to_string())
                                            .ghost()
                                            .medium()
                                            .selected(collapse_all_active)
                                            .disabled(!can_toggle_collapse)
                                            .icon(if collapse_all_active {
                                                IconName::ChevronsUpDown
                                            } else {
                                                IconName::ChevronsDownUp
                                            })
                                            .tooltip(collapse_tip)
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_collapse_all_blocks(window, cx);
                                            }))
                                    })
                                    .child({
                                        let mut btn = UiButton::new("tb-clip-toggle")
                                            .debug_selector(|| "tb-clip-toggle".to_string())
                                            .ghost()
                                            .medium()
                                            .selected(self.drawers.active_drawer == ActiveDrawer::Clipboard)
                                            .icon(IconName::Clipboard)
                                            .tooltip(s.topbar_clipboard)
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_drawer(ActiveDrawer::Clipboard, cx);
                                            }));
                                        if self.drawers.clipboard_drawer.total_count > 0 {
                                            btn = btn.child_el(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .font_features(tnum_features())
                                                    .child(format!(
                                                        "{}",
                                                        self.drawers.clipboard_drawer.total_count
                                                    )),
                                            );
                                        }
                                        btn
                                    })
                                    .child({
                                        let active_shares = self.drawers.shares_panel.active_total();
                                        let mut btn = UiButton::new("tb-shares-toggle")
                                            .ghost()
                                            .medium()
                                            .selected(matches!(
                                                self.overlays.active_modal,
                                                ActiveModal::SharesManager | ActiveModal::ShareBlock { .. }
                                            ))
                                            .icon(IconName::Share2)
                                            .tooltip(if self.prefs.locale == Locale::ZhCn {
                                                "分享管理"
                                            } else {
                                                "Shared Links"
                                            })
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.clear_overflow_menu_state();
                                                this.menus.sidebar_menu_buffer_id = None;
                                                this.open_shares_manager_modal(SharesManagerTab::Links, cx);
                                            }));
                                        if active_shares > 0 {
                                            btn = btn.child_el(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .font_features(tnum_features())
                                                    .child(format!("{active_shares}")),
                                            );
                                        }
                                        btn
                                    })
                                    .child(
                                        UiButton::new("tb-appearance")
                                            .debug_selector(|| "toggle-appearance-popover".to_string())
                                            .ghost()
                                            .medium()
                                            .selected(
                                                self.overlays.active_modal == ActiveModal::AppearancePopover,
                                            )
                                            .icon(IconName::SlidersHorizontal)
                                            .tooltip_opt(
                                                (self.overlays.active_modal
                                                    != ActiveModal::AppearancePopover)
                                                    .then(|| SharedString::from(s.prefs_title)),
                                            )
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.clear_overflow_menu_state();
                                                this.menus.sidebar_menu_buffer_id = None;
                                                this.overlays.recording_hotkey_slot = None;
                                                this.overlays.active_modal = if this.overlays.active_modal
                                                    == ActiveModal::AppearancePopover
                                                {
                                                    ActiveModal::None
                                                } else {
                                                    ActiveModal::AppearancePopover
                                                };
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    pub(super) fn render_focus_title_bar(
        &self,
        props: FocusTitleBarProps,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let s = t(self.prefs.locale);
        let FocusTitleBarProps {
            toc_mode,
            toc_popover_open,
            active_toc_pos,
            toc_len,
            active_heading_title,
            docked_rail_cap_width,
            actions_menu_open,
            modal_open,
        } = props;
        let suppress_tips = modal_open || toc_popover_open || actions_menu_open;
        let actions_tip = SharedString::from(format!(
            "{} ({})",
            s.reader_actions_tooltip,
            format_shortcut("Mod+K")
        ));

        TitleBar::new().h(px(36.0)).bg(pal.bg).border_b_0().child(
            div()
                .id("focus-title-bar")
                .debug_selector(|| "focus-title-bar".to_string())
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .h_full()
                        .flex()
                        .items_center()
                        .when(
                            toc_mode == ReaderTocMode::Docked && docked_rail_cap_width > 0.5,
                            |el| {
                                el.w(px(docked_rail_cap_width))
                                    .flex_shrink_0()
                                    .border_r_1()
                                    .border_color(pal.border_subtle)
                            },
                        )
                        .when(toc_mode == ReaderTocMode::Popover, |el| {
                            el.pl_1().child(
                                UiButton::new("reader-toc-trigger")
                                    .tone(if toc_popover_open {
                                        ActionTone::SoftAccent
                                    } else {
                                        ActionTone::Ghost
                                    })
                                    .compact()
                                    .icon(IconName::PanelLeftOpen)
                                    .trailing_icon(IconName::ChevronDown)
                                    .in_titlebar()
                                    .debug_selector(|| "reader-toc-trigger".to_string())
                                    .tooltip_opt(
                                        (!suppress_tips).then(|| SharedString::from(s.reader_toc_show)),
                                    )
                                    .child_el(
                                        div()
                                            .max_w(px(180.0))
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child(active_heading_title),
                                    )
                                    .child_el(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.0))
                                            .text_color(if toc_popover_open {
                                                pal.accent
                                            } else {
                                                pal.text_muted
                                            })
                                            .font_features(tnum_features())
                                            .child(format!("{}/{}", active_toc_pos + 1, toc_len)),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.overlays.reader.close_actions_menu();
                                        if this.overlays.reader.toc_popover_open {
                                            this.overlays.reader.close_toc_popover();
                                        } else {
                                            this.overlays.reader.toc_popover_open = true;
                                            this.overlays.reader.toc_popover_selected = Some(active_toc_pos);
                                            this.overlays
                                                .reader
                                                .toc_scroll_handle
                                                .scroll_to_item(active_toc_pos);
                                        }
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .child(
                    div()
                        .h_full()
                        .pr_2p5()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            UiButton::new("reader-actions-btn")
                                .ghost()
                                .compact()
                                .selected(actions_menu_open)
                                .icon(IconName::Ellipsis)
                                .in_titlebar()
                                .debug_selector(|| "reader-actions-btn".to_string())
                                .tooltip_opt((!suppress_tips).then_some(actions_tip))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.overlays.reader.actions_menu_open;
                                    this.overlays.reader.close_toc_popover();
                                    this.overlays.reader.actions_menu_open = next;
                                    cx.notify();
                                })),
                        )
                        .child(
                            UiButton::new("reader-exit-btn")
                                .ghost()
                                .compact()
                                .icon(IconName::X)
                                .in_titlebar()
                                .debug_selector(|| "reader-exit-btn".to_string())
                                .tooltip_opt(
                                    (!suppress_tips).then(|| SharedString::from(s.reader_exit_tooltip)),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_reader_mode(window, cx);
                                })),
                        ),
                ),
        )
    }
}
