use super::*;

impl DaemonWorkbenchView {
    pub(super) fn render_sidebar(
        &self,
        buffers: &[crate::protocol::BufferDto],
        active_buf: Option<&str>,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = t(self.prefs.locale);
        let trash_badge = if self.sync.trash_pending_confirm() > 0 {
            self.sync.trash_pending_confirm()
        } else {
            self.sync.trash_count()
        };

        let sidebar_w = self.prefs.sidebar_width.clamp(180.0, 320.0);
        let drag_frame_gen = self.drag.frame_gen;
        let sb_bounds_cell = self.drag.sidebar_bounds.clone();
        div()
            .id("editorial-sidebar")
            .debug_selector(|| "editorial-sidebar".to_string())
            .relative()
            .w(px(sidebar_w))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(pal.bg_elev)
            .border_r_1()
            .border_color(pal.border_subtle)
            .child(
                canvas(
                    move |bounds, _, _| {
                        *sb_bounds_cell.borrow_mut() = Some((drag_frame_gen, bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(px(18.0))
                    .pr(px(14.0))
                    .py_2()
                    .child(
                        div()
                            .text_size(px(SIZE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child(s.sidebar_title),
                    )
                    .child(
                        UiButton::new("sb-new-buf")
                            .ghost()
                            .compact()
                            .icon(IconName::Plus)
                            .tooltip(s.sidebar_create)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_new_buffer_modal(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("sb-buffers-scroll")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .px_2()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(buffers.iter().enumerate().map(|(ix, buf)| {
                        let is_active = active_buf == Some(buf.id.as_str());
                        let is_menu_open =
                            self.menus.sidebar_menu_buffer_id.as_deref() == Some(buf.id.as_str());
                        let bid = buf.id.clone();
                        let bid_rclick = buf.id.clone();
                        let bid_more = buf.id.clone();
                        let bid_measure = buf.id.clone();
                        let count = buf.block_count.unwrap_or(0);
                        let sb_anchor_map = self.menus.sidebar_anchor_bounds.clone();
                        let sb_row_bounds_cell = self.drag.sidebar_row_bounds.clone();
                        let bid_drag_measure = buf.id.clone();
                        let is_drop_target = matches!(
                            &self.drag.active_target,
                            Some(BlockDropTarget::IntoBuffer { buffer_id, .. }) if buffer_id == &buf.id
                        );
                        let weak_sb = cx.entity().downgrade();
                        let group_name = SharedString::from(format!("sb-buf-grp-{ix}"));

                        let bid_dbg = buf.id.clone();
                        div()
                            .id(("sb-buf-row", ix))
                            .debug_selector(move || format!("sb-buf-row:{bid_dbg}"))
                            .group(group_name.clone())
                            .relative()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .border_1()
                            .cursor_pointer()
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        sb_row_bounds_cell
                                            .borrow_mut()
                                            .insert(bid_drag_measure.clone(), (drag_frame_gen, bounds));
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .when(is_drop_target, |el| {
                                el.bg(pal.accent_soft).border_color(pal.border_focus)
                            })
                            .when(!is_drop_target && is_active, |el| {
                                el.bg(if pal.is_dark { pal.bg_control } else { pal.bg_card })
                                    .border_color(if pal.is_dark {
                                        pal.glass_rim
                                    } else {
                                        pal.border_subtle
                                    })
                                    .shadow(shadow_control(pal))
                            })
                            .when(!is_drop_target && !is_active, |el| {
                                el.border_color(transparent_black())
                                    .hover(|h| h.bg(pal.bg_hover))
                                    .active(|a| a.bg(pal.bg_active))
                            })
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.clear_overflow_menu_state();
                                    this.menus.sidebar_menu_buffer_id = Some(bid_rclick.clone());
                                    cx.notify();
                                }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.switch_buffer(bid.clone(), cx);
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(SIZE_UI))
                                    .font_weight(if is_active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_active { pal.text } else { pal.text_secondary })
                                    .child(buf.name.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .relative()
                                            .child(
                                                canvas(
                                                    move |bounds, window, _| {
                                                        let mut map = sb_anchor_map.borrow_mut();
                                                        let prev = map.insert(bid_measure.clone(), bounds);
                                                        if is_menu_open {
                                                            let scrolled_y = prev.is_some_and(|p| {
                                                                (p.origin.y - bounds.origin.y).abs() > px(2.0)
                                                            });
                                                            let moved_x = prev.is_none_or(|p| {
                                                                (p.origin.x - bounds.origin.x).abs() > px(0.5)
                                                            });
                                                            if scrolled_y {
                                                                let weak = weak_sb.clone();
                                                                let expected = bid_measure.clone();
                                                                window.on_next_frame(move |_, cx| {
                                                                    let _ = weak.update(cx, |this, cx| {
                                                                        if this
                                                                            .menus
                                                                            .sidebar_menu_buffer_id
                                                                            .as_deref()
                                                                            == Some(expected.as_str())
                                                                        {
                                                                            this.menus
                                                                                .sidebar_menu_buffer_id =
                                                                                None;
                                                                            cx.notify();
                                                                        }
                                                                    });
                                                                });
                                                            } else if moved_x {
                                                                window.request_animation_frame();
                                                            }
                                                        }
                                                    },
                                                    |_, _, _, _| {},
                                                )
                                                .absolute()
                                                .size_full()
                                                .top_0()
                                                .left_0(),
                                            )
                                            .child(
                                                div()
                                                    .id(("sb-buf-more", ix))
                                                    .w(px(22.0))
                                                    .h(px(22.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .when(!is_menu_open && !is_active, |el| {
                                                        el.opacity(0.0).group_hover(group_name.clone(), |s| {
                                                            s.opacity(1.0)
                                                        })
                                                    })
                                                    .hover(|h| h.bg(pal.bg_hover))
                                                    .active(|a| a.bg(pal.bg_active))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.clear_overflow_menu_state();
                                                        this.menus.sidebar_menu_buffer_id =
                                                            if this.menus.sidebar_menu_buffer_id.as_deref()
                                                                == Some(bid_more.as_str())
                                                            {
                                                                None
                                                            } else {
                                                                Some(bid_more.clone())
                                                            };
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        Icon::new(IconName::Ellipsis)
                                                            .with_size(px(13.0))
                                                            .text_color(pal.text_secondary),
                                                    ),
                                            ),
                                    )
                                    .child(if is_drop_target {
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(999.0))
                                            .bg(pal.bg_card)
                                            .text_size(px(SIZE_MICRO))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.accent)
                                            .whitespace_nowrap()
                                            .child(s.block_drop_here)
                                            .into_any_element()
                                    } else {
                                        div()
                                            .text_size(px(SIZE_MICRO))
                                            .text_color(pal.text_muted)
                                            .font_features(tnum_features())
                                            .child(count.to_string())
                                            .into_any_element()
                                    }),
                            )
                    })),
            )
            .child({
                let trash_label = if trash_badge > 0 {
                    format_count(s.topbar_trash_count, trash_badge)
                } else {
                    s.topbar_trash.to_string()
                };
                let trash_active = self.drawers.active_drawer == ActiveDrawer::Trash;
                let plugins_active = self.overlays.active_modal == ActiveModal::PluginsManager;
                let shares_active = matches!(
                    self.overlays.active_modal,
                    ActiveModal::SharesManager | ActiveModal::ShareBlock { .. }
                );
                let shares_badge = self.drawers.shares_panel.active_total();
                let devices_active = self.overlays.active_modal == ActiveModal::DevicesAndSpace
                    || self.drawers.active_drawer == ActiveDrawer::DevicesAndSpace;
                let shortcuts_active = self.overlays.active_modal == ActiveModal::Shortcuts;

                let nav_row = |id: &'static str,
                               icon: IconName,
                               label: String,
                               badge: Option<String>,
                               active: bool,
                               badge_warn: bool| {
                    div()
                        .id(id)
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .border_1()
                        .cursor_pointer()
                        .when(active, |el| {
                            el.bg(if pal.is_dark { pal.bg_control } else { pal.bg_card })
                                .border_color(if pal.is_dark {
                                    pal.glass_rim
                                } else {
                                    pal.border_subtle
                                })
                                .shadow(shadow_control(pal))
                        })
                        .when(!active, |el| {
                            el.border_color(transparent_black())
                                .hover(|h| h.bg(pal.bg_hover))
                                .active(|a| a.bg(pal.bg_active))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(16.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .text_sm()
                                        .text_color(if active { pal.text } else { pal.text_muted })
                                        .child(icon),
                                )
                                .child(
                                    div()
                                        .text_size(px(SIZE_UI))
                                        .font_weight(if active {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if active { pal.text } else { pal.text_secondary })
                                        .child(label),
                                ),
                        )
                        .when_some(badge, |el, b| {
                            el.child(
                                div()
                                    .text_size(px(SIZE_MICRO))
                                    .font_features(tnum_features())
                                    .text_color(if badge_warn { pal.amber } else { pal.text_muted })
                                    .child(b),
                            )
                        })
                };

                let _ = trash_label;
                div()
                    .px_2()
                    .pt_2()
                    .pb(px(28.0))
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        nav_row(
                            "sb-nav-trash",
                            IconName::Trash,
                            s.topbar_trash.to_string(),
                            (trash_badge > 0).then(|| trash_badge.to_string()),
                            trash_active,
                            self.sync.trash_pending_confirm() > 0,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_drawer(ActiveDrawer::Trash, cx);
                        })),
                    )
                    .child(
                        nav_row(
                            "sb-nav-plugins",
                            IconName::Puzzle,
                            s.topbar_plugins.to_string(),
                            None,
                            plugins_active,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_plugins_modal(cx);
                        })),
                    )
                    .child(
                        nav_row(
                            "sb-nav-shares",
                            IconName::Share2,
                            if self.prefs.locale == Locale::ZhCn {
                                "分享管理".to_string()
                            } else {
                                "Shared Links".to_string()
                            },
                            (shares_badge > 0).then(|| shares_badge.to_string()),
                            shares_active,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_shares_manager_modal(SharesManagerTab::Links, cx);
                        })),
                    )
                    .child(
                        nav_row(
                            "sb-nav-devices",
                            IconName::Laptop,
                            s.devices_title.to_string(),
                            None,
                            devices_active,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                        })),
                    )
                    .child(
                        nav_row(
                            "sb-nav-shortcuts",
                            IconName::Keyboard,
                            s.topbar_shortcuts.to_string(),
                            None,
                            shortcuts_active,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_overflow_menu_state();
                            this.menus.sidebar_menu_buffer_id = None;
                            this.overlays.active_modal = ActiveModal::Shortcuts;
                            cx.notify();
                        })),
                    )
            })
            .into_any_element()
    }

    pub(super) fn render_overflow_menu_overlay(
        &mut self,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(block_id) = self.menus.overflow_menu_block_id.clone() else {
            return Vec::new();
        };
        if let Some(open_y) = self.menus.overflow_menu_open_scroll_y
            && (self.blocks.scroll_handle.offset().y - open_y).abs() > px(2.0)
        {
            self.clear_overflow_menu_state();
            return Vec::new();
        }
        let Some((is_first_block, is_last_block, is_blk_locked, heads, block_lang)) = ({
            let ordered = self.sync.ordered_blocks();
            ordered
                .iter()
                .position(|entry| entry.confirmed.id == block_id)
                .and_then(|ix| {
                    let entry = ordered[ix];
                    if entry.is_locked() && self.vault.is_locked() {
                        None
                    } else {
                        Some((
                            ix == 0,
                            ix + 1 == ordered.len(),
                            entry.is_locked(),
                            entry.confirmed.head_op_ids.clone(),
                            entry.confirmed.lang.clone(),
                        ))
                    }
                })
        }) else {
            return Vec::new();
        };
        let Some(trigger_bounds) = self
            .menus
            .overflow_anchor_bounds
            .borrow()
            .get(&block_id)
            .copied()
            .filter(|b| b.size.width > px(0.0) && b.size.height > px(0.0))
        else {
            return Vec::new();
        };

        let s = t(self.prefs.locale);
        let lid = self.local_id_for(&block_id);
        let menu_data = build_block_plugin_menu_groups(
            self.prefs.locale,
            &block_lang,
            is_blk_locked,
            !self.vault.is_locked(),
            &self.drawers.plugin_manager.catalog,
        );
        let has_plugin_output = self.has_block_plugin_footer(&block_id, is_blk_locked);
        let show_plugins_row = menu_data.total_actions > 0
            || has_plugin_output
            || !self.drawers.plugin_manager.catalog.is_empty();

        let b_hist = block_id.clone();
        let b_lock = block_id.clone();
        let b_hint = block_id.clone();
        let b_up = block_id.clone();
        let b_dn = block_id.clone();
        let b_new = block_id.clone();
        let b_del = block_id.clone();
        let b_out = block_id.clone();
        let b_out_sub = block_id.clone();

        let primary_bounds_cell = self.menus.overflow_menu_bounds.clone();
        let sub_bounds_for_primary = self.menus.overflow_plugins_submenu_bounds.clone();
        let sub_trigger_bounds_cell = self.menus.overflow_plugins_trigger_bounds.clone();
        let primary_bounds_for_sub = self.menus.overflow_menu_bounds.clone();
        let sub_bounds_cell = self.menus.overflow_plugins_submenu_bounds.clone();

        let hover_close_sub = || {
            cx.listener(|this, &hovered, _, cx| {
                if hovered
                    && this.menus.overflow_plugins_submenu_open
                    && !this.menus.overflow_plugins_opened_by_click
                    && this.menus.overflow_plugin_filter_query.trim().is_empty()
                {
                    this.menus.overflow_plugins_submenu_open = false;
                    this.menus.overflow_plugin_selected_index = 0;
                    *this.menus.overflow_plugins_submenu_bounds.borrow_mut() = None;
                    cx.notify();
                }
            })
        };

        let mut menu_panel = ui_popover_surface(("ov-popover", lid.0), R_POPOVER, pal)
            .w(px(218.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(6.0))
            .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                let inside_sub = sub_bounds_for_primary
                    .borrow()
                    .is_some_and(|b| b.contains(&ev.position));
                if !trigger_bounds.contains(&ev.position)
                    && !inside_sub
                    && this.menus.overflow_menu_block_id.as_deref() == Some(b_out.as_str())
                {
                    this.clear_overflow_menu_state();
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        *primary_bounds_cell.borrow_mut() = Some(bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .when(!is_blk_locked, |el| {
                let b_reader_ov = block_id.clone();
                el.child(
                    render_menu_item(
                        ("ov-reader", lid.0),
                        IconName::BookOpen,
                        s.topbar_reader,
                        false,
                        false,
                        pal,
                    )
                    .on_hover(hover_close_sub())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.clear_overflow_menu_state();
                        this.open_reader_for_block(&b_reader_ov, window, cx);
                    })),
                )
            })
            .child({
                let b_copy_id = block_id.clone();
                render_overflow_copy_id_item(
                    lid.0,
                    &block_id,
                    s.block_copy_id,
                    cx.theme().mono_font_family.clone(),
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    this.copy_block_id_to_clipboard(&b_copy_id, window, cx);
                }))
            })
            .child(
                render_menu_item(
                    ("ov-hist", lid.0),
                    IconName::Clock,
                    s.block_history,
                    false,
                    false,
                    pal,
                )
                .debug_selector(|| "ov-menu-hist".to_string())
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    this.blocks.focused_block_id = Some(b_hist.clone());
                    this.drawers.active_drawer = ActiveDrawer::History;
                    this.bridge.send(BgCommand::LoadBlockHistory {
                        block_id: b_hist.clone(),
                        is_locked: is_blk_locked,
                    });
                    cx.notify();
                })),
            )
            .when(!is_blk_locked || !self.vault.is_locked(), |el| {
                let b_share = block_id.clone();
                el.child(
                    render_menu_item(
                        ("ov-share", lid.0),
                        IconName::Share2,
                        if self.prefs.locale == Locale::ZhCn {
                            "分享内容块..."
                        } else {
                            "Share Block..."
                        },
                        false,
                        false,
                        pal,
                    )
                    .on_hover(hover_close_sub())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.clear_overflow_menu_state();
                        this.open_share_block_modal(b_share.clone(), cx);
                    })),
                )
            })
            .child(
                render_menu_item(
                    ("ov-lock", lid.0),
                    if is_blk_locked {
                        IconName::LockOpen
                    } else {
                        IconName::Lock
                    },
                    if is_blk_locked {
                        s.block_unlock_to_standard
                    } else {
                        s.block_lock
                    },
                    false,
                    false,
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    if is_blk_locked {
                        this.unlock_block_to_tier1(&b_lock, window, cx);
                    } else {
                        this.lock_block_by_id(&b_lock, window, cx);
                    }
                })),
            )
            .when(is_blk_locked, |el| {
                el.child(
                    render_menu_item(
                        ("ov-vault-hint", lid.0),
                        IconName::Pencil,
                        s.block_vault_hint_edit,
                        false,
                        false,
                        pal,
                    )
                    .on_hover(hover_close_sub())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.clear_overflow_menu_state();
                        this.open_edit_vault_hint_modal(&b_hint, window, cx);
                    })),
                )
            });

        if show_plugins_row {
            let sub_open = self.menus.overflow_plugins_submenu_open;
            let count_badge = (menu_data.total_actions > 0).then(|| menu_data.total_actions.to_string());
            menu_panel = menu_panel
                .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    *sub_trigger_bounds_cell.borrow_mut() = Some(bounds);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(
                            render_menu_item(
                                ("ov-plugins", lid.0),
                                IconName::Puzzle,
                                s.block_plugins_submenu,
                                false,
                                false,
                                pal,
                            )
                            .debug_selector(|| "ov-menu-plugins".to_string())
                            .when(sub_open, |el| el.bg(pal.bg_active))
                            .on_hover(cx.listener(|this, &hovered, window, cx| {
                                if hovered && !this.menus.overflow_plugins_submenu_open {
                                    this.menus.overflow_plugins_submenu_open = true;
                                    this.menus.overflow_plugin_selected_index = 0;
                                    this.clamp_overflow_submenu_selection();
                                    this.inputs
                                        .overflow_plugin_filter_input
                                        .update(cx, |st, cx| st.focus(window, cx));
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                let next = !this.menus.overflow_plugins_submenu_open;
                                this.menus.overflow_plugins_submenu_open = next;
                                this.menus.overflow_plugins_opened_by_click = next;
                                this.menus.overflow_plugin_selected_index = 0;
                                if next {
                                    this.clamp_overflow_submenu_selection();
                                    this.inputs
                                        .overflow_plugin_filter_input
                                        .update(cx, |st, cx| st.focus(window, cx));
                                } else {
                                    this.menus.overflow_plugin_filter_query.clear();
                                    this.inputs
                                        .overflow_plugin_filter_input
                                        .update(cx, |st, cx| st.set_value("", window, cx));
                                    *this.menus.overflow_plugins_submenu_bounds.borrow_mut() = None;
                                }
                                cx.notify();
                            }))
                            .when_some(count_badge, |el, badge| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(pal.bg_inset)
                                        .text_xs()
                                        .text_color(pal.text_muted)
                                        .font_features(tnum_features())
                                        .child(badge),
                                )
                            })
                            .child(
                                div().flex_shrink_0().flex().items_center().child(
                                    Icon::new(IconName::ChevronRight)
                                        .with_size(px(12.0))
                                        .text_color(if sub_open { pal.accent } else { pal.text_muted }),
                                ),
                            ),
                        ),
                );
        }

        menu_panel =
            menu_panel.children(self.render_overflow_fold_items(&block_id, lid, pal, hover_close_sub, cx));
        let can_move_to_notebook = self.sync.buffers().len() > 1;
        let b_move_buf = block_id.clone();
        menu_panel = menu_panel
            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
            .child(
                render_menu_item(
                    ("ov-up", lid.0),
                    IconName::ArrowUp,
                    s.block_move_up,
                    false,
                    is_first_block,
                    pal,
                )
                .on_hover(hover_close_sub())
                .when(!is_first_block, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.clear_overflow_menu_state();
                        this.move_block_relative(&b_up, -1);
                        cx.notify();
                    }))
                }),
            )
            .child(
                render_menu_item(
                    ("ov-dn", lid.0),
                    IconName::ArrowDown,
                    s.block_move_down,
                    false,
                    is_last_block,
                    pal,
                )
                .on_hover(hover_close_sub())
                .when(!is_last_block, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.clear_overflow_menu_state();
                        this.move_block_relative(&b_dn, 1);
                        cx.notify();
                    }))
                }),
            )
            .child(
                render_menu_item(
                    ("ov-move-buf", lid.0),
                    IconName::FolderInput,
                    s.block_move_to_notebook,
                    false,
                    !can_move_to_notebook,
                    pal,
                )
                .debug_selector(|| "ov-menu-move-buf".to_string())
                .on_hover(hover_close_sub())
                .when(can_move_to_notebook, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.clear_overflow_menu_state();
                        this.overlays.active_modal = ActiveModal::MoveBlockToBuffer {
                            block_id: b_move_buf.clone(),
                        };
                        cx.notify();
                    }))
                }),
            )
            .child(
                render_menu_item(
                    ("ov-new", lid.0),
                    IconName::Plus,
                    s.block_new_below,
                    false,
                    false,
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    this.create_new_block_after(Some(b_new.clone()), cx);
                })),
            )
            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
            .child(
                render_menu_item(
                    ("ov-del", lid.0),
                    IconName::Trash,
                    s.block_trash,
                    true,
                    false,
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    this.bridge.send(BgCommand::DeleteBlock {
                        block_id: b_del.clone(),
                        expected_heads: heads.clone(),
                    });
                    cx.notify();
                })),
            );

        let mut layers = vec![
            deferred(
                Positioner::side(trigger_bounds)
                    .placement(Placement::Bottom)
                    .align(Align::End)
                    .offset(px(4.0))
                    .margin(px(8.0))
                    .occlude()
                    .child(menu_panel),
            )
            .with_priority(POPUP_PRIORITY)
            .into_any_element(),
        ];

        if self.menus.overflow_plugins_submenu_open {
            let sub_anchor = self
                .menus
                .overflow_plugins_trigger_bounds
                .borrow()
                .filter(|b| b.size.width > px(0.0) && b.size.height > px(0.0))
                .unwrap_or(trigger_bounds);
            let (ctx_actions, global_actions) =
                partition_overflow_submenu_actions(&menu_data, &self.menus.overflow_plugin_filter_query);
            let filtered_count = ctx_actions.len() + global_actions.len();
            let show_filter =
                menu_data.total_actions >= 6 || !self.menus.overflow_plugin_filter_query.trim().is_empty();

            let mut submenu_panel = ui_popover_surface(("ov-plugins-sub", lid.0), R_POPOVER, pal)
                .w(px(308.0))
                .flex()
                .flex_col()
                .on_scroll(|_, _, cx| {
                    cx.stop_propagation();
                })
                .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let inside_primary = primary_bounds_for_sub
                        .borrow()
                        .is_some_and(|b| b.contains(&ev.position));
                    if !trigger_bounds.contains(&ev.position)
                        && !inside_primary
                        && this.menus.overflow_menu_block_id.as_deref() == Some(b_out_sub.as_str())
                    {
                        this.clear_overflow_menu_state();
                        cx.notify();
                    }
                }))
                .child(
                    canvas(
                        move |bounds, _, _| {
                            *sub_bounds_cell.borrow_mut() = Some(bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );

            if show_filter {
                submenu_panel = submenu_panel.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2p5()
                        .py_1p5()
                        .border_b_1()
                        .border_color(pal.border_subtle)
                        .bg(pal.bg_elev)
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .child(IconName::Search),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.inputs.overflow_plugin_filter_input)
                                    .appearance(false)
                                    .cleanable(true),
                            ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .font_features(tnum_features())
                                .child(format!("{filtered_count}/{}", menu_data.total_actions)),
                        ),
                );
            }

            let mut scroll_body = div()
                .id(("ov-plugins-scroll", lid.0))
                .w_full()
                .max_h(px(340.0))
                .overflow_y_scroll()
                .track_scroll(&self.menus.overflow_plugins_scroll_handle)
                .vertical_scrollbar(&self.menus.overflow_plugins_scroll_handle)
                .p_1p5()
                .flex()
                .flex_col()
                .gap_1();

            if filtered_count == 0 {
                scroll_body =
                    scroll_body.child(div().px_2().py_4().text_xs().text_color(pal.text_muted).child(
                        if self.menus.overflow_plugin_filter_query.trim().is_empty() {
                            s.block_plugins_empty_available
                        } else {
                            s.block_plugins_empty_match
                        },
                    ));
            } else {
                let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
                let show_sections = !ctx_actions.is_empty() && !global_actions.is_empty();
                let sections: Vec<(&str, Vec<crate::plugin_catalog::BlockPluginMenuAction>)> = vec![
                    (
                        if is_zh {
                            "当前块适用"
                        } else {
                            "For this block"
                        },
                        ctx_actions,
                    ),
                    (
                        if is_zh {
                            "通用与全局动作"
                        } else {
                            "General & workspace"
                        },
                        global_actions,
                    ),
                ];
                let selected_idx = self.menus.overflow_plugin_selected_index;
                let mut flat_idx = 0usize;
                let mut rendered_sections = 0usize;

                for (sec_label, sec_items) in sections {
                    if sec_items.is_empty() {
                        continue;
                    }
                    if show_sections {
                        scroll_body = scroll_body.child(
                            div()
                                .w_full()
                                .px_2()
                                .when(rendered_sections > 0, |d| {
                                    d.mt_1().pt_1p5().border_t_1().border_color(pal.border_subtle)
                                })
                                .pb(px(2.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_muted)
                                .child(sec_label),
                        );
                    }
                    rendered_sections += 1;

                    let mut last_plugin_id: Option<String> = None;
                    for act in sec_items {
                        if last_plugin_id.as_deref() != Some(act.plugin_id.as_str()) {
                            let is_first_in_sec = last_plugin_id.is_none();
                            last_plugin_id = Some(act.plugin_id.clone());
                            scroll_body = scroll_body.child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_2()
                                    .py(px(3.0))
                                    .when(!is_first_in_sec, |el| {
                                        el.mt(px(2.0)).pt_1().border_t_1().border_color(pal.border_subtle)
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(act.plugin_name.clone()),
                                    )
                                    .when(act.is_tier2, |el| {
                                        el.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(pal.amber_soft)
                                                .text_xs()
                                                .text_color(pal.amber)
                                                .child(s.plugins_runtime_vault_safe),
                                        )
                                    }),
                            );
                        }

                        let slot_icon = match act.slot {
                            PluginSlot::Transform => IconName::Code,
                            PluginSlot::Inspector => IconName::Eye,
                            PluginSlot::Command | PluginSlot::Reactor => IconName::Terminal,
                        };
                        let disabled = act.disabled_reason.is_some();
                        let is_selected = !disabled && flat_idx == selected_idx;
                        flat_idx += 1;

                        let b_act = block_id.clone();
                        let pid_act = act.plugin_id.clone();
                        let act_id = act.action_id.clone();
                        let slot = act.slot;
                        let is_tier2 = act.is_tier2;
                        let row_id = SharedString::from(format!(
                            "ov-plug-act-{}-{}-{}-{}-{}",
                            lid.0,
                            act.plugin_id,
                            act.slot.as_str(),
                            act.action_id,
                            usize::from(act.is_lang_specific),
                        ));
                        let debug_pid = act.plugin_id.clone();
                        let debug_slot = act.slot.as_str();
                        let debug_aid = act.action_id.clone();
                        let tip_title: SharedString = act.title.clone().into();
                        let tip_desc: SharedString = act.description.clone().into();
                        let tip_disabled: Option<SharedString> = act.disabled_reason.clone().map(Into::into);

                        scroll_body = scroll_body.child(
                            div()
                                .id(row_id)
                                .debug_selector(move || {
                                    format!("ov-plug-act:{debug_pid}:{debug_slot}:{debug_aid}")
                                })
                                .w_full()
                                .flex()
                                .items_start()
                                .gap_2()
                                .px_2()
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .when(is_selected, |el| el.bg(pal.accent_soft))
                                .tooltip_show_delay(COMMAND_TOOLTIP_SHOW_DELAY)
                                .tooltip(move |window, cx| {
                                    build_command_description_tooltip(
                                        tip_title.clone(),
                                        tip_desc.clone(),
                                        tip_disabled.clone(),
                                        window,
                                        cx,
                                    )
                                })
                                .when(disabled, |el| el.cursor_default().opacity(0.65))
                                .when(!disabled, |el| {
                                    el.cursor_pointer()
                                        .hover(|h| h.bg(pal.bg_hover))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.clear_overflow_menu_state();
                                            this.inputs
                                                .overflow_plugin_filter_input
                                                .update(cx, |st, cx| st.set_value("", window, cx));
                                            this.invoke_plugin_for_block(
                                                &b_act, &pid_act, slot, &act_id, is_tier2, window, cx,
                                            );
                                            cx.notify();
                                        }))
                                })
                                .child(
                                    div()
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .mt(px(1.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .text_color(if is_selected { pal.accent } else { pal.text_muted })
                                        .child(slot_icon),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .whitespace_nowrap()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(if disabled {
                                                            pal.text_muted
                                                        } else {
                                                            pal.text
                                                        })
                                                        .child(act.title.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(4.0))
                                                        .rounded(px(3.0))
                                                        .bg(pal.bg_inset)
                                                        .text_xs()
                                                        .text_color(pal.text_muted)
                                                        .child(act.slot_label),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .text_color(if act.disabled_reason.is_some() {
                                                    pal.amber
                                                } else {
                                                    pal.text_muted
                                                })
                                                .child(
                                                    act.disabled_reason
                                                        .clone()
                                                        .unwrap_or_else(|| act.description.clone()),
                                                ),
                                        ),
                                ),
                        );
                    }
                }
            }

            submenu_panel = submenu_panel.child(scroll_body);

            let b_clr = block_id.clone();
            let mut footer = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .p_1p5()
                .border_t_1()
                .border_color(pal.border_subtle)
                .bg(pal.bg_elev);

            if menu_data.hidden_tier1_count > 0 {
                footer = footer.child(
                    div()
                        .px_2()
                        .py(px(2.0))
                        .text_xs()
                        .text_color(pal.text_muted)
                        .child(format_count(
                            s.block_plugins_locked_hidden,
                            menu_data.hidden_tier1_count,
                        )),
                );
            }
            if has_plugin_output {
                footer = footer.child(
                    render_menu_item(
                        ("ov-plug-clr", lid.0),
                        IconName::Eraser,
                        s.block_plugins_clear_output,
                        false,
                        false,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.dismiss_block_plugin_footer(&b_clr, cx);
                        this.clear_overflow_menu_state();
                        this.inputs
                            .overflow_plugin_filter_input
                            .update(cx, |st, cx| st.set_value("", window, cx));
                        cx.notify();
                    })),
                );
            }
            footer = footer.child(
                render_menu_item(
                    ("ov-plug-mgr", lid.0),
                    IconName::Puzzle,
                    s.block_plugins_manage,
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.inputs
                        .overflow_plugin_filter_input
                        .update(cx, |st, cx| st.set_value("", window, cx));
                    this.open_plugins_modal(cx);
                })),
            );
            submenu_panel = submenu_panel.child(footer);

            layers.push(
                deferred(
                    Positioner::side(sub_anchor)
                        .placement(Placement::Left)
                        .align(Align::Start)
                        .offset(px(4.0))
                        .margin(px(8.0))
                        .occlude()
                        .child(submenu_panel),
                )
                .with_priority(POPUP_PRIORITY + 1)
                .into_any_element(),
            );
        }

        layers
    }

    pub(super) fn render_sidebar_menu_overlay(
        &self,
        buffers: &[crate::protocol::BufferDto],
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let buffer_id = self.menus.sidebar_menu_buffer_id.clone()?;
        let ix = buffers.iter().position(|b| b.id == buffer_id)?;
        let buf = &buffers[ix];
        let trigger_bounds = self
            .menus
            .sidebar_anchor_bounds
            .borrow()
            .get(&buffer_id)
            .copied()
            .filter(|b| b.size.width > px(0.0) && b.size.height > px(0.0))?;

        let s = t(self.prefs.locale);
        let is_first = ix == 0;
        let is_last = ix + 1 == buffers.len();
        let can_delete = buffers.len() > 1;
        let count = buf.block_count.unwrap_or(0);
        let bid_rename = buf.id.clone();
        let bid_up = buf.id.clone();
        let bid_dn = buf.id.clone();
        let bid_del = buf.id.clone();
        let bid_out = buf.id.clone();
        let name_rename = buf.name.clone();
        let name_del = buf.name.clone();
        let prev_buf_id = if ix > 0 {
            Some(buffers[ix - 1].id.clone())
        } else {
            None
        };
        let next_buf_id = if ix + 1 < buffers.len() {
            Some(buffers[ix + 1].id.clone())
        } else {
            None
        };

        let menu_panel = ui_popover_surface(("sb-buf-popover", ix), R_POPOVER, pal)
            .w(px(188.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(6.0))
            .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                if !trigger_bounds.contains(&ev.position)
                    && this.menus.sidebar_menu_buffer_id.as_deref() == Some(bid_out.as_str())
                {
                    this.menus.sidebar_menu_buffer_id = None;
                    cx.notify();
                }
            }))
            .child(
                render_menu_item(
                    ("sb-ov-rename", ix),
                    IconName::Pencil,
                    s.sidebar_rename,
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.menus.sidebar_menu_buffer_id = None;
                    this.inputs.buffer_name_input.update(cx, |st, cx| {
                        st.set_value(name_rename.clone(), window, cx);
                        st.focus(window, cx);
                    });
                    this.overlays.active_modal = ActiveModal::RenameBuffer {
                        buffer_id: bid_rename.clone(),
                        current_name: name_rename.clone(),
                    };
                    cx.notify();
                })),
            )
            .child(
                render_menu_item(
                    ("sb-ov-up", ix),
                    IconName::ArrowUp,
                    s.sidebar_move_up,
                    false,
                    is_first,
                    pal,
                )
                .when(!is_first, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.menus.sidebar_menu_buffer_id = None;
                        if let Some(before_id) = prev_buf_id.clone() {
                            this.bridge.send(BgCommand::PatchBuffer {
                                buffer_id: bid_up.clone(),
                                request: PatchBufferRequest {
                                    name: None,
                                    before_id: Some(before_id),
                                    after_id: None,
                                },
                            });
                        }
                        cx.notify();
                    }))
                }),
            )
            .child(
                render_menu_item(
                    ("sb-ov-dn", ix),
                    IconName::ArrowDown,
                    s.sidebar_move_down,
                    false,
                    is_last,
                    pal,
                )
                .when(!is_last, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.menus.sidebar_menu_buffer_id = None;
                        if let Some(after_id) = next_buf_id.clone() {
                            this.bridge.send(BgCommand::PatchBuffer {
                                buffer_id: bid_dn.clone(),
                                request: PatchBufferRequest {
                                    name: None,
                                    before_id: None,
                                    after_id: Some(after_id),
                                },
                            });
                        }
                        cx.notify();
                    }))
                }),
            )
            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
            .child(
                render_menu_item(
                    ("sb-ov-del", ix),
                    IconName::Trash,
                    s.sidebar_delete,
                    true,
                    !can_delete,
                    pal,
                )
                .when(can_delete, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.menus.sidebar_menu_buffer_id = None;
                        this.overlays.active_modal = ActiveModal::ConfirmDeleteBuffer {
                            buffer_id: bid_del.clone(),
                            name: name_del.clone(),
                            block_count: count,
                        };
                        cx.notify();
                    }))
                }),
            );

        Some(
            deferred(
                Positioner::side(trigger_bounds)
                    .placement(Placement::Bottom)
                    .align(Align::Start)
                    .offset(px(4.0))
                    .margin(px(8.0))
                    .occlude()
                    .child(menu_panel),
            )
            .with_priority(POPUP_PRIORITY)
            .into_any_element(),
        )
    }
}
