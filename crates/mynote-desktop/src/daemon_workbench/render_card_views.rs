use super::*;

pub(super) const fn collapsible_heading_top_pad_px(
    emitted_any: bool,
    prev_was_heading_only: bool,
    margin_top_px: f32,
) -> f32 {
    if !emitted_any {
        0.0
    } else if prev_was_heading_only {
        GAP_ROW_PX
    } else {
        margin_top_px
    }
}

impl DaemonWorkbenchView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_collapsed_block_card(
        &self,
        lid: BlockId,
        entry: &BlockSyncEntry,
        dragged: DraggedBlock,
        is_find_current: bool,
        is_find_hit: bool,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = t(self.prefs.locale);
        let block_id = entry.confirmed.id.clone();
        let b_expand_row = block_id.clone();
        let b_expand_btn = block_id.clone();
        let debug_bid = block_id.clone();
        let summary_raw = extract_block_summary_line(&entry.draft_text, &entry.confirmed.lang);
        let is_empty_summary = summary_raw.is_empty();
        let summary = if is_empty_summary {
            s.block_empty_summary.to_string()
        } else {
            summary_raw
        };
        let total_lines = if entry.draft_text.is_empty() {
            0
        } else {
            entry.draft_text.lines().count().max(1)
        };
        let quiet_status = block_quiet_status(entry, false, s, pal);
        let show_find_bar = is_find_current || is_find_hit;
        let find_border = if is_find_current {
            pal.amber
        } else {
            pal.amber.opacity(0.45)
        };
        let card_border = if is_find_current {
            pal.amber
        } else if entry.is_locked() {
            pal.vault_border
        } else {
            pal.border_subtle
        };
        let hover_border = if is_find_current {
            pal.amber
        } else if entry.is_locked() {
            pal.amber.alpha(0.50)
        } else {
            pal.border_control
        };
        let hover_shadow = shadow_card_hover(pal);

        let mut row_inner = div()
            .id(("row-col", lid.0))
            .debug_selector(move || format!("collapsed-card:{debug_bid}"))
            .relative()
            .w_full()
            .max_w(px(780.0))
            .h_full()
            .overflow_hidden()
            .rounded(px(R_CARD))
            .bg(if entry.is_locked() {
                pal.vault_card_bg
            } else {
                pal.bg_card
            })
            .border_1()
            .border_color(card_border)
            .shadow(shadow_card_rest(pal))
            .cursor_pointer()
            .hover(move |h| h.border_color(hover_border).shadow(hover_shadow.clone()))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px(px(12.0))
            .on_drag(dragged, |d, _, _, cx| {
                cx.new(|_| BlockDragPreview::new(d.clone()))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.set_block_collapsed(&b_expand_row, false, window, cx);
            }))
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
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .with_size(px(14.0))
                            .text_color(pal.text_muted),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(pal.bg_inset)
                            .text_size(px(SIZE_MICRO))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(lang_display_name(&entry.confirmed.lang)),
                    )
                    .when(entry.is_locked(), |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(SIZE_MICRO))
                                .text_color(pal.amber)
                                .child(
                                    Icon::new(IconName::ShieldCheck)
                                        .with_size(px(12.0))
                                        .text_color(pal.amber),
                                )
                                .when_some(entry.effective_public_hint(), |row, hint| {
                                    row.child(hint.to_string())
                                }),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(SIZE_UI))
                            .line_height(relative(LH_UI))
                            .text_color(if is_empty_summary {
                                pal.text_muted
                            } else {
                                pal.text
                            })
                            .child(summary),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(quiet_status, |el, (label, color, is_vault)| {
                        el.when(!is_vault, |r| {
                            r.child(
                                div()
                                    .text_size(px(SIZE_MICRO))
                                    .whitespace_nowrap()
                                    .text_color(color)
                                    .child(label),
                            )
                        })
                    })
                    .child(
                        div()
                            .text_size(px(SIZE_MICRO))
                            .whitespace_nowrap()
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .child(format_count(s.block_line_count, total_lines)),
                    )
                    .child({
                        let b_copy_id_col = block_id.clone();
                        let b_copy_id_col_dbg = block_id.clone();
                        UiButton::new(("blk-copy-id-col", lid.0))
                            .debug_selector(move || format!("blk-copy-id-col:{b_copy_id_col_dbg}"))
                            .ghost()
                            .compact()
                            .icon(IconName::Hash)
                            .tooltip(format_copy_block_id_tooltip(s.block_copy_id, &block_id, None))
                            .stop_propagation()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.copy_block_id_to_clipboard(&b_copy_id_col, window, cx);
                            }))
                    })
                    .child(
                        UiButton::new(("blk-expand", lid.0))
                            .ghost()
                            .compact()
                            .icon(IconName::ChevronsUpDown)
                            .tooltip(s.block_expand_card)
                            .stop_propagation()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.set_block_collapsed(&b_expand_btn, false, window, cx);
                            })),
                    ),
            );

        row_inner = attach_test_card_probe(row_inner, &block_id);
        row_inner.into_any_element()
    }

    pub(super) fn render_unfocused_code_card(
        &self,
        lid: BlockId,
        entry: &BlockSyncEntry,
        has_header_bar: bool,
        natural_height: bool,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = t(self.prefs.locale);
        let block_id = entry.confirmed.id.clone();
        let click_id = block_id.clone();
        let collapse_id = block_id.clone();
        let lang_lower = entry.confirmed.lang.trim().to_ascii_lowercase();
        let display_code = excerpt(&entry.draft_text, 65_536);
        let show_ln = self.prefs.line_numbers.show_for_language(&lang_lower);
        let folded_count = self.blocks.folded_source_lines.get(&block_id).map_or(0, Vec::len);
        let fenced = wrap_fenced_code(&lang_lower, &display_code);
        let code_bg = if pal.is_dark { pal.bg_elev } else { pal.bg_inset };
        let mut inner_code_style = gpui_kit::StyleRefinement::default()
            .border_0()
            .rounded_none()
            .py(px(BLOCK_BODY_PY))
            .text_size(cx.theme().mono_font_size)
            .line_height(relative(LH_CODE));
        if show_ln {
            inner_code_style = inner_code_style
                .pl(px(12.0))
                .pr(px(BLOCK_BODY_PX))
                .whitespace_nowrap();
            inner_code_style.overflow.x = Some(gpui_kit::Overflow::Scroll);
        } else {
            inner_code_style = inner_code_style.px(px(BLOCK_BODY_PX));
        }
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

        let code_body = if show_ln {
            let line_count = display_code.lines().count().max(1);
            let nums = (1..=line_count)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            let gutter_debug = format!("code-ln-gutter:{block_id}");
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .child(
                    div()
                        .debug_selector(move || gutter_debug.clone())
                        .flex_shrink_0()
                        .py(px(BLOCK_BODY_PY))
                        .pl(px(10.0))
                        .pr(px(10.0))
                        .border_r_1()
                        .border_color(pal.border_subtle)
                        .text_right()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(cx.theme().mono_font_size)
                        .line_height(relative(LH_CODE))
                        .text_color(pal.text_muted)
                        .font_features(tnum_features())
                        .child(nums),
                )
                .child(div().flex_1().min_w_0().child(code_view))
                .into_any_element()
        } else {
            code_view.into_any_element()
        };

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
                        .pl(px(BLOCK_BODY_PX))
                        .pr(px(8.0))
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
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .when(folded_count > 0, |r| {
                                    r.child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(pal.bg_card)
                                            .text_xs()
                                            .text_color(pal.text_muted)
                                            .font_features(tnum_features())
                                            .child(format_count(s.block_folded_regions_count, folded_count)),
                                    )
                                })
                                .child(
                                    UiButton::new(("blk-collapse-code", lid.0))
                                        .ghost()
                                        .compact()
                                        .icon(IconName::ChevronsDownUp)
                                        .tooltip(s.block_collapse_card)
                                        .stop_propagation()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.set_block_collapsed(&collapse_id, true, window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                    .w_full()
                    .min_w_0()
                    .child(code_body),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_collapsible_markdown_body(
        &self,
        id_prefix: &'static str,
        seed: u64,
        entry: &BlockSyncEntry,
        selectable: bool,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = t(self.prefs.locale);
        let block_id = entry.confirmed.id.clone();
        let lang_lower = entry.confirmed.lang.trim().to_ascii_lowercase();
        let draft = excerpt(&entry.draft_text, 65_536);
        let can_toggle_tasks = entry.draft_text.len() <= 65_536;
        let piclist_resolver = if !entry.is_locked() && matches!(lang_lower.as_str(), "markdown" | "md") {
            self.bridge.piclist.markdown_resolver(self.bridge.cmd_tx.clone())
        } else {
            None
        };
        let parsed = parse_markdown_sections(&draft);
        if parsed.frontmatter.is_none() && parsed.sections.is_empty() {
            let md_view = build_safe_markdown_view_with_piclist(
                (id_prefix, seed),
                draft,
                self.blocks.mermaid_cache.clone(),
                self.blocks.security_audit.clone(),
                pal,
                self.prefs.locale,
                piclist_resolver,
            )
            .selectable(selectable);
            return self
                .attach_inline_task_toggle(md_view, block_id, 0, can_toggle_tasks, cx)
                .into_any_element();
        }

        let empty_collapsed = BTreeSet::new();
        let collapsed_set = self
            .blocks
            .collapsed_md_sections
            .get(&block_id)
            .unwrap_or(&empty_collapsed);
        let visible = compute_visible_sections(&parsed.sections, collapsed_set);
        let mut col = div().w_full().min_w_0().flex().flex_col();
        let mut emitted_any = false;
        let mut prev_was_heading_only = false;

        if let Some(fm) = parsed.frontmatter {
            let has_body = parsed.preamble.is_some() || !parsed.sections.is_empty();
            let expanded = self.is_frontmatter_expanded(&block_id, &fm, has_body);
            let b_fm = block_id.clone();
            let weak = cx.entity().downgrade();
            let toggle_cb: std::rc::Rc<dyn Fn(&mut Window, &mut App)> = std::rc::Rc::new(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.toggle_frontmatter_expanded(&b_fm, expanded, cx);
                });
            });
            col = col.child(crate::frontmatter::render_frontmatter_panel(
                SharedString::from(format!("{id_prefix}-fm-{seed}")),
                &fm,
                expanded,
                pal,
                self.prefs.locale,
                Some(format!("md-fm-toggle:{block_id}")),
                Some(toggle_cb),
                cx,
            ));
            emitted_any = true;
            prev_was_heading_only = false;
        }

        if let Some((pre_start, pre_md)) = parsed.preamble {
            let pre_view = build_safe_markdown_view_with_piclist(
                SharedString::from(format!("{id_prefix}-pre-{seed}")),
                pre_md,
                self.blocks.mermaid_cache.clone(),
                self.blocks.security_audit.clone(),
                pal,
                self.prefs.locale,
                piclist_resolver.clone(),
            )
            .selectable(selectable);
            col = col.child(self.attach_inline_task_toggle(
                pre_view,
                block_id.clone(),
                pre_start,
                can_toggle_tasks,
                cx,
            ));
            emitted_any = true;
            prev_was_heading_only = false;
        }

        for vis in visible {
            let sec = vis.section;
            let hm = heading_metrics(sec.level);
            let has_expanded_body = !vis.is_collapsed && !sec.body_markdown.trim().is_empty();
            let top_pad_px =
                collapsible_heading_top_pad_px(emitted_any, prev_was_heading_only, hm.margin_top_px);
            let h_line = sec.heading_line;
            let b_tog = block_id.clone();
            let b_pill = block_id.clone();
            let tog_debug = format!("md-sec-toggle:{block_id}:{h_line}");
            let tip = SharedString::from(s.block_section_toggle_tooltip);

            let heading_tv = build_safe_markdown_view_with_piclist(
                SharedString::from(format!("{id_prefix}-sec-h-{seed}-{h_line}")),
                sec.heading_markdown.clone(),
                self.blocks.mermaid_cache.clone(),
                self.blocks.security_audit.clone(),
                pal,
                self.prefs.locale,
                None,
            )
            .selectable(selectable);

            let heading_row = div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap(px(4.0))
                .when(top_pad_px > 0.0, |el| el.pt(px(top_pad_px)))
                .when(has_expanded_body, |el| el.pb(px(hm.margin_bottom_px)))
                .child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}-sec-tog-{seed}-{h_line}")))
                        .debug_selector(move || tog_debug.clone())
                        .w(px(COLLAPSIBLE_CHEVRON_BOX_PX))
                        .h(px(COLLAPSIBLE_CHEVRON_BOX_PX))
                        .mt(px(hm.chevron_top_px))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(R_CTRL_SM))
                        .cursor_pointer()
                        .hover(|h| h.bg(pal.bg_hover))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_markdown_section_collapsed(&b_tog, h_line, cx);
                        }))
                        .child(
                            Icon::new(if vis.is_collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            })
                            .with_size(px(13.0))
                            .text_color(pal.text_muted),
                        ),
                )
                .child(div().flex_1().min_w_0().child(heading_tv))
                .when(vis.is_collapsed && vis.hidden_line_count > 0, |row| {
                    row.child(
                        div()
                            .id(SharedString::from(format!(
                                "{id_prefix}-sec-pill-{seed}-{h_line}"
                            )))
                            .flex_shrink_0()
                            .self_center()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(pal.bg_inset)
                            .text_size(px(SIZE_MICRO))
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .cursor_pointer()
                            .hover(|h| h.bg(pal.bg_hover))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_markdown_section_collapsed(&b_pill, h_line, cx);
                            }))
                            .child(format_count(s.block_section_folded_lines, vis.hidden_line_count)),
                    )
                });
            col = col.child(heading_row);

            if has_expanded_body {
                let body_tv = build_safe_markdown_view_with_piclist(
                    SharedString::from(format!("{id_prefix}-sec-body-{seed}-{h_line}")),
                    sec.body_markdown.clone(),
                    self.blocks.mermaid_cache.clone(),
                    self.blocks.security_audit.clone(),
                    pal,
                    self.prefs.locale,
                    piclist_resolver.clone(),
                )
                .selectable(selectable);
                col = col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pl(px(24.0))
                        .child(self.attach_inline_task_toggle(
                            body_tv,
                            block_id.clone(),
                            sec.body_byte_start,
                            can_toggle_tasks,
                            cx,
                        )),
                );
            }
            emitted_any = true;
            prev_was_heading_only = !has_expanded_body;
        }

        col.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsible_heading_spacing_tightens_consecutive_headings_and_keeps_full_gap_after_body() {
        let h2 = heading_metrics(2);
        assert_eq!(
            collapsible_heading_top_pad_px(false, false, h2.margin_top_px),
            0.0
        );
        assert_eq!(
            collapsible_heading_top_pad_px(true, false, h2.margin_top_px),
            h2.margin_top_px
        );
        assert_eq!(
            collapsible_heading_top_pad_px(true, true, h2.margin_top_px),
            GAP_ROW_PX
        );
        assert!(GAP_ROW_PX < h2.margin_top_px);
    }
}
