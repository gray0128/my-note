use super::*;
use crate::reader_capture::{ReaderSegment, TocEntry};

pub(super) fn normalize_toc_depths(levels: &[u8]) -> Vec<u8> {
    let Some(min_level) = levels.iter().copied().min() else {
        return Vec::new();
    };
    levels
        .iter()
        .map(|&lvl| lvl.saturating_sub(min_level).min(2))
        .collect()
}

pub(super) fn resolve_toc_target_scroll_y(
    container_top: f32,
    item_top: f32,
    max_offset_y: f32,
    is_first_segment: bool,
) -> f32 {
    if is_first_segment {
        0.0
    } else {
        (container_top + 16.0 - item_top).clamp(-max_offset_y.max(0.0), 0.0)
    }
}

pub(super) fn resolve_active_toc_section(
    container_top: f32,
    offset_y: f32,
    max_offset_y: f32,
    toc_item_tops: &[(usize, f32)],
    current_active: usize,
    locked_scroll_y: Option<f32>,
) -> (usize, bool) {
    let Some(&(first_seg, _)) = toc_item_tops.first() else {
        return (0, false);
    };
    if let Some(ly) = locked_scroll_y
        && (offset_y - ly).abs() <= 2.5
    {
        return (current_active, true);
    }
    if offset_y >= -4.0 {
        return (first_seg, false);
    }
    if max_offset_y > 1.0 && (-offset_y) >= max_offset_y - 4.0 {
        return (toc_item_tops.last().map(|&(s, _)| s).unwrap_or(first_seg), false);
    }
    let threshold = container_top - offset_y + 52.0;
    let active = toc_item_tops
        .iter()
        .rev()
        .find(|&&(_, top)| top <= threshold)
        .map(|&(seg, _)| seg)
        .unwrap_or(first_seg);
    (active, false)
}

pub(super) fn step_toc_section(toc: &[TocEntry], current_section: usize, delta: isize) -> Option<usize> {
    if toc.is_empty() || delta == 0 {
        return None;
    }
    let cur_pos = toc
        .iter()
        .rposition(|e| e.block_idx <= current_section)
        .unwrap_or(0);
    let next_pos = (cur_pos as isize + delta).clamp(0, (toc.len() - 1) as isize) as usize;
    (next_pos != cur_pos).then(|| toc[next_pos].block_idx)
}

struct TocRowsRenderOpts {
    active_toc_pos: usize,
    popover_selected: Option<usize>,
    close_popover_on_click: bool,
    has_plugin_output: bool,
    suppress_tooltips: bool,
}

struct TocHeaderOpts {
    active_toc_pos: usize,
    toc_len: usize,
    first_toc_section: usize,
    is_popover: bool,
    can_dock: bool,
    modal_open: bool,
}

struct ReaderScrollSpyCtx {
    article_handle: ScrollHandle,
    toc_handle: ScrollHandle,
    last_observed: Rc<std::cell::Cell<f32>>,
    pending_section: Option<usize>,
    current_active: usize,
    locked_scroll_y: Option<f32>,
    scrolled_past_top: bool,
    segment_child_offset: usize,
    toc_seg_indices: Vec<usize>,
    weak: gpui_kit::WeakEntity<DaemonWorkbenchView>,
}

fn centered_reader_row(child: impl IntoElement) -> gpui_kit::Div {
    div()
        .flex_shrink_0()
        .w_full()
        .flex()
        .justify_center()
        .px_6()
        .child(child)
}

fn sync_reader_scroll_spy(ctx: &ReaderScrollSpyCtx, window: &mut Window, cx: &mut App) {
    let bounds = ctx.article_handle.bounds();
    if bounds.size.height <= px(1.0) {
        return;
    }
    let container_top = f32::from(bounds.top());
    let max_offset_y = f32::from(ctx.article_handle.max_offset().y).max(0.0);

    if let Some(target_seg) = ctx.pending_section {
        let child_ix = ctx.segment_child_offset + target_seg;
        let target_y = ctx
            .article_handle
            .bounds_for_item(child_ix)
            .map(|b| {
                resolve_toc_target_scroll_y(container_top, f32::from(b.top()), max_offset_y, target_seg == 0)
            })
            .unwrap_or(0.0);
        ctx.article_handle.set_offset(point(px(0.0), px(target_y)));
        ctx.last_observed.set(target_y);
        let toc_ix = ctx.toc_seg_indices.iter().position(|&seg| seg == target_seg);
        let weak = ctx.weak.clone();
        let toc_handle = ctx.toc_handle.clone();
        window.defer(cx, move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.overlays.reader.pending_scroll_section = None;
                this.overlays.reader.active_section = target_seg;
                this.overlays.reader.scroll_spy_locked_y = Some(px(target_y));
                this.overlays.reader.scrolled_past_top = target_y < -24.0;
                if let Some(ix) = toc_ix {
                    toc_handle.scroll_to_item(ix);
                }
                cx.notify();
            });
        });
        return;
    }

    let cur_offset_y = f32::from(ctx.article_handle.offset().y);
    let next_scrolled_past_top = cur_offset_y < -24.0;
    if (cur_offset_y - ctx.last_observed.get()).abs() <= 0.5
        && next_scrolled_past_top == ctx.scrolled_past_top
    {
        return;
    }
    ctx.last_observed.set(cur_offset_y);

    let toc_tops: Vec<(usize, f32)> = ctx
        .toc_seg_indices
        .iter()
        .filter_map(|&seg| {
            ctx.article_handle
                .bounds_for_item(ctx.segment_child_offset + seg)
                .map(|b| (seg, f32::from(b.top())))
        })
        .collect();
    let (next_active, keep_lock) = resolve_active_toc_section(
        container_top,
        cur_offset_y,
        max_offset_y,
        &toc_tops,
        ctx.current_active,
        ctx.locked_scroll_y,
    );
    let had_lock = ctx.locked_scroll_y.is_some();
    if next_active == ctx.current_active
        && keep_lock == had_lock
        && next_scrolled_past_top == ctx.scrolled_past_top
    {
        return;
    }
    let toc_ix = (next_active != ctx.current_active)
        .then(|| ctx.toc_seg_indices.iter().position(|&seg| seg == next_active))
        .flatten();
    let weak = ctx.weak.clone();
    let toc_handle = ctx.toc_handle.clone();
    window.defer(cx, move |_, cx| {
        let _ = weak.update(cx, |this, cx| {
            if this.overlays.reader.pending_scroll_section.is_some() {
                return;
            }
            this.overlays.reader.active_section = next_active;
            if !keep_lock {
                this.overlays.reader.scroll_spy_locked_y = None;
            }
            this.overlays.reader.scrolled_past_top = next_scrolled_past_top;
            if let Some(ix) = toc_ix {
                toc_handle.scroll_to_item(ix);
            }
            cx.notify();
        });
    });
}

