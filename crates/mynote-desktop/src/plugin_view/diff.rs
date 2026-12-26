//! Line-level diff segmentation, accurate line/edit statistics, and wrapped `StyledText`
//! rendering shared by `DeclarativeView::Diff`, History Drawer, and Conflict Resolution bars.

use std::ops::Range;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, FontWeight, HighlightStyle, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, StrikethroughStyle, Styled, StyledText, div, px,
};

use crate::markdown::MarkdownSecurityAudit;
use crate::mermaid::MermaidTextureCache;
use crate::prefs::Locale;
use crate::theme::{EditorialPalette, tnum_features};
use crate::ui::{R_INSET, UiButton, ui_segmented_item, ui_segmented_track};
use crate::word_diff::{DiffKind, InlineWordDiff, compute_inline_word_diff};

use super::localize::{contains_cjk, is_zh, localize_diff_label, ui_text};
use super::trays::{copy_btn, insert_btn, meta_badge};
use super::views::render_markdown_inset;
use super::{PluginActionCallbacks, PluginViewState};

pub const DEFAULT_DIFF_MAX_HEIGHT_PX: f32 = 360.0;

/// One logical line reconstructed from an [`InlineWordDiff`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffLine {
    pub segments: Vec<(DiffKind, String)>,
    pub has_add: bool,
    pub has_del: bool,
}

/// Human-readable line-level change statistics derived from [`build_diff_lines`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiffLineStats {
    pub added_lines: usize,
    pub removed_lines: usize,
    pub modified_lines: usize,
    pub total_lines: usize,
    pub is_identical: bool,
}

fn line_uniform_change(line: &DiffLine) -> Option<DiffKind> {
    if line.has_add && !line.has_del && line.segments.iter().all(|(k, _)| *k == DiffKind::Added) {
        Some(DiffKind::Added)
    } else if !line.has_add && line.has_del && line.segments.iter().all(|(k, _)| *k == DiffKind::Removed) {
        Some(DiffKind::Removed)
    } else {
        None
    }
}

impl DiffLine {
    fn mark_kind(&mut self, kind: DiffKind) {
        self.has_add |= kind == DiffKind::Added;
        self.has_del |= kind == DiffKind::Removed;
    }
}

/// Split an [`InlineWordDiff`] into logical lines without falsely flagging an unchanged
/// preceding line when a subsequent `Added` or `Removed` segment begins with `'\n'`.
pub fn build_diff_lines(diff: &InlineWordDiff) -> (Vec<DiffLine>, DiffLineStats) {
    let is_identical = diff.added_tokens == 0 && diff.removed_tokens == 0;
    if diff.segments.is_empty() {
        return (
            Vec::new(),
            DiffLineStats {
                is_identical,
                ..Default::default()
            },
        );
    }

    let mut lines: Vec<DiffLine> = vec![DiffLine::default()];

    for seg in &diff.segments {
        let mut parts = seg.text.split('\n').peekable();
        while let Some(part) = parts.next() {
            if !part.is_empty()
                && let Some(current) = lines.last_mut()
            {
                current.mark_kind(seg.kind);
                current.segments.push((seg.kind, part.to_string()));
            }
            if parts.peek().is_some() {
                // Only flag a line closed by `\n` when it is a genuinely added/removed blank line.
                if let Some(current) = lines.last_mut()
                    && current.segments.is_empty()
                {
                    current.mark_kind(seg.kind);
                }
                lines.push(DiffLine::default());
            }
        }
    }

    if lines.len() > 1
        && lines
            .last()
            .is_some_and(|l| l.segments.is_empty() && !l.has_add && !l.has_del)
    {
        lines.pop();
    }

    let (mut added_lines, mut removed_lines, mut modified_lines) = (0, 0, 0);
    for line in &lines {
        match (line.has_add, line.has_del) {
            (true, false) => added_lines += 1,
            (false, true) => removed_lines += 1,
            (true, true) => modified_lines += 1,
            (false, false) => {}
        }
    }

    let stats = DiffLineStats {
        added_lines,
        removed_lines,
        modified_lines,
        total_lines: lines.len(),
        is_identical,
    };
    (lines, stats)
}

