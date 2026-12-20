use super::*;

impl DaemonWorkbenchView {
    pub(super) fn render_cards(
        &mut self,
        range: std::ops::Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let pal = EditorialPalette::from_cx(cx);
        let s = t(self.prefs.locale);
        let ordered_meta: Vec<(String, bool, bool)> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .map(|e| {
                let is_sealed = e.is_locked() && self.vault.is_locked();
                let is_focused = self.blocks.focused_block_id.as_deref() == Some(e.confirmed.id.as_str());
                let is_card = is_sealed
                    || (!is_focused
                        && !e.draft_text.trim().is_empty()
                        && is_code_language(&e.confirmed.lang));
                (e.confirmed.id.clone(), is_sealed, is_card)
            })
            .collect();
        let find_active = self.overlays.find_bar.open && !self.overlays.find_bar.query.is_empty();
        let active_find_block = find_active
            .then(|| {
                self.overlays
                    .find_bar
                    .matches
                    .get(self.overlays.find_bar.current_idx)
            })
            .flatten()
            .map(|m| m.block_id.clone());

        let mut out = Vec::with_capacity(range.len());

        for ix in range {
            if ix == ordered_meta.len() {
                out.push(
                    div()
                        .id("stream-add-footer-row")
                        .w_full()
                        .h(px(48.0))
                        .px_6()
                        .pt(px(8.0))
                        .flex()
                        .items_start()
                        .justify_center()
                        .child(
                            div().w_full().max_w(px(780.0)).flex().items_center().child(
                                UiButton::new("stream-add-below")
                                    .secondary()
                                    .medium()
                                    .icon(IconName::Plus)
                                    .label(s.block_add_below_stream)
                                    .child_el(
                                        div().ml_1().child(ui_keycap(format_shortcut("Mod+Enter"), &pal)),
                                    )
                                    .stop_propagation()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let after_last =
                                            this.sync.ordered_blocks().last().map(|e| e.confirmed.id.clone());
                                        this.create_new_block_after(after_last, cx);
                                    })),
                            ),
                        )
                        .into_any_element(),
                );
                continue;
            }
            let Some((block_id, _, cur_is_card)) = ordered_meta.get(ix).cloned() else {
                continue;
            };
            let next_is_card = ordered_meta.get(ix + 1).is_some_and(|(_, _, c)| *c);
            let is_last_block = ix + 1 == ordered_meta.len();
            let _draw_bottom_divider = !cur_is_card && !next_is_card && !(is_last_block && cur_is_card);
            let lid = self.local_id_for(&block_id);
            let Some(entry) = self.sync.block(&block_id).cloned() else {
                continue;
            };
            let is_focused = self.blocks.focused_block_id.as_deref() == Some(block_id.as_str());
            let is_overflow_open = self.menus.overflow_menu_block_id.as_deref() == Some(block_id.as_str());
            let is_sealed_locked = entry.is_locked() && self.vault.is_locked();
            let show_header_bar = (is_focused || is_overflow_open) && !is_sealed_locked;
            let is_find_hit = find_active
                && self
                    .overlays
                    .find_bar
                    .matches
                    .iter()
                    .any(|m| m.block_id == block_id);
            let is_find_current = active_find_block.as_deref() == Some(block_id.as_str());

            let view_mode = self.effective_view_mode(&entry);
            let has_plugin_out = !is_sealed_locked
                && (self.vault.plugin_output(&block_id).is_some()
                    || self.plugins.tier1_plugin_outputs.contains_key(&block_id));

            let pane_w = self.compute_center_pane_width(self.measure.last_viewport_width);
            let (layout_key, height_px) = self.resolve_card_height(
                &entry,
                view_mode,
                pane_w,
                is_sealed_locked,
                is_focused,
                show_header_bar,
                has_plugin_out,
                pal.is_dark,
            );

            // Quiet status badge (rendered only for non-nominal/locked states, never tied to hover).
            let quiet_status: Option<(&'static str, gpui_kit::Hsla)> = if is_sealed_locked {
                None
            } else if entry.conflict.is_some() {
                Some((s.conflict_badge, pal.red))
            } else if entry.unknown_outcome {
                Some((s.block_dirty_save_failed, pal.red))
            } else if entry.in_flight.is_some() || entry.is_dirty() {
                Some((s.block_dirty_unsaved, pal.text_muted))
            } else if entry.is_locked() {
                Some((s.vault_badge_unlocked, pal.amber))
            } else {
                None
            };

            let b_lang = block_id.clone();
            let b_mode_src = block_id.clone();
            let b_mode_prv = block_id.clone();
            let b_mode_spl = block_id.clone();
            let b_fmt = block_id.clone();
            let b_copy = block_id.clone();
            let b_more = block_id.clone();
            let b_more_measure = block_id.clone();
            let anchor_map = self.menus.overflow_anchor_bounds.clone();
            let weak_for_anchor = cx.entity().downgrade();

            let supports_rich_views = !entry.is_locked() && supports_rich_view_mode(&entry.confirmed.lang);
            let block_header_bar = if !show_header_bar {
                None
            } else {
                Some(
                    div()
                        .id(("blk-hdr-bar", lid.0))
                        .w_full()
                        .h(px(32.0))
                        .flex_shrink_0()
                        .px(px(BLOCK_HEADER_PX))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .bg(if pal.is_dark {
                            pal.bg_elev
                        } else {
                            pal.bg_elev.alpha(0.75)
                        })
                        .border_b_1()
                        .border_color(pal.border_subtle)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    UiButton::new(("blk-lang", lid.0))
                                        .ghost()
                                        .compact()
                                        .trailing_icon(IconName::ChevronDown)
                                        .tooltip(s.block_lang_label)
                                        .label(lang_display_name(&entry.confirmed.lang))
                                        .stop_propagation()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.clear_overflow_menu_state();
                                            this.overlays.active_modal = ActiveModal::LanguagePicker {
                                                block_id: b_lang.clone(),
                                            };
                                            cx.notify();
                                        })),
                                )
                                .when(supports_rich_views, |el| {
                                    let seg =
                                        |id_prefix: &'static str,
                                         label: &'static str,
                                         active: bool,
                                         target: BlockViewMode,
                                         b_target: String| {
                                            ui_segmented_item((id_prefix, lid.0), label, active, true, &pal)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.clear_overflow_menu_state();
                                                    this.blocks.focused_block_id = Some(b_target.clone());
                                                    this.set_or_cycle_focused_block_view_mode(
                                                        Some(target),
                                                        false,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                        };
                                    el.child(
                                        ui_segmented_track(true, &pal)
                                            .child(seg(
                                                "blk-src",
                                                s.block_mode_source,
                                                view_mode == BlockViewMode::Source,
                                                BlockViewMode::Source,
                                                b_mode_src.clone(),
                                            ))
                                            .child(seg(
                                                "blk-spl",
                                                s.block_mode_split,
                                                view_mode == BlockViewMode::Split,
                                                BlockViewMode::Split,
                                                b_mode_spl.clone(),
                                            ))
                                            .child(seg(
                                                "blk-prv",
                                                s.block_mode_preview,
                                                view_mode == BlockViewMode::Preview,
                                                BlockViewMode::Preview,
                                                b_mode_prv.clone(),
                                            )),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .when_some(quiet_status, |el, (label, color)| {
                                    el.child(
                                        div()
                                            .mr_1p5()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_xs()
                                            .whitespace_nowrap()
                                            .text_color(color)
                                            .when(entry.is_locked(), |s| s.child(IconName::ShieldCheck))
                                            .child(label),
                                    )
                                })
                                .child(
                                    UiButton::new(("blk-fmt", lid.0))
                                        .ghost()
                                        .compact()
                                        .icon(IconName::Code)
                                        .tooltip(s.block_format)
                                        .stop_propagation()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.clear_overflow_menu_state();
                                            this.format_any_block_in_memory(&b_fmt, window, cx);
                                        })),
                                )
                                .child(
                                    UiButton::new(("blk-copy", lid.0))
                                        .ghost()
                                        .compact()
                                        .icon(IconName::Copy)
                                        .tooltip(s.block_copy)
                                        .stop_propagation()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.clear_overflow_menu_state();
                                            if let Some(e) = this.sync.block(&b_copy) {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    e.draft_text.clone(),
                                                ));
                                                this.push_toast(
                                                    t(this.prefs.locale).block_toast_copied,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                                .when(!entry.is_locked(), |el| {
                                    let b_reader = block_id.clone();
                                    el.child(
                                        UiButton::new(("blk-reader", lid.0))
                                            .ghost()
                                            .compact()
                                            .icon(IconName::BookOpen)
                                            .tooltip(s.topbar_reader)
                                            .stop_propagation()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.clear_overflow_menu_state();
                                                this.open_reader_for_block(&b_reader, window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    div()
                                        .relative()
                                        .child(
                                            canvas(
                                                move |bounds, window, _| {
                                                    let mut map = anchor_map.borrow_mut();
                                                    let prev = map.insert(b_more_measure.clone(), bounds);
                                                    if is_overflow_open {
                                                        let viewport_h = window.viewport_size().height;
                                                        let out_of_stream = bounds.bottom() < px(44.0)
                                                            || bounds.top() > viewport_h - px(28.0);
                                                        let moved = prev.is_none_or(|p| {
                                                            (p.origin.x - bounds.origin.x).abs() > px(0.5)
                                                                || (p.origin.y - bounds.origin.y).abs()
                                                                    > px(0.5)
                                                        });
                                                        if out_of_stream {
                                                            let weak = weak_for_anchor.clone();
                                                            let expected = b_more_measure.clone();
                                                            window.on_next_frame(move |_, cx| {
                                                                let _ = weak.update(cx, |this, cx| {
                                                                    if this
                                                                        .menus
                                                                        .overflow_menu_block_id
                                                                        .as_deref()
                                                                        == Some(expected.as_str())
                                                                    {
                                                                        this.clear_overflow_menu_state();
                                                                        cx.notify();
                                                                    }
                                                                });
                                                            });
                                                        } else if moved {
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
                                            UiButton::new(("blk-more", lid.0))
                                                .ghost()
                                                .compact()
                                                .selected(is_overflow_open)
                                                .icon(IconName::Ellipsis)
                                                .tooltip(s.block_more)
                                                .stop_propagation()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.menus.sidebar_menu_buffer_id = None;
                                                    if this.menus.overflow_menu_block_id.as_deref()
                                                        == Some(b_more.as_str())
                                                    {
                                                        this.clear_overflow_menu_state();
                                                    } else {
                                                        this.clear_overflow_menu_state();
                                                        this.inputs
                                                            .overflow_plugin_filter_input
                                                            .update(cx, |st, cx| {
                                                                st.set_value("", window, cx)
                                                            });
                                                        this.menus.overflow_menu_block_id =
                                                            Some(b_more.clone());
                                                        this.menus.overflow_menu_open_scroll_y =
                                                            Some(this.blocks.scroll_handle.offset().y);
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        ),
                )
            };

            if is_sealed_locked {
                let bio_ready = self.vault.has_vault_header()
                    && self.bridge.vault_panel.availability.available
                    && self.bridge.vault_panel.enrolled;
                let bio_label = self
                    .bridge
                    .vault_panel
                    .availability
                    .unlock_label_for(self.prefs.locale);
                let bio_loading = self.bridge.vault_panel.auth_in_flight.is_some();
                let hint_title = entry
                    .confirmed
                    .public_hint
                    .as_deref()
                    .filter(|h| !h.trim().is_empty())
                    .unwrap_or(s.vault_badge_locked)
                    .to_string();

                out.push(
                    div()
                        .id(("d-card", lid.0))
                        .w_full()
                        .h(px(height_px))
                        .px_6()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(780.0))
                                .py(px(2.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .px(px(BLOCK_BODY_PX))
                                        .py_3()
                                        .rounded(px(R_CARD))
                                        .bg(pal.vault_card_bg)
                                        .border_1()
                                        .border_color(pal.vault_border)
                                        .shadow(shadow_vault_card(&pal))
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        // Vertical reeded-glass privacy stripes matching HTML/Web locked cards
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(2.0))
                                                .bottom(px(2.0))
                                                .left(px(5.0))
                                                .right(px(5.0))
                                                .flex()
                                                .overflow_hidden()
                                                .children((0..66).map(|_| {
                                                    div()
                                                        .w(px(6.0))
                                                        .h_full()
                                                        .mr(px(6.0))
                                                        .flex_shrink_0()
                                                        .bg(pal.vault_glass_stripe)
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .items_center()
                                                .gap_2p5()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .w(px(28.0))
                                                        .h(px(28.0))
                                                        .rounded(px(999.0))
                                                        .bg(pal.amber_soft)
                                                        .border_1()
                                                        .border_color(pal.vault_border)
                                                        .flex_shrink_0()
                                                        .child(
                                                            Icon::new(IconName::Lock)
                                                                .with_size(px(14.0))
                                                                .text_color(pal.amber),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .whitespace_nowrap()
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text)
                                                        .child(hint_title),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .text_xs()
                                                        .text_color(pal.text_muted)
                                                        .child(format!("· {}", s.block_locked_card)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .flex_shrink_0()
                                                .when(bio_ready, |el| {
                                                    el.child(
                                                        UiButton::new(("blk-bio-unlock", lid.0))
                                                            .soft_amber()
                                                            .medium()
                                                            .pill()
                                                            .icon(IconName::ShieldCheck)
                                                            .label(bio_label)
                                                            .loading(bio_loading)
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                let _ = this.trigger_biometric_unlock(cx);
                                                            })),
                                                    )
                                                })
                                                .child(
                                                    UiButton::new(("blk-pass-unlock", lid.0))
                                                        .tone(if bio_ready {
                                                            ActionTone::Secondary
                                                        } else {
                                                            ActionTone::SoftAmber
                                                        })
                                                        .medium()
                                                        .pill()
                                                        .icon(if bio_ready {
                                                            IconName::Key
                                                        } else {
                                                            IconName::LockOpen
                                                        })
                                                        .label(s.vault_unlock_action)
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.open_vault_panel(window, cx);
                                                        })),
                                                ),
                                        ),
                                ),
                        )
                        .into_any_element(),
                );
                continue;
            }

            let status_strip = if show_header_bar {
                None
            } else {
                quiet_status.map(|(label, color)| {
                    div()
                        .h(px(22.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px(px(BLOCK_BODY_PX))
                        .pt(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(color)
                                .when(entry.is_locked(), |el| el.child(IconName::ShieldCheck))
                                .child(label),
                        )
                })
            };

            let tier2_out = self
                .vault
                .plugin_output(&block_id)
                .map(|p| (p.plugin_id.clone(), p.result.clone()));
            let tier1_out = self.plugins.tier1_plugin_outputs.get(&block_id).cloned();
            let active_plugin_out = tier2_out.or(tier1_out);

            let conflict_bar = self.render_conflict_bar(&entry, lid.0, &pal, cx);
            let is_unfocused_code_card = !is_focused
                && view_mode == BlockViewMode::Source
                && !entry.draft_text.trim().is_empty()
                && is_code_language(&entry.confirmed.lang)
                && !entry.confirmed.lang.trim().eq_ignore_ascii_case("mermaid");
            let code_surface_bg = if pal.is_dark { pal.bg_elev } else { pal.bg_inset };

            let live_editor = self
                .blocks
                .editor_pool
                .get(lid)
                .cloned()
                .filter(|ed| is_focused || ed.read(cx).is_composing());
            let has_live_editor = live_editor.is_some() && view_mode != BlockViewMode::Preview;
            let live_measure =
                has_live_editor.then(|| Rc::new(std::cell::RefCell::new(LiveCardMeasure::default())));

            let body = if view_mode == BlockViewMode::Preview {
                self.render_block_preview(lid.0, &entry, is_focused, true, None, &pal, cx)
            } else if view_mode == BlockViewMode::Split {
                let natural_height = !has_live_editor;
                let editor_pane = self.render_block_editor_or_lightweight(
                    lid,
                    &entry,
                    show_header_bar,
                    natural_height,
                    &pal,
                    cx,
                );
                let preview_pane = self.render_block_preview(
                    lid.0,
                    &entry,
                    is_focused,
                    natural_height,
                    live_measure.clone(),
                    &pal,
                    cx,
                );
                if natural_height {
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_stretch()
                        .child(div().flex_1().min_w_0().child(editor_pane))
                        .child(attach_test_card_probe(
                            div()
                                .id(("d-split-div", lid.0))
                                .relative()
                                .w(px(1.0))
                                .bg(pal.border_subtle),
                            &format!("{block_id}:split-div"),
                        ))
                        .child(div().flex_1().min_w_0().child(preview_pane))
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .child(editor_pane),
                        )
                        .child(attach_test_card_probe(
                            div()
                                .id(("d-split-div", lid.0))
                                .relative()
                                .w(px(1.0))
                                .h_full()
                                .bg(pal.border_subtle),
                            &format!("{block_id}:split-div"),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .child(preview_pane),
                        )
                        .into_any_element()
                }
            } else {
                self.render_block_editor_or_lightweight(
                    lid,
                    &entry,
                    show_header_bar,
                    !has_live_editor,
                    &pal,
                    cx,
                )
            };

            let show_find_bar = is_find_current || is_find_hit;
            let find_border = if is_find_current {
                pal.amber
            } else {
                pal.amber.opacity(0.45)
            };

            let card_rest_border = if is_find_current {
                pal.amber
            } else if is_focused {
                pal.border_focus
            } else if entry.is_locked() {
                pal.vault_border
            } else {
                pal.border_subtle
            };
            let card_hover_border = if is_find_current {
                pal.amber
            } else if entry.is_locked() {
                pal.amber.alpha(0.50)
            } else {
                pal.border_control
            };
            let card_hover_shadow = shadow_card_hover(&pal);

            let mut row_inner = div()
                .id(("row-hov", lid.0))
                .relative()
                .w_full()
                .max_w(px(780.0))
                .h_full()
                .when(has_live_editor, |el| el.flex().flex_col())
                .overflow_hidden()
                .rounded(px(R_CARD))
                .bg(if entry.is_locked() {
                    pal.vault_card_bg
                } else if is_unfocused_code_card {
                    code_surface_bg
                } else {
                    pal.bg_card
                })
                .border_1()
                .border_color(card_rest_border)
                .when(is_focused, |el| el.shadow(shadow_card_focus(&pal)))
                .when(!is_focused, |el| {
                    el.shadow(shadow_card_rest(&pal)).hover(move |h| {
                        h.border_color(card_hover_border)
                            .shadow(card_hover_shadow.clone())
                    })
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .when(show_find_bar, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(0.0))
                            .top(px(6.0))
                            .bottom(px(6.0))
                            .w(px(3.0))
                            .rounded(px(2.0))
                            .bg(find_border),
                    )
                });

            if has_live_editor {
                let acc = live_measure.expect("live_measure exists when has_live_editor");
                if let Some(hdr) = block_header_bar {
                    row_inner = row_inner.child(hdr);
                }
                if let Some(st) = status_strip {
                    row_inner = row_inner.child(st);
                }
                if let Some(bar) = conflict_bar {
                    let acc_c = acc.clone();
                    row_inner = row_inner.child(
                        div().relative().w_full().flex_shrink_0().child(bar).child(
                            canvas(
                                move |bounds, _, _| {
                                    acc_c.borrow_mut().conflict_h = f32::from(bounds.size.height);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                    );
                }
                row_inner = row_inner.child(body);

                if let Some((pid, result)) = active_plugin_out {
                    let callbacks = self.build_plugin_output_callbacks(&block_id, &pid, cx);
                    let acc_p = acc.clone();
                    row_inner = row_inner.child(
                        div()
                            .relative()
                            .px(px(BLOCK_BODY_PX))
                            .pb_3()
                            .flex_shrink_0()
                            .child(render_declarative_plugin_result_interactive(
                                lid.0,
                                &pid,
                                &result,
                                self.blocks.mermaid_cache.clone(),
                                self.blocks.security_audit.clone(),
                                callbacks,
                                self.prefs.locale,
                            ))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        acc_p.borrow_mut().plugin_h = f32::from(bounds.size.height);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    );
                }

                row_inner = attach_test_card_probe(row_inner, &block_id);
                if let Some(ed_entity) = live_editor {
                    let m_bid = block_id.clone();
                    let m_pending = self.measure.pending_measured_updates.clone();
                    let m_queued = self.measure.measured_height_notify_queued.clone();
                    let m_weak = cx.entity().downgrade();
                    let fixed_top = (if show_header_bar { 32.0 } else { 0.0 })
                        + (if layout_key.has_status_strip { 22.0 } else { 0.0 });
                    let min_card_h = if show_header_bar { 82.0 } else { 48.0 };
                    row_inner = row_inner.child(
                        canvas(
                            move |_, window, cx| {
                                let ed_body_h = measure_focused_editor_body_height(ed_entity.read(cx));
                                let m = acc.borrow();
                                let body_h = ed_body_h.max(m.preview_body_h);
                                if body_h <= 0.0 {
                                    return;
                                }
                                let measured_total =
                                    (CARD_OUTER_CHROME_Y + fixed_top + m.conflict_h + body_h + m.plugin_h)
                                        .ceil()
                                        .max(min_card_h);
                                queue_measured_card_height(
                                    &m_bid,
                                    layout_key,
                                    height_px,
                                    measured_total,
                                    &m_pending,
                                    &m_queued,
                                    &m_weak,
                                    window,
                                );
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );
                }
            } else {
                let mut card_flow = div().relative().w_full().min_w_0().flex().flex_col();
                if let Some(hdr) = block_header_bar {
                    card_flow = card_flow.child(hdr);
                }
                if let Some(st) = status_strip {
                    card_flow = card_flow.child(st);
                }
                if let Some(bar) = conflict_bar {
                    card_flow = card_flow.child(bar);
                }
                card_flow = card_flow.child(body);
                if let Some((pid, result)) = active_plugin_out {
                    let callbacks = self.build_plugin_output_callbacks(&block_id, &pid, cx);
                    card_flow = card_flow.child(div().px(px(BLOCK_BODY_PX)).pb_3().flex_shrink_0().child(
                        render_declarative_plugin_result_interactive(
                            lid.0,
                            &pid,
                            &result,
                            self.blocks.mermaid_cache.clone(),
                            self.blocks.security_audit.clone(),
                            callbacks,
                            self.prefs.locale,
                        ),
                    ));
                }

                let lang_lower_for_measure = entry.confirmed.lang.trim().to_ascii_lowercase();
                let is_code_for_measure = is_code_language(&lang_lower_for_measure);
                let is_md_or_mermaid =
                    matches!(lang_lower_for_measure.as_str(), "markdown" | "md" | "mermaid");
                let is_empty_for_measure = entry.draft_text.trim().is_empty();
                let uses_text_view = !is_empty_for_measure
                    && (view_mode != BlockViewMode::Source || is_md_or_mermaid || is_code_for_measure);
                let is_async_text_view = uses_text_view && entry.draft_text.len() > 3800;
                let fixed_chrome_h = (if show_header_bar { 32.0 } else { 0.0 })
                    + (if layout_key.has_status_strip { 22.0 } else { 0.0 })
                    + (if is_unfocused_code_card && !show_header_bar {
                        28.0
                    } else {
                        0.0
                    });
                let min_card_h = if is_code_for_measure {
                    if show_header_bar { 82.0 } else { 56.0 }
                } else if show_header_bar {
                    82.0
                } else {
                    48.0
                };
                let m_bid = block_id.clone();
                let m_pending = self.measure.pending_measured_updates.clone();
                let m_queued = self.measure.measured_height_notify_queued.clone();
                let m_weak = cx.entity().downgrade();
                card_flow = card_flow.child(
                    canvas(
                        move |bounds, window, _| {
                            #[cfg(test)]
                            TEST_FLOW_BOUNDS.with(|m| {
                                m.borrow_mut().insert(m_bid.clone(), bounds);
                            });
                            let flow_w = f32::from(bounds.size.width);
                            let flow_h = f32::from(bounds.size.height);
                            if flow_w <= 1.0 || flow_h <= 0.0 || !flow_h.is_finite() {
                                return;
                            }
                            if is_async_text_view && flow_h < fixed_chrome_h + 20.0 {
                                return;
                            }
                            let measured_total = (flow_h + CARD_OUTER_CHROME_Y).ceil().max(min_card_h);
                            queue_measured_card_height(
                                &m_bid,
                                layout_key,
                                height_px,
                                measured_total,
                                &m_pending,
                                &m_queued,
                                &m_weak,
                                window,
                            );
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );

                row_inner = row_inner.child(card_flow);
                row_inner = attach_test_card_probe(row_inner, &block_id);
            }

            let drop_block_id = block_id.clone();
            row_inner = row_inner.on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                if this.handle_block_external_paths_drop(&drop_block_id, paths, window, cx) {
                    cx.notify();
                }
            }));

            out.push(
                div()
                    .id(("d-card", lid.0))
                    .w_full()
                    .h(px(height_px))
                    .px_6()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(780.0))
                            .h_full()
                            .py(px(4.0))
                            .child(row_inner),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    pub(super) fn attach_inline_task_toggle(
        &self,
        md_view: gpui_kit::base::text::TextView,
        block_id: String,
        enabled: bool,
        cx: &Context<Self>,
    ) -> gpui_kit::base::text::TextView {
        if !enabled {
            return md_view;
        }
        let weak_self = cx.entity().downgrade();
        md_view.on_task_toggle(move |ev, window, app| {
            let Some(entity) = weak_self.upgrade() else {
                return;
            };
            let marker_range = ev.marker_range();
            let next_checked = ev.checked();
            entity.update(app, |this, cx| {
                let Some(cur) = this.sync.block(&block_id) else {
                    return;
                };
                let text = &cur.draft_text;
                if marker_range.start < marker_range.end
                    && marker_range.end <= text.len()
                    && text.is_char_boundary(marker_range.start)
                    && text.is_char_boundary(marker_range.end)
                    && matches!(&text[marker_range.start..marker_range.end], "[ ]" | "[x]" | "[X]")
                {
                    let replacement = if next_checked { "[x]" } else { "[ ]" };
                    let mut updated = String::with_capacity(text.len() + 3);
                    updated.push_str(&text[..marker_range.start]);
                    updated.push_str(replacement);
                    updated.push_str(&text[marker_range.end..]);
                    if this.sync.on_local_edit(&block_id, updated.clone()) {
                        if let Some(&eid) = this.blocks.id_map.get(&block_id)
                            && let Some(ed) = this.blocks.editor_pool.get(eid).cloned()
                        {
                            ed.update(cx, |st, cx| st.set_value(updated, window, cx));
                        }
                        this.dispatch_save_for_block(&block_id);
                        cx.notify();
                    }
                }
            });
        })
    }

    pub(super) fn render_block_editor_or_lightweight(
        &self,
        lid: BlockId,
        entry: &BlockSyncEntry,
        has_header_bar: bool,
        natural_height: bool,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let block_id = entry.confirmed.id.clone();
        let is_focused = self.blocks.focused_block_id.as_deref() == Some(block_id.as_str());
        let pooled_active = self
            .blocks
            .editor_pool
            .get(lid)
            .cloned()
            .filter(|ed| is_focused || ed.read(cx).is_composing());
        if let Some(editor_state) = pooled_active {
            let focus_id = block_id.clone();
            let paste_block_id = block_id;
            let paste_editor = editor_state.clone();
            let is_code = is_code_language(&entry.confirmed.lang);
            let mut ed = gpui_kit::component::input::Editor::new(&editor_state)
                .appearance(false)
                .bordered(false)
                .h(relative(1.0));
            if !is_code {
                ed = ed
                    .gutter_style(GutterStyle::default().with_gap(px(0.0)))
                    .font_family(cx.theme().font_family.clone())
                    .text_base()
                    .line_height(relative(1.6));
            }
            div()
                .id(("d-ed-host", lid.0))
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .pl(px(if is_code {
                    EDITOR_HOST_CODE_PL
                } else {
                    EDITOR_HOST_PROSE_PL
                }))
                .pr(px(EDITOR_HOST_PR))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.blocks.focused_block_id.as_deref() != Some(focus_id.as_str()) {
                            this.focus_block(&focus_id, window, cx);
                        }
                    }),
                )
                .capture_action(cx.listener(
                    move |this, _: &gpui_kit::component::input::Paste, window, cx| {
                        if this.handle_block_editor_paste(&paste_block_id, &paste_editor, window, cx) {
                            cx.stop_propagation();
                            cx.notify();
                        }
                    },
                ))
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if matches!(
                        ev.keystroke.key.as_str(),
                        "up" | "down" | "enter" | "pageup" | "pagedown" | "home" | "end"
                    ) {
                        this.blocks.pending_scroll_caret_into_view = true;
                        cx.notify();
                    }
                }))
                .child(ed)
                .into_any_element()
        } else {
            let click_id = block_id.clone();
            let lang_lower = entry.confirmed.lang.trim().to_ascii_lowercase();
            let is_code = is_code_language(&lang_lower);
            let is_markdown_or_mermaid = matches!(lang_lower.as_str(), "markdown" | "md" | "mermaid");

            if entry.draft_text.trim().is_empty() {
                attach_test_content_probe(
                    div()
                        .id(("d-light", lid.0))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .cursor_text()
                        .text_base()
                        .line_height(relative(1.6))
                        .text_color(pal.text_muted)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.focus_block(&click_id, window, cx);
                            }),
                        ),
                    &block_id,
                )
                .child(block_editor_placeholder(self.prefs.locale))
                .into_any_element()
            } else if is_markdown_or_mermaid {
                let full_md = if lang_lower == "mermaid" {
                    wrap_fenced_code("mermaid", &excerpt(&entry.draft_text, 65_536))
                } else {
                    excerpt(&entry.draft_text, 65_536)
                };
                let can_toggle_tasks = lang_lower != "mermaid" && entry.draft_text.len() <= 65_536;
                let piclist_resolver =
                    if !entry.is_locked() && matches!(lang_lower.as_str(), "markdown" | "md") {
                        self.bridge.piclist.markdown_resolver(self.bridge.cmd_tx.clone())
                    } else {
                        None
                    };
                let md_view = build_safe_markdown_view_with_piclist(
                    ("d-light-md", lid.0),
                    full_md,
                    self.blocks.mermaid_cache.clone(),
                    self.blocks.security_audit.clone(),
                    pal.is_dark,
                    self.prefs.locale,
                    piclist_resolver,
                )
                .selectable(false);
                let probe_id = block_id.clone();
                let md_view = self.attach_inline_task_toggle(md_view, block_id, can_toggle_tasks, cx);
                attach_test_content_probe(
                    div()
                        .id(("d-light", lid.0))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .cursor_text()
                        .text_base()
                        .line_height(relative(1.6))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus_block(&click_id, window, cx);
                        })),
                    &probe_id,
                )
                .child(md_view)
                .into_any_element()
            } else if is_code {
                let display_code = excerpt(&entry.draft_text, 65_536);
                let fenced = wrap_fenced_code(&lang_lower, &display_code);
                let code_bg = if pal.is_dark { pal.bg_elev } else { pal.bg_inset };
                let inner_code_style = gpui_kit::StyleRefinement::default()
                    .border_0()
                    .rounded_none()
                    .py(px(BLOCK_BODY_PY))
                    .px(px(BLOCK_BODY_PX))
                    .text_size(cx.theme().mono_font_size)
                    .line_height(relative(1.5));
                let tv_style = gpui_kit::base::text::TextViewStyle::default()
                    .with_foreground(pal.text)
                    .with_muted_foreground(pal.text_muted)
                    .with_code_background(code_bg)
                    .with_border(gpui_kit::transparent_black())
                    .with_dark(pal.is_dark)
                    .with_code_block(inner_code_style);
                let mut code_view = gpui_kit::base::text::TextView::markdown(("d-light-code", lid.0), fenced)
                    .style(tv_style)
                    .selectable(false)
                    .code_block_actions(|_, _, _| div().into_any_element());
                if lang_lower == "json" {
                    let pal_hl = *pal;
                    code_view = code_view
                        .code_block_highlighter(move |cb| highlight_json_tokens(cb.code().as_ref(), &pal_hl));
                }
                let code_hdr_probe = format!("{block_id}:code-hdr");
                div()
                    .id(("d-light", lid.0))
                    .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.focus_block(&click_id, window, cx);
                        }),
                    )
                    .when(!has_header_bar, |el| {
                        el.child(
                            div()
                                .id(("d-light-code-hdr", lid.0))
                                .h(px(28.0))
                                .flex_shrink_0()
                                .px(px(BLOCK_BODY_PX))
                                .flex()
                                .items_center()
                                .justify_between()
                                .border_b_1()
                                .border_color(pal.border_subtle)
                                .child(attach_test_card_probe(
                                    div()
                                        .id(("d-light-code-hdr-lbl", lid.0))
                                        .relative()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(lang_display_name(&entry.confirmed.lang)),
                                    &code_hdr_probe,
                                )),
                        )
                    })
                    .child(
                        div()
                            .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                            .w_full()
                            .min_w_0()
                            .child(code_view),
                    )
                    .into_any_element()
            } else {
                let display_text = excerpt(&entry.draft_text, 65_536);
                attach_test_content_probe(
                    div()
                        .id(("d-light", lid.0))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .cursor_text()
                        .text_base()
                        .line_height(relative(1.6))
                        .text_color(pal.text)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.focus_block(&click_id, window, cx);
                            }),
                        ),
                    &block_id,
                )
                .child(display_text)
                .into_any_element()
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_block_preview(
        &self,
        seed: u64,
        entry: &BlockSyncEntry,
        is_focused: bool,
        natural_height: bool,
        split_measure: Option<Rc<std::cell::RefCell<LiveCardMeasure>>>,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let block_id = entry.confirmed.id.clone();
        let click_id = block_id.clone();
        let lang_lower = entry.confirmed.lang.trim().to_ascii_lowercase();
        let draft = excerpt(&entry.draft_text, 65_536);
        let split_is_empty = entry.draft_text.trim().is_empty();

        let wrap_split_measured =
            |inner: AnyElement, bid: &str, measure: &Option<Rc<std::cell::RefCell<LiveCardMeasure>>>| {
                if measure.is_some() || cfg!(test) {
                    let acc = measure.clone();
                    #[cfg(test)]
                    let test_bid = bid.to_string();
                    #[cfg(not(test))]
                    let _ = bid;
                    div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .child(inner)
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    #[cfg(test)]
                                    TEST_FLOW_BOUNDS.with(|m| {
                                        m.borrow_mut().insert(format!("{test_bid}:split-preview"), bounds);
                                    });
                                    if let Some(ref acc) = acc {
                                        let h = f32::from(bounds.size.height);
                                        if split_is_empty || h > 4.0 {
                                            acc.borrow_mut().preview_body_h = h + 2.0 * BLOCK_BODY_PY;
                                        }
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .into_any_element()
                } else {
                    inner
                }
            };

        let attach_preview_focus =
            |el: gpui_kit::Stateful<gpui_kit::Div>, target_id: String, cx: &mut Context<Self>| {
                el.when(!is_focused, |el| {
                    el.cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus_block(&target_id, window, cx);
                        }))
                })
            };

        if lang_lower == "mermaid" {
            let wrapped = wrap_fenced_code("mermaid", &draft);
            let tv = build_safe_markdown_view_themed_localized(
                ("d-preview", seed),
                wrapped,
                self.blocks.mermaid_cache.clone(),
                self.blocks.security_audit.clone(),
                pal.is_dark,
                self.prefs.locale,
            )
            .selectable(is_focused)
            .into_any_element();
            return attach_test_content_probe(
                attach_preview_focus(
                    div()
                        .id(("d-prev-wrap", seed))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .text_base()
                        .line_height(relative(1.6)),
                    click_id,
                    cx,
                ),
                &block_id,
            )
            .child(wrap_split_measured(tv, &block_id, &split_measure))
            .into_any_element();
        }

        if is_code_language(&lang_lower) {
            let wrapped = wrap_fenced_code(&lang_lower, &draft);
            let inner_code_style = gpui_kit::StyleRefinement::default()
                .border_0()
                .rounded_none()
                .p(px(0.0))
                .text_size(cx.theme().mono_font_size)
                .line_height(relative(1.5));
            let tv_style = gpui_kit::base::text::TextViewStyle::default()
                .with_foreground(pal.text)
                .with_muted_foreground(pal.text_muted)
                .with_code_background(gpui_kit::transparent_black())
                .with_border(gpui_kit::transparent_black())
                .with_dark(pal.is_dark)
                .with_code_block(inner_code_style);
            let tv = gpui_kit::base::text::TextView::markdown(("d-code-prev", seed), wrapped)
                .style(tv_style)
                .selectable(is_focused)
                .code_block_actions(|_, _, _| div().into_any_element())
                .into_any_element();
            return attach_test_content_probe(
                attach_preview_focus(
                    div()
                        .id(("d-prev-wrap", seed))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY)),
                    click_id,
                    cx,
                ),
                &block_id,
            )
            .child(wrap_split_measured(tv, &block_id, &split_measure))
            .into_any_element();
        }

        let can_toggle_tasks = entry.draft_text.len() <= 65_536;
        let piclist_resolver = if !entry.is_locked() && matches!(lang_lower.as_str(), "markdown" | "md") {
            self.bridge.piclist.markdown_resolver(self.bridge.cmd_tx.clone())
        } else {
            None
        };
        let md_view = build_safe_markdown_view_with_piclist(
            ("d-preview", seed),
            draft,
            self.blocks.mermaid_cache.clone(),
            self.blocks.security_audit.clone(),
            pal.is_dark,
            self.prefs.locale,
            piclist_resolver,
        )
        .selectable(is_focused);
        let probe_id = block_id.clone();
        let md_view = self.attach_inline_task_toggle(md_view, block_id, can_toggle_tasks, cx);

        attach_test_content_probe(
            attach_preview_focus(
                div()
                    .id(("d-prev-wrap", seed))
                    .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                    .w_full()
                    .min_w_0()
                    .px(px(BLOCK_BODY_PX))
                    .py(px(BLOCK_BODY_PY))
                    .text_base()
                    .line_height(relative(1.6)),
                click_id,
                cx,
            ),
            &probe_id,
        )
        .child(wrap_split_measured(
            md_view.into_any_element(),
            &probe_id,
            &split_measure,
        ))
        .into_any_element()
    }

    pub(super) fn render_conflict_bar(
        &mut self,
        entry: &BlockSyncEntry,
        seed: u64,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = t(self.prefs.locale);
        let block_id = entry.confirmed.id.clone();
        match &entry.conflict {
            Some(ConflictState::SingleLeafStale { remote_content, .. }) => {
                let remote_text = if entry.is_locked() {
                    if let Some(leaf) = entry.confirmed.versions.last() {
                        self.vault
                            .decrypt_version(&block_id, leaf)
                            .map(|z| z.as_str().to_string())
                            .unwrap_or_else(|_| remote_content.clone())
                    } else {
                        remote_content.clone()
                    }
                } else {
                    remote_content.clone()
                };
                let b_mine = block_id.clone();
                let b_merge = block_id.clone();
                let b_remote = block_id;
                let merged_payload = format!("{}\n---\n{}", entry.draft_text, remote_text);
                let remote_keep = remote_text.clone();
                let diff = compute_inline_word_diff(&remote_text, &entry.draft_text);

                Some(
                    div()
                        .mx_3()
                        .my_1()
                        .p_3()
                        .rounded(px(8.0))
                        .bg(pal.amber_soft)
                        .border_1()
                        .border_color(pal.amber.opacity(0.45))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.amber)
                                        .child(s.mismatch_notice),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            UiButton::new(("cf-mine", seed))
                                                .secondary()
                                                .compact()
                                                .pill()
                                                .label(s.mismatch_save_over)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this
                                                        .sync
                                                        .confirm_single_leaf_overwrite(&b_mine)
                                                        .is_ok()
                                                    {
                                                        // Route cleanly via dispatch_save_for_block so Tier 2 re-encrypts!
                                                        let _ = this.sync.on_local_edit(
                                                            &b_mine,
                                                            this.sync
                                                                .block(&b_mine)
                                                                .map(|e| e.draft_text.clone())
                                                                .unwrap_or_default(),
                                                        );
                                                        this.dispatch_save_for_block(&b_mine);
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                        .child(
                                            UiButton::new(("cf-remote", seed))
                                                .secondary()
                                                .compact()
                                                .pill()
                                                .label(s.mismatch_discard_reload)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let rk = remote_keep.clone();
                                                    let _ = this.sync.on_local_edit(&b_remote, rk.clone());
                                                    if let Some(&lid) = this.blocks.id_map.get(&b_remote)
                                                        && let Some(ed) =
                                                            this.blocks.editor_pool.get(lid).cloned()
                                                    {
                                                        ed.update(cx, |st, cx| {
                                                            st.set_value(rk.clone(), window, cx)
                                                        });
                                                    }
                                                    if this
                                                        .sync
                                                        .confirm_single_leaf_overwrite(&b_remote)
                                                        .is_ok()
                                                    {
                                                        this.dispatch_save_for_block(&b_remote);
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            UiButton::new(("cf-merge", seed))
                                                .soft_accent()
                                                .compact()
                                                .pill()
                                                .label(s.conflict_commit_merged)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.resolve_conflict_merge(
                                                        &b_merge,
                                                        merged_payload.clone(),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(render_inline_word_diff_lines(
                            seed + 7,
                            &diff,
                            Some(s.conflict_other_device),
                            Some(s.conflict_shown),
                            cx,
                        ))
                        .into_any_element(),
                )
            }
            Some(ConflictState::MultiLeafFork { versions, .. }) => {
                let mut parts: Vec<String> = Vec::new();
                for v in versions {
                    if v.is_locked {
                        if let Ok(pt) = self.vault.decrypt_version(&block_id, v) {
                            parts.push(pt.as_str().to_string());
                        }
                    } else if let Some(ref text) = v.content {
                        parts.push(text.clone());
                    }
                }
                let combined = if parts.is_empty() {
                    s.conflict_unavailable.to_string()
                } else {
                    parts.join("\n---\n")
                };
                let b_merge = block_id;
                let merged_payload = if entry.draft_text.is_empty() {
                    combined.clone()
                } else {
                    format!("{}\n---\n{}", entry.draft_text, combined)
                };
                let diff = compute_inline_word_diff(&combined, &entry.draft_text);

                Some(
                    div()
                        .mx_3()
                        .my_1()
                        .p_3()
                        .rounded(px(8.0))
                        .bg(pal.red_soft)
                        .border_1()
                        .border_color(pal.red.opacity(0.45))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.red)
                                        .child(format!("{} ({})", s.conflict_title, versions.len())),
                                )
                                .child(
                                    UiButton::new(("fork-resolve", seed))
                                        .primary()
                                        .compact()
                                        .pill()
                                        .label(s.conflict_commit_merged)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.resolve_conflict_merge(&b_merge, merged_payload.clone(), cx);
                                        })),
                                ),
                        )
                        .child(render_inline_word_diff_lines(
                            seed + 13,
                            &diff,
                            Some(s.conflict_other_device),
                            Some(s.conflict_shown),
                            cx,
                        ))
                        .into_any_element(),
                )
            }
            Some(ConflictState::RemoteDeleted) => Some(
                div()
                    .mx_3()
                    .my_1()
                    .px_3()
                    .py_2()
                    .rounded(px(6.0))
                    .bg(pal.red_soft)
                    .text_xs()
                    .text_color(pal.red)
                    .child(t(self.prefs.locale).vault_deleted_by_peer.to_string())
                    .into_any_element(),
            ),
            None => None,
        }
    }

    pub(super) fn build_plugin_output_callbacks(
        &self,
        block_id: &str,
        _plugin_id: &str,
        cx: &mut Context<Self>,
    ) -> PluginActionCallbacks {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let b_rep = block_id.to_string();
        let b_ins = block_id.to_string();
        let b_dis = block_id.to_string();

        PluginActionCallbacks::default()
            .with_apply_replace(move |new_content, new_lang, window, cx| {
                let target = b_rep.clone();
                e1.update(cx, |this, cx| {
                    if this.sync.on_local_edit(&target, new_content.clone()) {
                        if let Some(&lid) = this.blocks.id_map.get(&target)
                            && let Some(ed) = this.blocks.editor_pool.get(lid).cloned()
                        {
                            ed.update(cx, |st, cx| st.set_value(new_content, window, cx));
                        }
                        this.dispatch_save_for_block(&target);
                    }
                    if let Some(ref lang) = new_lang {
                        this.bridge.send(BgCommand::PatchBlockLang {
                            block_id: target.clone(),
                            lang: lang.clone(),
                        });
                    }
                    cx.notify();
                });
            })
            .with_insert_block(move |_title, lang, content, _pos, _win, cx| {
                let target = b_ins.clone();
                e2.update(cx, |this, _| {
                    if let Some(buf_id) = this.sync.active_buffer_id().map(ToOwned::to_owned) {
                        this.bridge.send(BgCommand::CreateBlock {
                            buffer_id: buf_id,
                            lang: lang.unwrap_or_else(|| "markdown".to_string()),
                            after_id: Some(target.clone()),
                            focus_after: true,
                        });
                        let _ = content;
                    }
                });
            })
            .with_dismiss(move |_win, cx| {
                let target = b_dis.clone();
                e3.update(cx, |this, cx| {
                    this.plugins.tier1_plugin_outputs.remove(&target);
                    this.vault.clear_plugin_output(&target);
                    this.bump_plugin_output_rev(&target);
                    cx.notify();
                });
            })
            .with_copied(move |_text, window, cx| {
                e4.update(cx, |this, cx| {
                    this.push_toast(t(this.prefs.locale).common_copied, window, cx);
                });
            })
    }
}