impl DaemonWorkbenchView {
    fn render_toc_panel_header(
        &self,
        opts: TocHeaderOpts,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let s = t(self.prefs.locale);
        let mut actions = div().flex().items_center().gap_1().child(
            div()
                .text_xs()
                .text_color(pal.text_muted)
                .font_features(tnum_features())
                .child(format!("{} / {}", opts.active_toc_pos + 1, opts.toc_len)),
        );

        if self.overlays.reader.scrolled_past_top {
            let first_sec = opts.first_toc_section;
            let close_pop = opts.is_popover;
            actions = actions.child(
                UiButton::new("reader-toc-top")
                    .ghost()
                    .compact()
                    .icon(IconName::ArrowUp)
                    .debug_selector(|| "reader-toc-top".to_string())
                    .tooltip_opt((!opts.modal_open).then(|| SharedString::from(s.reader_toc_top)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.scroll_reader_to_top(first_sec, close_pop, cx);
                    })),
            );
        }

        if opts.is_popover {
            if opts.can_dock {
                actions = actions.child(
                    UiButton::new("reader-toc-dock")
                        .ghost()
                        .compact()
                        .icon(IconName::PanelLeftOpen)
                        .debug_selector(|| "reader-toc-dock".to_string())
                        .tooltip_opt((!opts.modal_open).then(|| SharedString::from(s.reader_toc_dock)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overlays.reader.set_toc_collapsed(false);
                            cx.notify();
                        })),
                );
            }
            actions = actions.child(ui_close_button(
                "reader-toc-popover-close",
                s.common_close,
                cx.listener(|this, _, _, cx| {
                    this.overlays.reader.close_toc_popover();
                    cx.notify();
                }),
            ));
        }

        div()
            .w_full()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(pal.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(s.reader_toc_label),
            )
            .child(actions)
    }

    fn render_toc_rows(
        &self,
        toc: &Rc<Vec<TocEntry>>,
        depths: &[u8],
        opts: TocRowsRenderOpts,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        toc.iter()
            .enumerate()
            .map(|(t_ix, item)| {
                let depth = depths.get(t_ix).copied().unwrap_or(0);
                let is_active = t_ix == opts.active_toc_pos;
                let is_kb_selected = opts.popover_selected == Some(t_ix);
                let (pl_px, font_px) = match depth {
                    0 => (8.0, 12.5),
                    1 => (18.0, 12.0),
                    _ => (28.0, 11.5),
                };
                let weight = match (depth, is_active) {
                    (0, true) | (1, true) => FontWeight::SEMIBOLD,
                    (0, false) | (_, true) => FontWeight::MEDIUM,
                    _ => FontWeight::NORMAL,
                };
                let fg = if is_active {
                    pal.accent
                } else if depth >= 2 {
                    pal.text_muted
                } else {
                    pal.text_secondary
                };
                let (hover_bg, active_bg, hover_fg) = if is_active {
                    (pal.accent_soft_hover, pal.accent_soft_active, pal.accent)
                } else {
                    (pal.bg_hover, pal.bg_active, pal.text)
                };
                let target_section = item.block_idx;
                let toc_for_click = Rc::clone(toc);
                let close_popover = opts.close_popover_on_click;
                let has_plugin = opts.has_plugin_output;

                let mut row = div()
                    .id(("reader-toc-item", t_ix))
                    .debug_selector(move || format!("reader-toc-item-{t_ix}"))
                    .flex_shrink_0()
                    .w_full()
                    .h(px(28.0))
                    .pl(px(pl_px))
                    .pr(px(8.0))
                    .rounded(px(R_CTRL_SM))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(font_px))
                    .font_weight(weight)
                    .text_color(fg)
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(pal.accent_soft))
                    .when(!is_active && is_kb_selected, |el| el.bg(pal.bg_hover))
                    .hover(move |h| h.bg(hover_bg).text_color(hover_fg))
                    .active(move |a| a.bg(active_bg).text_color(hover_fg))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.scroll_reader_to_section(
                            target_section,
                            toc_for_click.as_slice(),
                            has_plugin,
                            close_popover,
                            cx,
                        );
                    }))
                    .child(
                        div()
                            .w(px(2.5))
                            .h(px(14.0))
                            .flex_shrink_0()
                            .rounded(px(999.0))
                            .bg(if is_active {
                                pal.accent
                            } else {
                                transparent_black()
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(item.clean_title.clone()),
                    );

                if !opts.suppress_tooltips && item.clean_title.chars().count() > 14 {
                    let tip = SharedString::from(item.clean_title.clone());
                    row = row.tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    });
                }
                row.into_any_element()
            })
            .collect()
    }

    fn render_toc_scroll_box(
        &self,
        list_id: &'static str,
        max_h_px: Option<f32>,
        rows: Vec<AnyElement>,
    ) -> gpui_kit::Div {
        let list = div()
            .id(list_id)
            .w_full()
            .when_some(max_h_px, |el, mh| el.max_h(px(mh)))
            .when(max_h_px.is_none(), |el| el.size_full())
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(8.0))
            .py(px(8.0))
            .overflow_y_scroll()
            .track_scroll(&self.overlays.reader.toc_scroll_handle)
            .children(rows);

        div()
            .relative()
            .w_full()
            .when_some(max_h_px, |el, mh| el.max_h(px(mh)).flex().flex_col())
            .when(max_h_px.is_none(), |el| el.flex_1().min_h_0())
            .child(list)
            .vertical_scrollbar(&self.overlays.reader.toc_scroll_handle)
    }

    fn render_reader_article_viewport(
        &self,
        block_id: &str,
        segments: &[ReaderSegment],
        toc_seg_indices: Vec<usize>,
        has_plugin_output: bool,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let s = t(self.prefs.locale);
        let segment_child_offset = usize::from(has_plugin_output);
        let mut article_scroll = div()
            .id(SharedString::from(format!("focus-reader-scroll-{block_id}")))
            .size_full()
            .flex()
            .flex_col()
            .gap_5()
            .pt_6()
            .overflow_y_scroll()
            .track_scroll(&self.overlays.reader.article_scroll_handle);

        if let Some((ref plugin_id, ref result)) = self.overlays.reader.plugin_output {
            let reader_key = "__reader__".to_string();
            let e_dis = cx.entity().clone();
            let e_cpy = cx.entity().clone();
            let e_diff = cx.entity().clone();
            let e_exp = cx.entity().clone();
            let e_ins = cx.entity().clone();
            let e_set = cx.entity().clone();
            let r_key_diff = reader_key.clone();
            let r_key_exp = reader_key.clone();
            let reader_block_id = block_id.to_string();
            let callbacks = PluginActionCallbacks::default()
                .with_dismiss(move |_, cx| {
                    e_dis.update(cx, |this, cx| {
                        this.overlays.reader.plugin_output = None;
                        cx.notify();
                    });
                })
                .with_copied(move |_, window, cx| {
                    e_cpy.update(cx, |this, cx| {
                        this.push_toast(t(this.prefs.locale).common_copied, window, cx);
                    });
                })
                .with_toggle_diff_mode(move |show_raw, _, cx| {
                    let k = r_key_diff.clone();
                    e_diff.update(cx, |this, cx| {
                        this.plugins.diff_raw_overrides.insert(k, show_raw);
                        cx.notify();
                    });
                })
                .with_toggle_expand(move |expanded, _, cx| {
                    let k = r_key_exp.clone();
                    e_exp.update(cx, |this, cx| {
                        this.plugins.expanded_outputs.insert(k, expanded);
                        cx.notify();
                    });
                })
                .with_insert_block(move |_buf, after_id, lang, content, window, cx| {
                    let fallback_after = reader_block_id.clone();
                    e_ins.update(cx, |this, cx| {
                        if let Some(buf_id) = this.sync.active_buffer_id().map(ToOwned::to_owned) {
                            this.bridge.send(BgCommand::CreateBlockWithContent {
                                buffer_id: buf_id,
                                lang: if lang.trim().is_empty() {
                                    "markdown".to_string()
                                } else {
                                    lang
                                },
                                content,
                                after_id: after_id.or(Some(fallback_after)),
                                focus_after: false,
                            });
                            let msg = if matches!(this.prefs.locale, Locale::ZhCn) {
                                "已插入新块"
                            } else {
                                "Inserted new block"
                            };
                            this.push_toast(msg, window, cx);
                        }
                    });
                })
                .with_open_settings(move |pid, window, cx| {
                    e_set.update(cx, |this, cx| {
                        this.open_plugins_modal_for(&pid, window, cx);
                    });
                });
            let view_state = crate::plugin_view::PluginViewState {
                show_raw_diff: self.plugins.diff_raw_overrides.get(&reader_key).copied(),
                expanded: self
                    .plugins
                    .expanded_outputs
                    .get(&reader_key)
                    .copied()
                    .unwrap_or(false),
                block_lang: Some("markdown".to_string()),
            };
            article_scroll =
                article_scroll.child(centered_reader_row(div().w_full().max_w(px(720.0)).child(
                    crate::plugin_view::render_declarative_plugin_result_with_state(
                        0x5245_4144_4552_0001u64,
                        plugin_id,
                        result,
                        self.blocks.mermaid_cache.clone(),
                        self.blocks.security_audit.clone(),
                        callbacks,
                        view_state,
                        self.prefs.locale,
                    ),
                )));
        }

        if segments.is_empty() {
            article_scroll = article_scroll.child(centered_reader_row(
                div()
                    .w_full()
                    .max_w(px(720.0))
                    .py_8()
                    .text_sm()
                    .text_color(pal.text_muted)
                    .child(s.reader_empty_standard),
            ));
        } else {
            for (seg_idx, seg) in segments.iter().enumerate() {
                let seg_el: AnyElement = match seg {
                    ReaderSegment::Tier2Placeholder { block_idx, .. } => div()
                        .id(("reader-vault-redacted", *block_idx))
                        .debug_selector(move || format!("reader-seg-{seg_idx}"))
                        .w_full()
                        .max_w(px(720.0))
                        .px_4()
                        .py_3()
                        .rounded(px(8.0))
                        .bg(pal.bg_inset)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(pal.text_muted)
                        .child(IconName::Lock)
                        .child(s.reader_vault_redacted_card)
                        .into_any_element(),
                    ReaderSegment::Markdown {
                        block_id,
                        block_idx,
                        markdown,
                    }
                    | ReaderSegment::CodeBlock {
                        block_id,
                        block_idx,
                        fenced_markdown: markdown,
                        ..
                    } => {
                        let code_lang = match seg {
                            ReaderSegment::CodeBlock { lang, .. } => Some(lang.clone()),
                            _ => None,
                        };
                        let is_code = code_lang.is_some();
                        let seg_content: AnyElement = if is_code {
                            build_safe_markdown_view_themed_localized(
                                ("reader-code", *block_idx as u64),
                                markdown,
                                self.blocks.mermaid_cache.clone(),
                                self.blocks.security_audit.clone(),
                                pal.is_dark,
                                self.prefs.locale,
                            )
                            .selectable(true)
                            .into_any_element()
                        } else if seg_idx == 0
                            && let Some(fm) = crate::frontmatter::parse_leading_frontmatter(markdown)
                        {
                            let body_md = markdown[fm.byte_len..].to_string();
                            let expanded = !self.overlays.reader.frontmatter_collapsed;
                            let weak = cx.entity().downgrade();
                            let toggle_cb: std::rc::Rc<dyn Fn(&mut Window, &mut App)> =
                                std::rc::Rc::new(move |_, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.overlays.reader.frontmatter_collapsed =
                                            !this.overlays.reader.frontmatter_collapsed;
                                        cx.notify();
                                    });
                                });
                            let mut col = div().w_full().min_w_0().flex().flex_col().child(
                                crate::frontmatter::render_frontmatter_panel(
                                    SharedString::from(format!("reader-fm-{}", *block_idx)),
                                    &fm,
                                    expanded,
                                    pal,
                                    self.prefs.locale,
                                    Some("reader-fm-toggle".to_string()),
                                    Some(toggle_cb),
                                    cx,
                                ),
                            );
                            if !body_md.trim().is_empty() {
                                let resolver =
                                    self.bridge.piclist.markdown_resolver(self.bridge.cmd_tx.clone());
                                col = col.child(
                                    build_safe_markdown_view_with_piclist(
                                        ("reader-md", *block_idx as u64),
                                        body_md,
                                        self.blocks.mermaid_cache.clone(),
                                        self.blocks.security_audit.clone(),
                                        pal.is_dark,
                                        self.prefs.locale,
                                        resolver,
                                    )
                                    .selectable(true),
                                );
                            }
                            col.into_any_element()
                        } else {
                            let resolver = self.bridge.piclist.markdown_resolver(self.bridge.cmd_tx.clone());
                            build_safe_markdown_view_with_piclist(
                                ("reader-md", *block_idx as u64),
                                markdown,
                                self.blocks.mermaid_cache.clone(),
                                self.blocks.security_audit.clone(),
                                pal.is_dark,
                                self.prefs.locale,
                                resolver,
                            )
                            .selectable(true)
                            .into_any_element()
                        };
                        let bid_dbl = block_id.clone();
                        div()
                            .id((
                                if is_code {
                                    "reader-seg-code"
                                } else {
                                    "reader-seg-md"
                                },
                                *block_idx,
                            ))
                            .debug_selector(move || format!("reader-seg-{seg_idx}"))
                            .w_full()
                            .max_w(px(720.0))
                            .rounded(px(10.0))
                            .px_3()
                            .py_2()
                            .when(!is_code, |el| el.line_height(relative(1.75)))
                            .cursor_pointer()
                            .hover(|h| h.bg(pal.bg_card))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    if ev.click_count >= 2 {
                                        this.exit_reader_and_edit_block(&bid_dbl, window, cx);
                                    }
                                }),
                            )
                            .when_some(code_lang, |el, lang| {
                                el.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .pb_1()
                                        .child(div().text_xs().text_color(pal.text_muted).child(lang)),
                                )
                            })
                            .child(seg_content)
                            .into_any_element()
                    }
                };
                article_scroll = article_scroll.child(centered_reader_row(seg_el));
            }
            article_scroll = article_scroll.child(div().flex_shrink_0().w_full().h(px(120.0)));
        }

        let spy_ctx = ReaderScrollSpyCtx {
            article_handle: self.overlays.reader.article_scroll_handle.clone(),
            toc_handle: self.overlays.reader.toc_scroll_handle.clone(),
            last_observed: self.overlays.reader.last_observed_scroll_y.clone(),
            pending_section: self.overlays.reader.pending_scroll_section,
            current_active: self.overlays.reader.active_section,
            locked_scroll_y: self.overlays.reader.scroll_spy_locked_y.map(f32::from),
            scrolled_past_top: self.overlays.reader.scrolled_past_top,
            segment_child_offset,
            toc_seg_indices,
            weak: cx.entity().downgrade(),
        };

        div()
            .id("focus-reader-article-viewport")
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .relative()
            .on_scroll(cx.listener(|this, _, _, cx| {
                this.note_activity();
                let cur_y = f32::from(this.overlays.reader.article_scroll_handle.offset().y);
                if (cur_y - this.overlays.reader.last_observed_scroll_y.get()).abs() > 0.5 {
                    cx.notify();
                }
            }))
            .child(article_scroll)
            .child(
                canvas(
                    move |_, window, cx| sync_reader_scroll_spy(&spy_ctx, window, cx),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
                .top_0()
                .left_0(),
            )
            .vertical_scrollbar(&self.overlays.reader.article_scroll_handle)
    }

    pub(super) fn render_focus_reader_surface(
        &self,
        notebook_title: &str,
        entry: &BlockSyncEntry,
        viewport_w: f32,
        viewport_h: f32,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = t(self.prefs.locale);
        let projection = Self::project_reader_entry(entry);
        let block_id = entry.confirmed.id.clone();
        let block_title = projection
            .toc
            .first()
            .map(|e| e.clean_title.clone())
            .or_else(|| {
                crate::frontmatter::parse_leading_frontmatter(&entry.draft_text)
                    .and_then(|fm| crate::frontmatter::frontmatter_primary_title(&fm))
            })
            .unwrap_or_else(|| lang_display_name(&entry.confirmed.lang).to_string());

        let toc_mode = ReaderTocMode::resolve(
            projection.toc.len(),
            viewport_w,
            self.overlays.reader.toc_collapsed,
        );
        let popover_open = toc_mode == ReaderTocMode::Popover && self.overlays.reader.toc_popover_open;
        let modal_open = self.overlays.active_modal != ActiveModal::None;
        let suppress_underlying_tips = modal_open || popover_open;

        let active_toc_pos = projection
            .toc
            .iter()
            .position(|e| e.block_idx == self.overlays.reader.active_section)
            .unwrap_or(0);
        let first_toc_section = projection.toc.first().map(|e| e.block_idx).unwrap_or(0);
        let active_heading_title = projection
            .toc
            .get(active_toc_pos)
            .map(|e| e.clean_title.clone())
            .unwrap_or_else(|| s.reader_toc_label.to_string());
        let levels: Vec<u8> = projection.toc.iter().map(|e| e.level).collect();
        let depths = normalize_toc_depths(&levels);
        let toc_seg_indices: Vec<usize> = projection.toc.iter().map(|e| e.block_idx).collect();
        let toc_rc = Rc::new(projection.toc);
        let has_plugin_output = self.overlays.reader.plugin_output.is_some();

        let html_capsule_installed = self
            .drawers
            .plugin_manager
            .catalog
            .iter()
            .any(|p| p.summary.id == "html-capsule");
        let can_export_html =
            html_capsule_installed && !projection.has_tier2_blocks && !projection.segments.is_empty();
        let export_markdown = can_export_html.then(|| {
            projection
                .segments
                .iter()
                .filter_map(|seg| match seg {
                    ReaderSegment::Markdown { markdown, .. } => Some(markdown.as_str()),
                    ReaderSegment::CodeBlock { fenced_markdown, .. } => Some(fenced_markdown.as_str()),
                    ReaderSegment::Tier2Placeholder { .. } => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        });

        let bid_edit_hdr = block_id.clone();
        let bid_share_hdr = block_id.clone();
        let header_bar = div()
            .w_full()
            .px_4()
            .py_2()
            .bg(pal.bg_elev)
            .border_b_1()
            .border_color(pal.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(toc_mode == ReaderTocMode::Docked, |el| {
                        el.child(
                            UiButton::new("reader-toc-toggle")
                                .ghost()
                                .compact()
                                .selected(true)
                                .icon(IconName::PanelLeftClose)
                                .debug_selector(|| "reader-toc-toggle".to_string())
                                .tooltip_opt(
                                    (!suppress_underlying_tips)
                                        .then(|| SharedString::from(s.reader_toc_hide)),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overlays.reader.set_toc_collapsed(true);
                                    cx.notify();
                                })),
                        )
                    })
                    .when(toc_mode == ReaderTocMode::Popover, |el| {
                        let toc_len = toc_rc.len();
                        el.child(
                            UiButton::new("reader-toc-trigger")
                                .tone(if popover_open {
                                    ActionTone::SoftAccent
                                } else {
                                    ActionTone::Secondary
                                })
                                .compact()
                                .icon(IconName::Menu)
                                .trailing_icon(IconName::ChevronDown)
                                .debug_selector(|| "reader-toc-trigger".to_string())
                                .tooltip_opt(
                                    (!popover_open && !modal_open)
                                        .then(|| SharedString::from(s.reader_toc_show)),
                                )
                                .child_el(
                                    div()
                                        .max_w(px(180.0))
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(active_heading_title.clone()),
                                )
                                .child_el(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.0))
                                        .text_color(if popover_open { pal.accent } else { pal.text_muted })
                                        .font_features(tnum_features())
                                        .child(format!("{}/{}", active_toc_pos + 1, toc_len)),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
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
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(160.0))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .text_color(pal.text_muted)
                            .child(notebook_title.to_string()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(pal.text_muted)
                            .child("·"),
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
                            .child(block_title),
                    )
                    .when(viewport_w >= 860.0, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px_2()
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(pal.bg_inset)
                                .text_xs()
                                .text_color(pal.accent)
                                .child(s.reader_header_badge),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(viewport_w >= 1120.0, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .child(s.reader_double_click_hint),
                        )
                    })
                    .when(can_export_html, |el| {
                        let combined_md = export_markdown.clone().unwrap_or_default();
                        el.child(
                            UiButton::new("reader-export-html")
                                .secondary()
                                .compact()
                                .label(s.reader_export_html)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.flush_dirty_blocks();
                                    this.overlays.reader.plugin_output = None;
                                    let req_seq = this.next_plugin_req_seq();
                                    this.bridge.send(BgCommand::InvokeTier1Plugin {
                                        req_seq,
                                        plugin_id: "html-capsule".to_string(),
                                        block_id: None,
                                        slot: PluginSlot::Command,
                                        action: "export-html".to_string(),
                                        content: Some(combined_md.clone()),
                                        lang: Some("markdown".to_string()),
                                        expected_heads: Vec::new(),
                                    });
                                    cx.notify();
                                })),
                        )
                    })
                    .when(!projection.has_tier2_blocks || !self.vault.is_locked(), |el| {
                        el.child(
                            UiButton::new("reader-share-btn")
                                .secondary()
                                .compact()
                                .icon(IconName::Share2)
                                .label(if self.prefs.locale == Locale::ZhCn {
                                    "分享"
                                } else {
                                    "Share"
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_share_block_modal(bid_share_hdr.clone(), cx);
                                })),
                        )
                    })
                    .when(!projection.has_tier2_blocks, |el| {
                        el.child(
                            UiButton::new("reader-edit-btn")
                                .secondary()
                                .compact()
                                .icon(IconName::SquarePen)
                                .label(s.reader_edit_block)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.exit_reader_and_edit_block(&bid_edit_hdr, window, cx);
                                })),
                        )
                    })
                    .child(
                        UiButton::new("reader-exit-btn")
                            .ghost()
                            .compact()
                            .icon(IconName::X)
                            .label(s.topbar_reader_exit)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_reader_mode(window, cx);
                            })),
                    ),
            );

        let article_viewport = self.render_reader_article_viewport(
            &block_id,
            &projection.segments,
            toc_seg_indices,
            has_plugin_output,
            pal,
            cx,
        );

        let mut reader_body = div().flex_1().w_full().min_h_0().relative().flex().flex_row();

        if toc_mode == ReaderTocMode::Docked {
            let docked_rows = self.render_toc_rows(
                &toc_rc,
                &depths,
                TocRowsRenderOpts {
                    active_toc_pos,
                    popover_selected: None,
                    close_popover_on_click: false,
                    has_plugin_output,
                    suppress_tooltips: modal_open,
                },
                pal,
                cx,
            );
            let rail_header = self.render_toc_panel_header(
                TocHeaderOpts {
                    active_toc_pos,
                    toc_len: toc_rc.len(),
                    first_toc_section,
                    is_popover: false,
                    can_dock: false,
                    modal_open,
                },
                pal,
                cx,
            );
            reader_body = reader_body.child(
                div()
                    .id("reader-toc-rail")
                    .debug_selector(|| "reader-toc-rail".to_string())
                    .w(px(READER_TOC_RAIL_WIDTH))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .bg(pal.bg_elev)
                    .border_r_1()
                    .border_color(pal.border_subtle)
                    .child(rail_header)
                    .child(self.render_toc_scroll_box("reader-toc-list", None, docked_rows)),
            );
        }

        reader_body = reader_body.child(article_viewport);

        if popover_open {
            let popover_rows = self.render_toc_rows(
                &toc_rc,
                &depths,
                TocRowsRenderOpts {
                    active_toc_pos,
                    popover_selected: self.overlays.reader.toc_popover_selected,
                    close_popover_on_click: true,
                    has_plugin_output,
                    suppress_tooltips: modal_open,
                },
                pal,
                cx,
            );
            let popover_w = (viewport_w - 32.0).clamp(220.0, 304.0);
            let popover_list_max_h = (viewport_h * 0.62).clamp(200.0, 420.0);
            let popover_header = self.render_toc_panel_header(
                TocHeaderOpts {
                    active_toc_pos,
                    toc_len: toc_rc.len(),
                    first_toc_section,
                    is_popover: true,
                    can_dock: viewport_w >= READER_TOC_DOCK_MIN_WIDTH,
                    modal_open,
                },
                pal,
                cx,
            );
            let popover_card = ui_popover_surface("reader-toc-popover", R_POPOVER, pal)
                .debug_selector(|| "reader-toc-popover".to_string())
                .absolute()
                .top(px(8.0))
                .left(px(16.0))
                .w(px(popover_w))
                .flex()
                .flex_col()
                .child(popover_header)
                .child(self.render_toc_scroll_box(
                    "reader-toc-popover-list",
                    Some(popover_list_max_h),
                    popover_rows,
                ));

            reader_body = reader_body
                .child(
                    div()
                        .id("reader-toc-backdrop")
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.overlays.reader.close_toc_popover();
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
                .child(popover_card);
        }

        div()
            .id("focus-reader-root")
            .flex_1()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(pal.bg)
            .child(header_bar)
            .child(reader_body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_toc(block_indices: &[usize]) -> Vec<TocEntry> {
        block_indices
            .iter()
            .enumerate()
            .map(|(i, &block_idx)| TocEntry {
                block_id: "blk-long".to_string(),
                block_idx,
                level: ((i % 3) + 1) as u8,
                clean_title: format!("Section {}", i + 1),
            })
            .collect()
    }

    #[test]
    fn reader_toc_mode_resolves_across_counts_widths_and_collapse_state() {
        assert_eq!(ReaderTocMode::resolve(0, 1280.0, false), ReaderTocMode::Hidden);
        assert_eq!(ReaderTocMode::resolve(1, 1280.0, false), ReaderTocMode::Hidden);
        assert_eq!(
            ReaderTocMode::resolve(2, READER_TOC_DOCK_MIN_WIDTH, false),
            ReaderTocMode::Docked
        );
        assert_eq!(
            ReaderTocMode::resolve(2, READER_TOC_DOCK_MIN_WIDTH, true),
            ReaderTocMode::Popover
        );
        assert_eq!(
            ReaderTocMode::resolve(10, READER_TOC_DOCK_MIN_WIDTH - 1.0, false),
            ReaderTocMode::Popover
        );
    }

    #[test]
    fn normalize_toc_depths_shifts_minimum_level_to_zero_and_clamps_to_two() {
        assert_eq!(normalize_toc_depths(&[]), Vec::<u8>::new());
        assert_eq!(normalize_toc_depths(&[1, 2, 3]), vec![0, 1, 2]);
        assert_eq!(normalize_toc_depths(&[2, 3, 2]), vec![0, 1, 0]);
        assert_eq!(normalize_toc_depths(&[3, 3, 3]), vec![0, 0, 0]);
        assert_eq!(normalize_toc_depths(&[1, 4, 6]), vec![0, 2, 2]);
    }

    #[test]
    fn resolve_toc_target_scroll_y_handles_first_middle_and_clamped_bottom() {
        assert_eq!(resolve_toc_target_scroll_y(86.0, 110.0, 1800.0, true), 0.0);
        // Middle section: container_top(86) + 16 - item_top(602) = -500
        assert_eq!(resolve_toc_target_scroll_y(86.0, 602.0, 1800.0, false), -500.0);
        // Bottom section clamps cleanly to -max_offset_y
        assert_eq!(resolve_toc_target_scroll_y(86.0, 2400.0, 1800.0, false), -1800.0);
        // Non-scrollable short doc clamps to 0.0
        assert_eq!(resolve_toc_target_scroll_y(86.0, 200.0, 0.0, false), 0.0);
    }

    #[test]
    fn resolve_active_toc_section_handles_top_mid_bottom_and_click_lock() {
        assert_eq!(
            resolve_active_toc_section(86.0, -200.0, 1000.0, &[], 0, None),
            (0, false)
        );
        let tops = [(0, 110.0), (1, 420.0), (2, 780.0), (3, 1180.0), (4, 1320.0)];
        // Near top -> first section
        assert_eq!(
            resolve_active_toc_section(86.0, -2.0, 900.0, &tops, 2, None),
            (0, false)
        );
        // Mid scroll: threshold = 86 - (-700) + 52 = 838 -> section 2 (780 <= 838 < 1180)
        assert_eq!(
            resolve_active_toc_section(86.0, -700.0, 900.0, &tops, 0, None),
            (2, false)
        );
        // Clamped bottom -> last section when unlocked
        assert_eq!(
            resolve_active_toc_section(86.0, -898.0, 900.0, &tops, 2, None),
            (4, false)
        );
        // Click-lock keeps section 3 pinned even at clamped bottom (-900) within 2.5px tolerance
        assert_eq!(
            resolve_active_toc_section(86.0, -898.5, 900.0, &tops, 3, Some(-900.0)),
            (3, true)
        );
        // Manual scroll away (> 2.5px) breaks lock and computes real active section
        assert_eq!(
            resolve_active_toc_section(86.0, -700.0, 900.0, &tops, 3, Some(-900.0)),
            (2, false)
        );
    }

    #[test]
    fn step_toc_section_steps_and_clamps_cleanly() {
        let toc = sample_toc(&[0, 1, 2, 3]);
        assert_eq!(step_toc_section(&[], 0, 1), None);
        assert_eq!(step_toc_section(&toc, 0, 0), None);
        assert_eq!(step_toc_section(&toc, 0, -1), None);
        assert_eq!(step_toc_section(&toc, 0, 1), Some(1));
        assert_eq!(step_toc_section(&toc, 1, 1), Some(2));
        assert_eq!(step_toc_section(&toc, 3, 1), None);
        assert_eq!(step_toc_section(&toc, 3, -1), Some(2));

        // Note with preamble where TOC begins at segment index 1
        let with_preamble = sample_toc(&[1, 2, 3]);
        assert_eq!(step_toc_section(&with_preamble, 0, -1), None);
        assert_eq!(step_toc_section(&with_preamble, 0, 1), Some(2));
        assert_eq!(step_toc_section(&with_preamble, 2, -1), Some(1));
    }

    fn build_long_markdown(heading_count: usize) -> String {
        let mut md = String::new();
        for i in 0..heading_count {
            let prefix = match i % 3 {
                0 => "#",
                1 => "##",
                _ => "###",
            };
            md.push_str(&format!("{prefix} Section {} Heading Title\n\n", i + 1));
            for p in 0..3 {
                md.push_str(&format!(
                    "Paragraph {} inside section {} providing steady editorial prose height for continuous scroll verification.\n\n",
                    p + 1,
                    i + 1
                ));
            }
        }
        md
    }

    struct ReaderPrefsGuard {
        path: Option<PathBuf>,
        original: Option<Vec<u8>>,
    }

    impl ReaderPrefsGuard {
        fn capture() -> Self {
            let path = crate::prefs::desktop_prefs_path();
            let original = path.as_ref().and_then(|p| std::fs::read(p).ok());
            Self { path, original }
        }
    }

    impl Drop for ReaderPrefsGuard {
        fn drop(&mut self) {
            if let Some(ref p) = self.path {
                match &self.original {
                    Some(bytes) => {
                        let _ = std::fs::write(p, bytes);
                    }
                    None => {
                        let _ = std::fs::remove_file(p);
                    }
                }
            }
        }
    }

    fn setup_reader_workbench(
        cx: &mut gpui_kit::TestAppContext,
        win_size: Size<Pixels>,
        markdown: String,
    ) -> (
        Entity<DaemonWorkbenchView>,
        &mut gpui_kit::VisualTestContext,
        PathBuf,
    ) {
        use gpui_kit::component::Root;

        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let dir = std::env::temp_dir().join(format!(
            "mn-reader-toc-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new(dir.clone(), window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        vcx.simulate_resize(win_size);
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.conn.connected_port = Some(19876);
                let conn_gen = this.sync.generation();
                let _ = this.sync.on_ws_frame(
                    conn_gen,
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![crate::protocol::BufferDto {
                            id: "buf-reader".to_string(),
                            name: "Reading Room".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(1),
                            updated_at_ms: 1,
                        }],
                        deleted_ids: vec![],
                    },
                );
                let (cg, seq) = this.sync.begin_buffer_load("buf-reader".to_string());
                let _ = this.sync.apply_buffer_blocks(
                    cg,
                    "buf-reader",
                    seq,
                    vec![BlockDto {
                        id: "blk-long".to_string(),
                        buffer_id: "buf-reader".to_string(),
                        buffer_name: Some("Reading Room".to_string()),
                        position: "a0".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".to_string()],
                        display_op_id: Some("op-1".to_string()),
                        has_conflict: false,
                        content: Some(markdown),
                        versions: vec![],
                        updated_at_ms: 1,
                    }],
                );
                this.open_reader_for_block("blk-long", window, cx);
            });
        });
        redraw(vcx);
        (view, vcx, dir)
    }

    fn redraw(vcx: &mut gpui_kit::VisualTestContext) {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }

    fn click_selector(vcx: &mut gpui_kit::VisualTestContext, selector: &'static str) {
        let bounds = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}` to be rendered"));
        vcx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
        redraw(vcx);
    }

    #[gpui_kit::test]
    fn focus_reader_wide_docked_toc_continuous_scroll_click_lock_and_keyboard(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let _prefs = ReaderPrefsGuard::capture();
        let md = build_long_markdown(22);
        let (view, vcx, dir) = setup_reader_workbench(cx, size(px(1180.0), px(780.0)), md);

        // 1. Docked rail rendered, all 22 TOC items exist (no 18-item cap), seg 0 rendered.
        assert!(vcx.debug_bounds("reader-toc-rail").is_some());
        assert!(vcx.debug_bounds("reader-toc-trigger").is_none());
        assert!(vcx.debug_bounds("reader-toc-item-0").is_some());
        assert!(vcx.debug_bounds("reader-toc-item-18").is_some());
        assert!(vcx.debug_bounds("reader-toc-item-21").is_some());
        assert!(vcx.debug_bounds("reader-seg-0").is_some());
        assert!(vcx.debug_bounds("reader-seg-21").is_some());

        // 2. Clicking middle TOC item scrolls article without dropping seg 0.
        click_selector(vcx, "reader-toc-item-10");
        vcx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.reader_active_section(), 10);
            assert!(
                v.reader_scroll_offset_y() < 0.0,
                "expected negative scroll offset after jumping to section 10, got {}",
                v.reader_scroll_offset_y()
            );
        });
        assert!(
            vcx.debug_bounds("reader-seg-0").is_some(),
            "segment 0 must remain mounted in continuous scroll viewport"
        );
        assert!(vcx.debug_bounds("reader-toc-top").is_some());

        // 3. Scroll TOC rail to bottom item and click item 21; stays locked across redraw.
        vcx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.overlays.reader.toc_scroll_handle.scroll_to_item(21);
                cx.notify();
            });
        });
        redraw(vcx);
        click_selector(vcx, "reader-toc-item-21");
        vcx.update(|_, cx| {
            assert_eq!(view.read(cx).reader_active_section(), 21);
        });
        redraw(vcx);
        vcx.update(|_, cx| {
            assert_eq!(
                view.read(cx).reader_active_section(),
                21,
                "active section must stay locked on clamped last section after redraw"
            );
        });

        // 4. '[' and ']' navigate sections cleanly.
        vcx.simulate_keystrokes("[");
        redraw(vcx);
        vcx.update(|_, cx| {
            assert_eq!(view.read(cx).reader_active_section(), 20);
        });
        vcx.simulate_keystrokes("]");
        redraw(vcx);
        vcx.update(|_, cx| {
            assert_eq!(view.read(cx).reader_active_section(), 21);
        });

        // 5. Clicking reader-toc-top scrolls cleanly back to top (offset 0, section 0).
        click_selector(vcx, "reader-toc-top");
        vcx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.reader_active_section(), 0);
            assert!((v.reader_scroll_offset_y() - 0.0).abs() < 0.5);
        });

        // 6. ToggleSidebar in Focus Reader toggles TOC without mutating background sidebar_open.
        let sidebar_before = vcx.update(|_, cx| view.read(cx).sidebar_open);
        vcx.update(|window, cx| {
            window.dispatch_action(Box::new(ToggleSidebar), cx);
        });
        redraw(vcx);
        vcx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.sidebar_open, sidebar_before);
            assert!(v.reader_toc_collapsed());
        });
        assert!(vcx.debug_bounds("reader-toc-rail").is_none());
        assert!(vcx.debug_bounds("reader-toc-trigger").is_some());

        // Restore rail via 'o', then collapse again via 'o'.
        vcx.simulate_keystrokes("o");
        redraw(vcx);
        assert!(vcx.debug_bounds("reader-toc-rail").is_some());
        vcx.simulate_keystrokes("o");
        redraw(vcx);
        assert!(vcx.debug_bounds("reader-toc-rail").is_none());
        assert!(vcx.debug_bounds("reader-toc-trigger").is_some());

        // 7. Click trigger -> popover opens; first Esc closes popover only; second Esc exits reader.
        click_selector(vcx, "reader-toc-trigger");
        assert!(vcx.debug_bounds("reader-toc-popover").is_some());
        vcx.update(|_, cx| {
            assert!(view.read(cx).reader_toc_popover_open());
        });

        vcx.update(|window, cx| {
            window.dispatch_action(Box::new(DismissTopOverlay), cx);
        });
        redraw(vcx);
        assert!(vcx.debug_bounds("reader-toc-popover").is_none());
        vcx.update(|_, cx| {
            let v = view.read(cx);
            assert!(!v.reader_toc_popover_open());
            assert_eq!(v.reader_block_id(), Some("blk-long"));
        });

        vcx.update(|window, cx| {
            window.dispatch_action(Box::new(DismissTopOverlay), cx);
        });
        redraw(vcx);
        vcx.update(|_, cx| {
            assert_eq!(view.read(cx).reader_block_id(), None);
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    fn focus_reader_narrow_window_uses_popover_and_auto_closes_on_jump(cx: &mut gpui_kit::TestAppContext) {
        let _prefs = ReaderPrefsGuard::capture();
        let md = build_long_markdown(10);
        let (view, vcx, dir) = setup_reader_workbench(cx, size(px(880.0), px(700.0)), md);

        assert!(vcx.debug_bounds("reader-toc-rail").is_none());
        assert!(vcx.debug_bounds("reader-toc-trigger").is_some());
        assert!(vcx.debug_bounds("reader-toc-popover").is_none());

        click_selector(vcx, "reader-toc-trigger");
        assert!(vcx.debug_bounds("reader-toc-popover").is_some());
        assert!(vcx.debug_bounds("reader-toc-item-5").is_some());

        click_selector(vcx, "reader-toc-item-5");
        assert!(
            vcx.debug_bounds("reader-toc-popover").is_none(),
            "clicking a TOC row in Popover mode must auto-close the popover"
        );
        vcx.update(|_, cx| {
            let v = view.read(cx);
            assert!(!v.reader_toc_popover_open());
            assert_eq!(v.reader_active_section(), 5);
            assert!(
                v.reader_scroll_offset_y() < 0.0,
                "expected article scroll offset < 0 after jumping to section 5, got {}",
                v.reader_scroll_offset_y()
            );
        });

        // Keyboard navigation inside popover: open via 'o', Down to section 6, Enter to jump & close.
        vcx.simulate_keystrokes("o");
        redraw(vcx);
        assert!(vcx.debug_bounds("reader-toc-popover").is_some());
        vcx.simulate_keystrokes("down");
        redraw(vcx);
        vcx.simulate_keystrokes("enter");
        redraw(vcx);
        assert!(vcx.debug_bounds("reader-toc-popover").is_none());
        vcx.update(|_, cx| {
            let v = view.read(cx);
            assert!(!v.reader_toc_popover_open());
            assert_eq!(v.reader_active_section(), 6);
        });

        let _ = std::fs::remove_dir_all(&dir);
    }
}
