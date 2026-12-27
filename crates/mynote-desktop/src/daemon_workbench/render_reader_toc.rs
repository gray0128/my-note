//! Focus Reader TOC math helpers and rail/popover list rendering.

use super::*;
use crate::reader_capture::TocEntry;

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

pub(super) struct TocRowsRenderOpts {
    pub(super) active_toc_pos: usize,
    pub(super) popover_selected: Option<usize>,
    pub(super) close_popover_on_click: bool,
    pub(super) has_plugin_output: bool,
    pub(super) suppress_tooltips: bool,
}

pub(super) struct TocHeaderOpts {
    pub(super) active_toc_pos: usize,
    pub(super) toc_len: usize,
    pub(super) first_toc_section: usize,
    pub(super) is_popover: bool,
    pub(super) can_dock: bool,
    pub(super) modal_open: bool,
}

impl DaemonWorkbenchView {
    pub(super) fn render_toc_panel_header(
        &self,
        opts: TocHeaderOpts,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let s = t(self.prefs.locale);
        let mut actions = div().flex().items_center().gap_1().child(
            div()
                .text_size(px(SIZE_MICRO))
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
        } else {
            actions = actions.child(
                UiButton::new("reader-toc-toggle")
                    .ghost()
                    .compact()
                    .icon(IconName::PanelLeftClose)
                    .debug_selector(|| "reader-toc-toggle".to_string())
                    .tooltip_opt((!opts.modal_open).then(|| SharedString::from(s.reader_toc_hide)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.overlays.reader.set_toc_collapsed(true);
                        cx.notify();
                    })),
            );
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
                    .text_size(px(SIZE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(s.reader_toc_label),
            )
            .child(actions)
    }

    pub(super) fn render_toc_rows(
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
                    0 => (8.0, SIZE_UI),
                    1 => (18.0, SIZE_CAPTION),
                    _ => (28.0, SIZE_MICRO),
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

    pub(super) fn render_toc_scroll_box(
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
}