/// Decide whether a `DeclarativeView::Diff` represents prose/bilingual content that should
/// default to rendered Markdown Preview (`true`) rather than raw monospace diff (`false`).
pub fn is_prose_diff(
    plugin_id: &str,
    before_label: Option<&str>,
    after_label: Option<&str>,
    block_lang: Option<&str>,
) -> bool {
    if plugin_id == "bi-translate" || (before_label == Some("Original") && after_label == Some("Bilingual")) {
        return true;
    }
    if plugin_id != "dev-toolkit"
        && let Some(lang) = block_lang
    {
        return matches!(
            lang.trim().to_ascii_lowercase().as_str(),
            "markdown" | "md" | "text" | "txt"
        );
    }
    false
}

/// Compute effective raw-diff mode (`true` = raw line diff, `false` = rendered Markdown preview).
pub fn effective_show_raw_diff(
    plugin_id: &str,
    before_label: Option<&str>,
    after_label: Option<&str>,
    view_state: &PluginViewState,
) -> bool {
    view_state.show_raw_diff.unwrap_or_else(|| {
        !is_prose_diff(
            plugin_id,
            before_label,
            after_label,
            view_state.block_lang.as_deref(),
        )
    })
}

fn format_edit_count(count: usize, zh: bool) -> String {
    if zh {
        format!("{count} 处变更")
    } else if count == 1 {
        "1 edit".to_string()
    } else {
        format!("{count} edits")
    }
}

fn line_unit(count: usize, zh: bool) -> &'static str {
    if zh {
        "行"
    } else if count == 1 {
        "line"
    } else {
        "lines"
    }
}

/// Format accurate localized line/edit statistics (`+6 行`, `+6 -1 lines`, `1 处变更`, `无差异`).
pub fn format_diff_stats_label(stats: &DiffLineStats, locale: Locale) -> String {
    let zh = is_zh(locale);
    if stats.is_identical {
        return ui_text(locale).no_differences.to_string();
    }
    let (added, removed, modified) = (stats.added_lines, stats.removed_lines, stats.modified_lines);
    if added == 0 && removed == 0 {
        return format_edit_count(modified.max(1), zh);
    }

    let mut part = String::new();
    if added > 0 {
        part.push_str(&format!("+{added}"));
    }
    if removed > 0 {
        if !part.is_empty() {
            part.push(' ');
        }
        part.push_str(&format!("-{removed}"));
    }
    part.push(' ');
    part.push_str(line_unit(added + removed, zh));
    if modified > 0 {
        format!("{part} · {}", format_edit_count(modified, zh))
    } else {
        part
    }
}

/// Build the concatenated text and valid UTF-8 byte highlight ranges for one [`DiffLine`]
/// so GPUI's [`StyledText`] wraps naturally without horizontal mid-word clipping.
pub fn build_line_styled_text(
    line: &DiffLine,
    pal: &EditorialPalette,
) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    if line.segments.is_empty() {
        return (" ".to_string(), Vec::new());
    }
    let uniform = line_uniform_change(line);
    let mut text = String::with_capacity(line.segments.iter().map(|(_, s)| s.len()).sum());
    let mut highlights = Vec::new();

    for (kind, seg) in &line.segments {
        if seg.is_empty() {
            continue;
        }
        let start = text.len();
        text.push_str(seg);
        let end = text.len();
        match kind {
            DiffKind::Equal => {}
            DiffKind::Added => highlights.push((
                start..end,
                HighlightStyle {
                    color: Some(pal.diff_add_fg),
                    background_color: (uniform != Some(DiffKind::Added)).then_some(pal.diff_add_bg),
                    ..Default::default()
                },
            )),
            DiffKind::Removed => highlights.push((
                start..end,
                HighlightStyle {
                    color: Some(pal.diff_del_fg),
                    background_color: (uniform != Some(DiffKind::Removed)).then_some(pal.diff_del_bg),
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(pal.diff_del_fg),
                    }),
                    ..Default::default()
                },
            )),
        }
    }
    (text, highlights)
}

fn render_diff_label_pair(before_lbl: String, after_lbl: String, pal: &EditorialPalette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .min_w_0()
        .text_xs()
        .child(div().text_color(pal.diff_del_fg).child(before_lbl))
        .child(div().text_color(pal.text_muted).child("→"))
        .child(div().text_color(pal.diff_add_fg).child(after_lbl))
        .into_any_element()
}

