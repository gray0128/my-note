use super::*;

impl Render for DaemonWorkbenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drag.frame_gen = self.drag.frame_gen.wrapping_add(1);
        self.sync_drag_state_with_gpui(cx);
        let pal = EditorialPalette::from_cx(cx);
        let s = t(self.prefs.locale);
        let viewport_w = f32::from(window.viewport_size().width).max(640.0);
        let viewport_h = f32::from(window.viewport_size().height).max(480.0);
        self.measure.last_viewport_width = viewport_w;
        self.measure.last_rem_size_x10 = (f32::from(window.rem_size()) * 10.0).round() as u32;

        let reader_entry_valid = self.overlays.reader.block_id.as_deref().is_some_and(|bid| {
            self.sync
                .ordered_blocks()
                .into_iter()
                .any(|e| e.confirmed.id == bid && !e.is_locked())
        });
        if self.overlays.reader.block_id.is_some() && !reader_entry_valid {
            self.close_reader_mode();
        }

        let active_buf = self.sync.active_buffer_id().map(ToOwned::to_owned);
        let buffers = self.sync.buffers().to_vec();
        let ordered = self.sync.ordered_blocks();
        let active_reader_entry = self.overlays.reader.block_id.as_deref().and_then(|bid| {
            ordered
                .iter()
                .copied()
                .find(|e| e.confirmed.id == bid && !e.is_locked())
        });
        let active_reader_projection = active_reader_entry.map(Self::project_reader_entry);
        let in_focus_mode = active_reader_entry.is_some();
        let sidebar_visible = self.sidebar_open && !in_focus_mode && viewport_w >= 860.0;
        let pane_w = self.compute_center_pane_width(viewport_w);

        let item_sizes: Rc<Vec<Size<Pixels>>> = if in_focus_mode {
            Rc::new(Vec::new())
        } else {
            let mut sizes: Vec<Size<Pixels>> = ordered
                .iter()
                .map(|entry| {
                    let vm = self.effective_view_mode(entry);
                    let is_sealed_locked = entry.is_locked() && self.vault.is_locked();
                    let is_focused =
                        self.blocks.focused_block_id.as_deref() == Some(entry.confirmed.id.as_str());
                    let is_ov =
                        self.menus.overflow_menu_block_id.as_deref() == Some(entry.confirmed.id.as_str());
                    let has_header_bar = (is_focused || is_ov) && !is_sealed_locked;
                    let has_plugin = self.has_block_plugin_footer(&entry.confirmed.id, is_sealed_locked);
                    let (_, height_px) = self.resolve_card_height(
                        entry,
                        vm,
                        pane_w,
                        is_sealed_locked,
                        is_focused,
                        has_header_bar,
                        has_plugin,
                        pal.is_dark,
                        cx,
                    );
                    size(px(pane_w), px(height_px))
                })
                .collect();
            if !ordered.is_empty() {
                sizes.push(size(px(pane_w), px(48.0)));
            }
            Rc::new(sizes)
        };

        let sync_dto = self.sync.sync_status();
        let sync_state = sync_dto.sync_state.clone();
        let is_local_only = self.sync.daemon_connected()
            && (sync_state == "unconfigured"
                || sync_state.contains("local")
                || (sync_state == "pending_offline" && sync_dto.epoch.is_none() && sync_dto.last_seq == 0));
        let transient_pending_push = self.sync.daemon_connected()
            && !is_local_only
            && sync_state == "pending_offline"
            && self
                .conn
                .pending_offline_since
                .is_some_and(|since| since.elapsed() < Duration::from_secs(6));
        let (sync_dot_color, sync_dot_halo) = if self.sync.upgrade_required() || self.sync.device_revoked() {
            (pal.red, pal.red_soft)
        } else if !self.sync.daemon_connected()
            || sync_state.contains("offline")
            || sync_state.contains("conflict")
        {
            (pal.amber, pal.amber_soft)
        } else if is_local_only {
            (pal.text_muted, pal.glass_track)
        } else if sync_state.contains("syncing") || transient_pending_push {
            (pal.accent, pal.accent_soft)
        } else {
            (pal.green, pal.green_soft)
        };
        let sync_label: SharedString = if self.sync.upgrade_gate().update_available {
            let latest = self
                .sync
                .upgrade_gate()
                .latest_client_version
                .as_deref()
                .unwrap_or("?");
            SharedString::from(format_placeholders(
                s.sync_update_available_badge,
                &[("latest", latest)],
            ))
        } else if !self.sync.daemon_connected() {
            SharedString::from(s.sync_offline)
        } else if is_local_only {
            SharedString::from(s.sync_local_only)
        } else if transient_pending_push || sync_state.contains("syncing") {
            SharedString::from(s.sync_syncing)
        } else if sync_state.contains("offline") {
            if sync_dto.pending_ops > 0 {
                SharedString::from(format_count(s.sync_offline_pending, sync_dto.pending_ops))
            } else {
                SharedString::from(s.sync_offline)
            }
        } else if sync_state.contains("conflict") {
            SharedString::from(s.sync_conflict)
        } else {
            SharedString::from(s.sync_synced)
        };

        let bio_enrolled_ready = self.vault.is_locked()
            && self.vault.has_vault_header()
            && self.bridge.vault_panel.availability.available
            && self.bridge.vault_panel.enrolled;

        let active_buf_name = active_buf
            .as_deref()
            .and_then(|id| buffers.iter().find(|b| b.id == id))
            .map(|b| b.name.clone())
            .unwrap_or_else(|| s.sidebar_title.to_string());

        let sidebar_w = self.prefs.sidebar_width.clamp(180.0, 320.0);
        let titlebar_left_inset = if cfg!(target_os = "macos") { 80.0 } else { 12.0 };
        let sidebar_tb_width = (sidebar_w - titlebar_left_inset).max(96.0);
        let vault_locked_callout = self.vault.is_locked() && self.vault.has_vault_header();
        let active_buf_pill = div()
            .id("tb-active-buf")
            .max_w_full()
            .min_w_0()
            .h(px(28.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .px(px(10.0))
            .rounded(px(999.0))
            .cursor_pointer()
            .hover(|h| h.bg(pal.bg_hover))
            .active(|a| a.bg(pal.bg_active).shadow(shadow_control_active(&pal)))
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.prevent_default();
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_buffer_switcher(window, cx);
            }))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .whitespace_nowrap()
                    .child(active_buf_name.clone()),
            )
            .when(!sidebar_visible, |el| {
                el.child(
                    Icon::new(IconName::ChevronDown)
                        .with_size(px(13.0))
                        .text_color(pal.text_muted),
                )
            });

        let compact_topbar = viewport_w < 920.0;
        let fullscreen_extra = if window.is_fullscreen() && !cfg!(target_os = "linux") {
            f32::from(window.rem_size()) * 0.75
        } else {
            0.0
        };

        let title_bar: AnyElement = if let Some(ref proj) = active_reader_projection {
            let toc_mode =
                ReaderTocMode::resolve(proj.toc.len(), viewport_w, self.overlays.reader.toc_collapsed);
            let active_toc_pos = proj
                .toc
                .iter()
                .position(|e| e.block_idx == self.overlays.reader.active_section)
                .unwrap_or(0);
            let active_heading_title = proj
                .toc
                .get(active_toc_pos)
                .map(|e| e.clean_title.clone())
                .unwrap_or_else(|| s.reader_toc_label.to_string());
            let docked_rail_cap_width =
                (READER_TOC_RAIL_WIDTH - (titlebar_left_inset + fullscreen_extra)).max(0.0);
            self.render_focus_title_bar(
                FocusTitleBarProps {
                    toc_mode,
                    toc_popover_open: toc_mode == ReaderTocMode::Popover
                        && self.overlays.reader.toc_popover_open,
                    active_toc_pos,
                    toc_len: proj.toc.len(),
                    active_heading_title,
                    docked_rail_cap_width,
                    actions_menu_open: self.overlays.reader.actions_menu_open,
                    modal_open: self.overlays.active_modal != ActiveModal::None,
                },
                &pal,
                cx,
            )
            .into_any_element()
        } else {
            let (collapsed_block_count, collapsible_block_count) = self.active_collapse_summary();
            self.render_title_bar(
                TitleBarProps {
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
                    all_blocks_collapsed: collapsible_block_count > 0
                        && collapsed_block_count == collapsible_block_count,
                },
                &pal,
                cx,
            )
            .into_any_element()
        };

        // Main Center Column (Banners + FindBar + Stream)
        let mut center_col = div().flex_1().h_full().min_w_0().flex().flex_col();

        if !in_focus_mode && self.sync.upgrade_required() {
            let e_copy = cx.entity().clone();
            let e_open = cx.entity().clone();
            let rec_cmd = self
                .drawers
                .devices_panel
                .upgrade_status
                .as_ref()
                .map(|st| st.recommended_command.as_str())
                .filter(|c| !c.trim().is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| crate::workbench_panels::desktop_fallback_upgrade_command().to_string());
            center_col = center_col.child(render_upgrade_gate_banner(
                self.sync.upgrade_gate(),
                self.prefs.locale,
                &rec_cmd,
                Some(Rc::new(move |cmd, window, cx| {
                    e_copy.update(cx, |this, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                        this.push_toast(t(this.prefs.locale).sync_copied_upgrade_cmd, window, cx);
                    });
                })),
                Some(Rc::new(move |_, cx| {
                    e_open.update(cx, |this, cx| {
                        this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                    });
                })),
                cx,
            ));
        }

        if let Some(alert) = &self.conn.alert_banner {
            let (bg, border, fg) = match alert.severity {
                AlertBannerSeverity::Warn => (pal.amber_soft, pal.amber.opacity(0.45), pal.amber),
                AlertBannerSeverity::Error => (pal.red_soft, pal.red.opacity(0.45), pal.red),
            };
            let dismiss_btn = ui_close_button(
                "alert-banner-dismiss",
                s.common_close,
                cx.listener(|this, _, _, cx| {
                    this.conn.alert_banner = None;
                    cx.notify();
                }),
            );
            center_col = center_col.child(
                div()
                    .id(SharedString::from(format!("alert-banner-{}", alert.code)))
                    .w_full()
                    .px_4()
                    .py_2()
                    .bg(bg)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(fg)
                            .child(IconName::TriangleAlert)
                            .child(div().flex_1().min_w_0().child(alert.message.clone())),
                    )
                    .child(attach_test_card_probe(
                        div()
                            .id("alert-banner-dismiss-wrap")
                            .flex_shrink_0()
                            .child(dismiss_btn),
                        "alert-banner-dismiss",
                    )),
            );
        }

        if !in_focus_mode && self.sync.trash_pending_confirm() > 0 {
            center_col = center_col.child(
                div()
                    .w_full()
                    .px_4()
                    .py_2()
                    .bg(pal.amber_soft)
                    .border_b_1()
                    .border_color(pal.amber.opacity(0.45))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.amber)
                            .child(s.alert_shred_pending_confirm),
                    )
                    .child(
                        UiButton::new("cta-review-trash")
                            .primary()
                            .compact()
                            .label(s.alert_review_trash)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_drawer(ActiveDrawer::Trash, cx);
                            })),
                    ),
            );
        }

        if !in_focus_mode && let Some(nudge_bid) = self.blocks.secret_nudge_block_id.clone() {
            let bid_lock = nudge_bid.clone();
            let bid_dis = nudge_bid;
            center_col = center_col.child(
                div()
                    .w_full()
                    .px_4()
                    .py_2()
                    .bg(pal.amber_soft)
                    .border_b_1()
                    .border_color(pal.amber.opacity(0.4))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(pal.amber).child(s.alert_secret_nudge))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                UiButton::new("sec-nudge-lock")
                                    .primary()
                                    .compact()
                                    .label(s.alert_lock_block)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.lock_block_by_id(&bid_lock, window, cx);
                                    })),
                            )
                            .child(
                                UiButton::new("sec-nudge-dismiss")
                                    .ghost()
                                    .compact()
                                    .label(s.alert_dismiss)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.blocks.dismissed_secret_blocks.insert(bid_dis.clone());
                                        this.blocks.secret_nudge_block_id = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        if self.overlays.find_bar.open {
            let e1 = cx.entity().clone();
            let e2 = cx.entity().clone();
            let e3 = cx.entity().clone();
            let e4 = cx.entity().clone();
            let e5 = cx.entity().clone();
            let e6 = cx.entity().clone();
            center_col = center_col.child(render_find_bar(
                &self.overlays.find_bar,
                self.prefs.locale,
                FindBarActions {
                    find_input: Some(self.inputs.find_input.clone()),
                    replace_input: Some(self.inputs.replace_input.clone()),
                    on_prev: Some(Rc::new(move |win, cx| {
                        e1.update(cx, |this, cx| this.jump_find_match(false, win, cx));
                    })),
                    on_next: Some(Rc::new(move |win, cx| {
                        e2.update(cx, |this, cx| this.jump_find_match(true, win, cx));
                    })),
                    on_toggle_case: Some(Rc::new(move |_, cx| {
                        e3.update(cx, |this, cx| {
                            this.overlays.find_bar.case_sensitive = !this.overlays.find_bar.case_sensitive;
                            this.recompute_find_matches();
                            cx.notify();
                        });
                    })),
                    on_toggle_replace: Some(Rc::new(move |_, cx| {
                        e4.update(cx, |this, cx| {
                            this.overlays.find_bar.replace_open = !this.overlays.find_bar.replace_open;
                            cx.notify();
                        });
                    })),
                    on_replace_all: Some(Rc::new(move |win, cx| {
                        e5.update(cx, |this, cx| this.replace_all_find_matches(win, cx));
                    })),
                    on_close: Some(Rc::new(move |_, cx| {
                        e6.update(cx, |this, cx| {
                            this.overlays.find_bar.open = false;
                            cx.notify();
                        });
                    })),
                },
                cx,
            ));
        }

        if self.conn.fresh_onboarding {
            let e1 = cx.entity().clone();
            let e2 = cx.entity().clone();
            let e3 = cx.entity().clone();
            let e4 = cx.entity().clone();
            center_col = center_col.child(render_fresh_onboarding_view(
                &self.data_dir.display().to_string(),
                self.prefs.locale,
                OnboardingActions {
                    on_start_local: Some(Rc::new(move |_, cx| {
                        e1.update(cx, |this, cx| {
                            let conn_gen = this.sync.generation();
                            this.bridge.send(BgCommand::StartLocalWorkspace { conn_gen });
                            this.conn.status_note = SharedString::from(t(this.prefs.locale).onboard_creating);
                            cx.notify();
                        });
                    })),
                    on_open_pair: Some(Rc::new(move |_, cx| {
                        e2.update(cx, |this, cx| {
                            this.drawers.devices_panel.unclaimed_fresh = true;
                            this.drawers.devices_panel.active_onboard_tab =
                                crate::workbench_panels::SpaceOnboardTab::Claim;
                            this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                        });
                    })),
                    on_open_recover: Some(Rc::new(move |_, cx| {
                        e3.update(cx, |this, cx| {
                            this.drawers.devices_panel.unclaimed_fresh = true;
                            this.drawers.devices_panel.active_onboard_tab =
                                crate::workbench_panels::SpaceOnboardTab::Recover;
                            this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                        });
                    })),
                    on_retry_connect: Some(Rc::new(move |_, cx| {
                        e4.update(cx, |this, cx| this.retry_connect(cx));
                    })),
                },
                cx,
            ));
        } else {
            if !in_focus_mode && let Some(guidance) = &self.conn.offline_guidance {
                center_col = center_col.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_4()
                        .py_2()
                        .bg(pal.amber_soft)
                        .border_b_1()
                        .border_color(pal.amber.opacity(0.4))
                        .text_xs()
                        .text_color(pal.amber)
                        .child(format!("{} · {guidance}", self.data_dir.display()))
                        .child(
                            UiButton::new("offline-retry")
                                .primary()
                                .compact()
                                .label(t(self.prefs.locale).topbar_reconnect)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.retry_connect(cx);
                                })),
                        ),
                );
            }

            if let (Some(reader_entry), Some(proj)) = (active_reader_entry, active_reader_projection.as_ref())
            {
                center_col = center_col.child(self.render_focus_reader_surface(
                    &active_buf_name,
                    reader_entry,
                    proj,
                    viewport_w,
                    viewport_h,
                    &pal,
                    cx,
                ));
            } else if ordered.is_empty() && self.conn.connected_port.is_some() {
                center_col = center_col.child(
                    div()
                        .flex_1()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(
                            div()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.block_empty_stream),
                        )
                        .child(
                            UiButton::new("empty-new-block")
                                .primary()
                                .large()
                                .pill()
                                .icon(IconName::Plus)
                                .label(s.topbar_new_block)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.create_new_block(cx);
                                })),
                        ),
                );
            } else {
                let list = v_virtual_list(
                    cx.entity().clone(),
                    "stage-b-block-list",
                    item_sizes,
                    |this, range, window, cx| this.render_cards(range, window, cx),
                )
                .track_scroll(&self.blocks.scroll_handle)
                .size_full()
                .pt_3()
                .pb_2();

                let stream_bounds_ref = self.blocks.stream_canvas_bounds.clone();
                let need_caret_scroll = self.blocks.pending_scroll_caret_into_view;
                let weak_caret = cx.entity().downgrade();
                center_col = center_col.child(
                    div()
                        .id("stage-b-stream-canvas")
                        .relative()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.blur_focused_block(window, cx);
                            }),
                        )
                        .on_scroll(cx.listener(|this, _, _, cx| {
                            if this.clear_overflow_menu_state() {
                                cx.notify();
                            }
                        }))
                        .child(list)
                        .child(
                            canvas(
                                move |bounds, window, cx| {
                                    *stream_bounds_ref.borrow_mut() = Some(bounds);
                                    if need_caret_scroll {
                                        let weak = weak_caret.clone();
                                        window.defer(cx, move |_, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                this.adjust_scroll_for_focused_caret(cx);
                                            });
                                        });
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full()
                            .top_0()
                            .left_0(),
                        )
                        .vertical_scrollbar(&self.blocks.scroll_handle),
                );
            }
        }

        if !in_focus_mode {
            // Minimal 26px StatusBar scoped to center column (hidden in Focus Mode)
            let block_count_text = if ordered.len() == 1 {
                s.sidebar_block_count_one.to_string()
            } else {
                format_count(s.sidebar_block_count, ordered.len())
            };

            let exit_diag = if self.prefs.show_diagnostics {
                let exit_label: String = match self.exit_guard() {
                    ExitGuard::Clean => "clean".to_string(),
                    ExitGuard::PendingInFlight { count } => format!("in_flight:{count}"),
                    ExitGuard::PendingSealedCommits { count } => format!("sealed:{count}"),
                    ExitGuard::UnsavedDrafts { block_ids } => format!("drafts:{}", block_ids.len()),
                };
                Some(format!(
                    " · WS Δ {} · Refetch {} · {exit_label}",
                    self.sync.ws_delta_merges(),
                    self.sync.full_refetch_count()
                ))
            } else {
                None
            };

            let footer_hint = if !self.blocks.vim.enabled && self.conn.status_note.is_empty() {
                let k_sc = format_shortcut("Mod+K");
                let qc_sc = format_shortcut("Mod+Shift+N");
                let enter_sc = format_shortcut("Mod+Enter");
                format_placeholders(
                    t(self.prefs.locale).empty_stream_shortcuts_hint,
                    &[("cmd", &k_sc), ("qc", &qc_sc), ("enter", &enter_sc)],
                )
            } else {
                String::new()
            };

            let status_bar = div()
                .id("workbench-status-bar")
                .debug_selector(|| "workbench-status-bar".to_string())
                .w_full()
                .h(px(26.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_4()
                .bg(pal.bg_elev)
                .border_t_1()
                .border_color(pal.border_subtle)
                .text_xs()
                .text_color(pal.text_muted)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(self.blocks.vim.enabled, |el| {
                            let op = self.blocks.vim.pending_operator();
                            let label = if let Some(ch) = op {
                                format!("{} · {ch}", self.blocks.vim.mode.label())
                            } else {
                                self.blocks.vim.mode.label().to_string()
                            };
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(pal.bg_active)
                                    .text_color(pal.accent)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(label),
                            )
                        })
                        .when(!self.conn.status_note.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(self.conn.status_note.clone()),
                            )
                        })
                        .when(!footer_hint.is_empty(), |el| el.child(footer_hint)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .font_features(tnum_features())
                        .child(block_count_text)
                        .when_some(exit_diag, |el, diag| el.child(diag)),
                );

            center_col = center_col.child(status_bar);
        }

        // Workspace = Full-Height Left Sidebar + Center Stream + Optional Interactive Right Drawer
        let mut workspace = div().flex_1().w_full().flex().min_h_0();
        if sidebar_visible {
            workspace = workspace.child(self.render_sidebar(&buffers, active_buf.as_deref(), &pal, cx));
        }
        workspace = workspace.child(center_col);

        let right_drawer: Option<AnyElement> = match self.drawers.active_drawer {
            ActiveDrawer::None => None,
            ActiveDrawer::Clipboard => Some(render_clipboard_panel(
                100,
                &self.drawers.clipboard_drawer,
                self.build_clipboard_panel_actions(cx),
            )),
            ActiveDrawer::History => Some(render_history_panel(
                200,
                &self.drawers.history_panel,
                self.build_history_panel_actions(cx),
            )),
            ActiveDrawer::Trash => Some(render_trash_panel(
                300,
                &self.drawers.trash_panel,
                self.build_trash_panel_actions(cx),
            )),
            ActiveDrawer::DevicesAndSpace => Some(render_devices_panel(
                400,
                &self.drawers.devices_panel,
                self.build_devices_panel_actions(cx),
            )),
        };
        if let Some(drawer) = right_drawer {
            workspace = workspace.child(
                div()
                    .id("workbench-right-drawer")
                    .debug_selector(|| "workbench-right-drawer".to_string())
                    .w(px(420.0))
                    .h_full()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(pal.border_subtle)
                    .bg(pal.bg_elev)
                    .child(drawer),
            );
        }

        let active_modal_layer =
            self.render_active_modal_layer(&buffers, active_buf.as_deref(), viewport_w, &pal, window, cx);

        let mut root_shell = div()
            .id("stage-b-daemon-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(pal.bg)
            .text_color(pal.text)
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if this.overlays.active_modal != ActiveModal::QuickCapture
                    || this.inputs.quick_capture_input.read(cx).is_composing()
                {
                    return;
                }
                if action.secondary {
                    cx.stop_propagation();
                    this.submit_quick_capture(true, window, cx);
                } else if !action.shift && this.quick_capture_has_selected_hit() {
                    cx.stop_propagation();
                    this.submit_quick_capture(false, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if this.overlays.active_modal != ActiveModal::QuickCapture
                    || this.inputs.quick_capture_input.read(cx).is_composing()
                {
                    return;
                }
                let at_bottom_line = this.inputs.quick_capture_input.read_with(cx, |st, _| {
                    let total_lines = st.value().split('\n').count().max(1);
                    (st.cursor_position().line as usize) + 1 >= total_lines
                });
                if this.quick_capture_can_step_down(at_bottom_line) {
                    cx.stop_propagation();
                    this.move_quick_capture_selection(1, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if this.overlays.active_modal != ActiveModal::QuickCapture
                    || this.inputs.quick_capture_input.read(cx).is_composing()
                {
                    return;
                }
                if this.quick_capture_has_selected_hit() {
                    cx.stop_propagation();
                    this.move_quick_capture_selection(-1, cx);
                }
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_capture_key_down(event, window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_root_key_down(event, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleCommandPalette, window, cx| {
                if this.overlays.active_modal == ActiveModal::CommandPalette {
                    this.overlays.active_modal = ActiveModal::None;
                    this.restore_editor_focus(window, cx);
                    cx.notify();
                } else {
                    this.open_command_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleBufferSwitcher, window, cx| {
                if this.overlays.active_modal == ActiveModal::BufferSwitcher {
                    this.overlays.active_modal = ActiveModal::None;
                    this.restore_editor_focus(window, cx);
                    cx.notify();
                } else {
                    this.open_buffer_switcher(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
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
            }))
            .on_action(cx.listener(|this, _: &ToggleFindBar, window, cx| {
                this.toggle_find_bar_action(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindNextMatch, window, cx| {
                this.jump_find_match(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindPrevMatch, window, cx| {
                this.jump_find_match(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleClipboardDrawer, _, cx| {
                this.open_drawer(ActiveDrawer::Clipboard, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleShortcutsDialog, _, cx| {
                this.clear_overflow_menu_state();
                this.menus.sidebar_menu_buffer_id = None;
                this.overlays.active_modal = if this.overlays.active_modal == ActiveModal::Shortcuts {
                    ActiveModal::None
                } else {
                    ActiveModal::Shortcuts
                };
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleVaultDialog, window, cx| {
                if this.overlays.active_modal == ActiveModal::VaultDialog {
                    this.close_vault_panel(window, cx);
                } else if !this.vault.is_locked() {
                    if let Some(bid) = this.blocks.focused_block_id.clone() {
                        let is_already_locked = this.sync.block(&bid).is_some_and(|e| e.is_locked());
                        if !is_already_locked {
                            this.lock_block_by_id(&bid, window, cx);
                            return;
                        }
                    }
                    this.open_vault_panel(window, cx);
                } else {
                    this.open_vault_panel(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewBlockBelow, window, cx| {
                if this.overlays.active_modal == ActiveModal::QuickCapture {
                    this.submit_quick_capture(true, window, cx);
                    return;
                }
                if this.overlays.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.create_new_block(cx);
            }))
            .on_action(cx.listener(|this, _: &NewBuffer, window, cx| {
                this.open_new_buffer_modal(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SaveNow, _, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                this.flush_dirty_blocks();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FormatFocusedBlock, window, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                this.dismiss_menus();
                if let Some(bid) = this.blocks.focused_block_id.clone() {
                    this.format_any_block_in_memory(&bid, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CopyFocusedBlock, window, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                this.dismiss_menus();
                if let Some(bid) = this.blocks.focused_block_id.clone()
                    && let Some(entry) = this.sync.block(&bid)
                    && !(entry.is_locked() && this.vault.is_locked())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(entry.draft_text.clone()));
                    this.push_toast(t(this.prefs.locale).block_toast_copied, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CopyFocusedBlockId, window, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                this.dismiss_menus();
                if let Some(bid) = this.target_block_id_for_copy_id() {
                    this.copy_block_id_to_clipboard(&bid, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CollapseAllBlocks, window, cx| {
                if this.overlays.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.collapse_all_blocks(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExpandAllBlocks, window, cx| {
                if this.overlays.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.expand_all_blocks(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CycleViewMode, window, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                if this.is_reader_open() {
                    if let Some(bid) = this.overlays.reader.block_id.clone() {
                        this.exit_reader_and_edit_block(&bid, window, cx);
                    }
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(None, false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleBlockSplitMode, window, cx| {
                if this.overlays.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(None, true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SetBlockModeSource, window, cx| {
                if this.overlays.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(Some(BlockViewMode::Source), false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SetBlockModeSplit, window, cx| {
                if this.overlays.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(Some(BlockViewMode::Split), false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SetBlockModePreview, window, cx| {
                if this.overlays.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(Some(BlockViewMode::Preview), false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleReaderMode, window, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                this.toggle_reader_mode(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleQuickCapture, window, cx| {
                if let Some(ref tx) = this.shell_cmd_tx {
                    let _ = tx.send(ShellCommand::ToggleQuickCapture);
                } else if this.overlays.active_modal == ActiveModal::QuickCapture {
                    this.close_quick_capture(window, cx);
                } else {
                    this.open_quick_capture_from_shell(false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &AddSelectionToDefaultBuffer, window, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                this.add_selection_to_default_buffer(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenLanguagePicker, _, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                this.dismiss_menus();
                if let Some(bid) = this.blocks.focused_block_id.clone() {
                    this.overlays.active_modal = ActiveModal::LanguagePicker { block_id: bid };
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &FocusPrevBlock, window, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                if this.is_reader_open() {
                    this.step_reader_adjacent_block(-1, window, cx);
                    return;
                }
                this.focus_adjacent_block(-1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusNextBlock, window, cx| {
                if this.overlays.active_modal != ActiveModal::None {
                    return;
                }
                if this.is_reader_open() {
                    this.step_reader_adjacent_block(1, window, cx);
                    return;
                }
                this.focus_adjacent_block(1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveBlockUp, _, cx| {
                this.dismiss_menus();
                if let Some(bid) = this.blocks.focused_block_id.clone() {
                    this.move_block_relative(&bid, -1);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveBlockDown, _, cx| {
                this.dismiss_menus();
                if let Some(bid) = this.blocks.focused_block_id.clone() {
                    this.move_block_relative(&bid, 1);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAllOrBuffer, window, cx| {
                if let Some(bid) = this.blocks.focused_block_id.clone()
                    && let Some(&lid) = this.blocks.id_map.get(&bid)
                    && let Some(ed) = this.blocks.editor_pool.get(lid).cloned()
                {
                    ed.update(cx, |st, cx| st.select_all(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &DismissTopOverlay, window, cx| {
                this.handle_dismiss_top_overlay(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenHistorySheet, _, cx| {
                this.open_drawer(ActiveDrawer::History, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenTrashSheet, _, cx| {
                this.open_drawer(ActiveDrawer::Trash, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenDevicesDialog, _, cx| {
                this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenPluginsDialog, _, cx| {
                this.open_plugins_modal(cx);
            }))
            .on_action(cx.listener(|this, _: &TriggerSyncNow, _, cx| {
                this.bridge.send(BgCommand::SyncNow);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SwitchThemeSystem, window, cx| {
                this.apply_theme_pref(ThemePreference::System, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchThemeLight, window, cx| {
                this.apply_theme_pref(ThemePreference::Light, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchThemeDark, window, cx| {
                this.apply_theme_pref(ThemePreference::Dark, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchPaletteWarm, window, cx| {
                this.apply_palette_pref(ThemePalette::EditorialWarm, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchPaletteQuartz, window, cx| {
                this.apply_palette_pref(ThemePalette::QuartzCool, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleLocale, window, cx| {
                let next = match this.prefs.locale {
                    Locale::ZhCn => Locale::En,
                    Locale::En => Locale::ZhCn,
                };
                this.apply_locale_pref(next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleVimMode, _, cx| {
                let next = !this.prefs.vim_enabled;
                this.prefs.vim_enabled = next;
                this.prefs.save();
                this.blocks.vim.set_enabled(next);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PrevBuffer, _, cx| {
                let bufs = this.sync.buffers();
                if bufs.len() > 1 {
                    let cur = this
                        .sync
                        .active_buffer_id()
                        .and_then(|id| bufs.iter().position(|b| b.id == id))
                        .unwrap_or(0);
                    let prev = if cur == 0 { bufs.len() - 1 } else { cur - 1 };
                    let target = bufs[prev].id.clone();
                    this.switch_buffer(target, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextBuffer, _, cx| {
                let bufs = this.sync.buffers();
                if bufs.len() > 1 {
                    let cur = this
                        .sync
                        .active_buffer_id()
                        .and_then(|id| bufs.iter().position(|b| b.id == id))
                        .unwrap_or(0);
                    let next = (cur + 1) % bufs.len();
                    let target = bufs[next].id.clone();
                    this.switch_buffer(target, cx);
                }
            }))
            .on_drag_move::<DraggedBlock>(cx.listener(
                |this, ev: &DragMoveEvent<DraggedBlock>, window, cx| {
                    this.handle_block_drag_move(ev, window, cx);
                },
            ))
            .on_drop::<DraggedBlock>(cx.listener(|this, dragged: &DraggedBlock, window, cx| {
                this.handle_block_drop(dragged, window, cx);
            }))
            .child(title_bar)
            .child(workspace);

        let overflow_menu_layers = self.render_overflow_menu_overlay(&pal, cx);
        let sidebar_menu_layer = self.render_sidebar_menu_overlay(&buffers, &pal, cx);

        for menu in overflow_menu_layers {
            root_shell = root_shell.child(menu);
        }
        if let Some(menu) = sidebar_menu_layer {
            root_shell = root_shell.child(menu);
        }
        if let Some(modal) = active_modal_layer {
            root_shell = root_shell.child(modal);
        }
        root_shell = self.render_new_block_popover(root_shell, &pal, cx);

        window_border().child(root_shell)
    }
}