pub(crate) fn render_diff_stats_pill(
    stats: &DiffLineStats,
    pal: &EditorialPalette,
    locale: Locale,
) -> AnyElement {
    let zh = is_zh(locale);
    if stats.is_identical {
        return meta_badge(ui_text(locale).no_differences.to_string(), None, pal);
    }

    let mut row = div()
        .flex()
        .items_center()
        .gap_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .font_features(tnum_features());
    if stats.added_lines == 0 && stats.removed_lines == 0 {
        return row
            .text_color(pal.amber)
            .child(format_edit_count(stats.modified_lines.max(1), zh))
            .into_any_element();
    }
    if stats.added_lines > 0 {
        row = row.child(
            div()
                .text_color(pal.diff_add_fg)
                .child(format!("+{}", stats.added_lines)),
        );
    }
    if stats.removed_lines > 0 {
        row = row.child(
            div()
                .text_color(pal.diff_del_fg)
                .child(format!("-{}", stats.removed_lines)),
        );
    }
    row = row.child(
        div()
            .text_color(pal.text_muted)
            .child(line_unit(stats.added_lines + stats.removed_lines, zh)),
    );
    if stats.modified_lines > 0 {
        row = row.child(
            div()
                .text_color(pal.amber)
                .child(format!("· {}", format_edit_count(stats.modified_lines, zh))),
        );
    }
    row.into_any_element()
}

pub(crate) struct DiffTrayParts {
    pub meta: Vec<AnyElement>,
    pub actions: Vec<AnyElement>,
    pub body: AnyElement,
    pub can_expand: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_diff_tray_parts(
    id_seed: u64,
    plugin_id: &str,
    before: String,
    after: String,
    before_label: Option<String>,
    after_label: Option<String>,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    callbacks: &PluginActionCallbacks,
    view_state: &PluginViewState,
    locale: Locale,
    pal: &EditorialPalette,
    cx: &App,
) -> DiffTrayParts {
    let ui = ui_text(locale);
    let diff = compute_inline_word_diff(&before, &after);
    let (_, stats) = build_diff_lines(&diff);
    let show_raw = effective_show_raw_diff(
        plugin_id,
        before_label.as_deref(),
        after_label.as_deref(),
        view_state,
    );

    let mut meta = Vec::new();
    if show_raw {
        meta.push(
            div()
                .text_xs()
                .text_color(pal.text_muted)
                .child("·")
                .into_any_element(),
        );
        meta.push(render_diff_label_pair(
            localize_diff_label(before_label.as_deref(), false, locale),
            localize_diff_label(after_label.as_deref(), true, locale),
            pal,
        ));
    }
    meta.push(render_diff_stats_pill(&stats, pal, locale));

    let mut actions = Vec::new();
    if let Some(on_toggle) = callbacks.on_toggle_diff_mode.clone() {
        let seg = |tag, label, active, raw_val: bool, cb: super::PluginToggleDiffModeFn| {
            ui_segmented_item((tag, id_seed), label, active, false, pal)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, w, cx| cb(raw_val, w, cx))
        };
        actions.push(
            ui_segmented_track(false, pal)
                .child(seg(
                    "plugin-diff-mode-preview",
                    ui.preview,
                    !show_raw,
                    false,
                    on_toggle.clone(),
                ))
                .child(seg("plugin-diff-mode-raw", ui.diff, show_raw, true, on_toggle))
                .into_any_element(),
        );
    }
    if before != after
        && let Some(on_apply) = callbacks.on_apply_replace.clone()
    {
        let payload = after.clone();
        actions.push(
            UiButton::new(("plugin-diff-apply", id_seed))
                .primary()
                .compact()
                .icon(IconName::Check)
                .stop_propagation()
                .label(ui.apply)
                .on_click(move |_, w, cx| on_apply(payload.clone(), None, w, cx))
                .into_any_element(),
        );
    }
    if let Some(on_insert) = callbacks.on_insert_block.clone() {
        let insert_lang = view_state
            .block_lang
            .clone()
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| "markdown".to_string());
        actions.push(insert_btn(
            ("plugin-diff-insert", id_seed),
            insert_lang,
            after.clone(),
            on_insert,
            ui.insert_below,
        ));
    }
    actions.push(copy_btn(
        ("plugin-diff-copy", id_seed),
        ui.copy,
        after.clone(),
        callbacks.on_copied.clone(),
    ));

    let can_expand = stats.total_lines > 14 || after.len() > 700 || view_state.expanded;
    let body = if show_raw {
        render_diff_lines_inner(
            id_seed,
            &diff,
            before_label.as_deref(),
            after_label.as_deref(),
            locale,
            view_state.expanded,
            false,
            cx,
        )
    } else {
        render_markdown_inset(
            id_seed,
            "plugin-diff-preview-scroll",
            after,
            mermaid_cache,
            security_audit,
            view_state.expanded,
            locale,
            pal,
        )
    };
    DiffTrayParts {
        meta,
        actions,
        body,
        can_expand,
    }
}

/// Render an [`InlineWordDiff`] line-by-line in monospace font using wrapping [`StyledText`].
/// Preserves exact legacy signature for `workbench_panels/history.rs` and `render_cards.rs`.
pub fn render_inline_word_diff_lines(
    id_seed: u64,
    diff: &InlineWordDiff,
    before_label: Option<&str>,
    after_label: Option<&str>,
    cx: &App,
) -> AnyElement {
    let inferred = if before_label.is_some_and(contains_cjk) || after_label.is_some_and(contains_cjk) {
        Locale::ZhCn
    } else {
        Locale::En
    };
    render_inline_word_diff_lines_localized(id_seed, diff, before_label, after_label, inferred, false, cx)
}

/// Locale-aware, height-bounded [`InlineWordDiff`] renderer with optional expansion.
pub fn render_inline_word_diff_lines_localized(
    id_seed: u64,
    diff: &InlineWordDiff,
    before_label: Option<&str>,
    after_label: Option<&str>,
    locale: Locale,
    expanded: bool,
    cx: &App,
) -> AnyElement {
    render_diff_lines_inner(
        id_seed,
        diff,
        before_label,
        after_label,
        locale,
        expanded,
        true,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_diff_lines_inner(
    id_seed: u64,
    diff: &InlineWordDiff,
    before_label: Option<&str>,
    after_label: Option<&str>,
    locale: Locale,
    expanded: bool,
    show_header: bool,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let mono_font = cx.theme().mono_font_family.clone();
    let (lines, stats) = build_diff_lines(diff);

    let body: AnyElement = if stats.is_identical {
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_3()
            .text_xs()
            .text_color(pal.text_muted)
            .child(
                Icon::new(IconName::CircleCheck)
                    .with_size(px(14.0))
                    .text_color(pal.green),
            )
            .child(ui_text(locale).no_differences)
            .into_any_element()
    } else {
        let digits = lines.len().max(1).to_string().len().max(2);
        let gutter_w = [26.0, 26.0, 26.0, 34.0, 42.0]
            .get(digits)
            .copied()
            .unwrap_or(50.0);
        let rows = lines.iter().enumerate().map(|(idx, line)| {
            let (marker, marker_color) = match (line.has_add, line.has_del) {
                (true, true) => ("±", pal.amber),
                (true, false) => ("+", pal.diff_add_fg),
                (false, true) => ("-", pal.diff_del_fg),
                (false, false) => (" ", pal.text_muted),
            };
            let row_bg = match line_uniform_change(line) {
                Some(DiffKind::Added) => pal.diff_add_bg,
                Some(DiffKind::Removed) => pal.diff_del_bg,
                _ => pal.bg_card,
            };
            let (line_text, highlights) = build_line_styled_text(line, &pal);
            let num_col = div()
                .w(px(gutter_w))
                .flex_shrink_0()
                .text_right()
                .text_color(pal.text_muted)
                .font_features(tnum_features())
                .child(format!("{:>width$}", idx + 1, width = digits));
            let mark_col = div()
                .w(px(12.0))
                .flex_shrink_0()
                .text_center()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(marker_color)
                .child(marker);
            let text_col = div()
                .flex_1()
                .min_w_0()
                .text_color(pal.text)
                .child(StyledText::new(line_text).with_highlights(highlights));
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap_1p5()
                .px_2p5()
                .py_0p5()
                .bg(row_bg)
                .child(num_col)
                .child(mark_col)
                .child(text_col)
        });
        div()
            .id(("inline-word-diff-scroll", id_seed))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .py_1()
            .font_family(mono_font)
            .text_xs()
            .when(!expanded, |d| d.max_h(px(DEFAULT_DIFF_MAX_HEIGHT_PX)))
            .overflow_y_scrollbar()
            .children(rows)
            .into_any_element()
    };

    let mut root = div()
        .id(("inline-word-diff", id_seed))
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(R_INSET))
        .border_1()
        .border_color(if show_header {
            pal.border
        } else {
            pal.border_subtle
        })
        .bg(pal.bg_card)
        .overflow_hidden();

    if show_header {
        let header = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .bg(pal.bg_inset)
            .border_b_1()
            .border_color(pal.border_subtle)
            .child(render_diff_label_pair(
                localize_diff_label(before_label, false, locale),
                localize_diff_label(after_label, true, locale),
                &pal,
            ))
            .child(render_diff_stats_pill(&stats, &pal, locale));
        root = root.child(header);
    }

    root.child(body).into_any_element()
}
