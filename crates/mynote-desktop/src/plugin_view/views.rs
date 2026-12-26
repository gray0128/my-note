//! Renderers and pure formatting helpers for `DeclarativeView::{Markdown, Mermaid, Table, Kv, Code}`
//! plus the standalone `DeclarativeViewElement`.

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, img, px,
};
use mynote_core::plugin::{DeclarativeView, KvEntry};

use crate::markdown::{MarkdownSecurityAudit, build_safe_markdown_view_with_palette};
use crate::mermaid::MermaidTextureCache;
use crate::prefs::Locale;
use crate::theme::{EditorialPalette, tnum_features};
use crate::ui::R_INSET;
use crate::word_diff::compute_inline_word_diff;

use super::diff::render_inline_word_diff_lines_localized;
use super::localize::{CellSemanticTone, localize_table_cell_with_tone, localize_table_header, ui_text};
use super::trays::copy_btn;
use super::{PluginCopyFn, PluginViewState, copy_text};

pub const DEFAULT_MARKDOWN_MAX_HEIGHT_PX: f32 = 380.0;
pub const DEFAULT_DATA_VIEW_MAX_HEIGHT_PX: f32 = 320.0;

/// Detect whether a table cell value is a numeric literal suitable for right-alignment.
pub fn is_numeric_cell(cell: &str) -> bool {
    let trimmed = cell.trim();
    if trimmed.is_empty() {
        return false;
    }
    let stripped = trimmed
        .strip_prefix(['$', '¥', '€', '£', '+', '-'])
        .unwrap_or(trimmed);
    let stripped = stripped.strip_suffix('%').unwrap_or(stripped).trim();
    if stripped.is_empty() {
        return false;
    }
    let clean: String = stripped.chars().filter(|&c| c != ',' && c != '_').collect();
    clean.parse::<f64>().is_ok()
}

/// Export a declarative table as a GitHub-Flavored Markdown table.
pub fn format_table_as_markdown(columns: &[String], rows: &[Vec<String>]) -> String {
    fn escape_md_cell(raw: &str) -> String {
        raw.replace('|', "\\|").replace('\n', " ")
    }
    let col_count = columns.len().max(1);
    let mut out = String::new();
    out.push('|');
    for c in 0..col_count {
        out.push(' ');
        out.push_str(&escape_md_cell(columns.get(c).map(String::as_str).unwrap_or("")));
        out.push_str(" |");
    }
    out.push('\n');
    out.push('|');
    for _ in 0..col_count {
        out.push_str(" --- |");
    }
    for row in rows {
        out.push('\n');
        out.push('|');
        for c in 0..col_count {
            out.push(' ');
            out.push_str(&escape_md_cell(row.get(c).map(String::as_str).unwrap_or("")));
            out.push_str(" |");
        }
    }
    out
}

/// Export a declarative table as RFC 4180 CSV.
pub fn format_table_as_csv(columns: &[String], rows: &[Vec<String>]) -> String {
    fn escape_csv_cell(raw: &str) -> String {
        if raw.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", raw.replace('"', "\"\""))
        } else {
            raw.to_string()
        }
    }
    let col_count = columns.len().max(1);
    let mut lines: Vec<String> = Vec::with_capacity(rows.len() + 1);
    lines.push(
        (0..col_count)
            .map(|c| escape_csv_cell(columns.get(c).map(String::as_str).unwrap_or("")))
            .collect::<Vec<_>>()
            .join(","),
    );
    for row in rows {
        lines.push(
            (0..col_count)
                .map(|c| escape_csv_cell(row.get(c).map(String::as_str).unwrap_or("")))
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    lines.join("\n")
}

/// Export a declarative KV list as pretty-printed JSON, preserving duplicate keys as arrays.
pub fn format_kv_as_json(items: &[KvEntry]) -> String {
    let mut map = serde_json::Map::new();
    for item in items {
        let val = serde_json::Value::String(item.value.clone());
        match map.get_mut(&item.key) {
            None => {
                map.insert(item.key.clone(), val);
            }
            Some(serde_json::Value::Array(arr)) => arr.push(val),
            Some(existing) => {
                let prev = std::mem::replace(existing, serde_json::Value::Null);
                *existing = serde_json::Value::Array(vec![prev, val]);
            }
        }
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(map)).unwrap_or_else(|_| "{}".into())
}

pub(crate) fn fenced_code_markdown(lang: &str, code: &str) -> String {
    let (mut max_run, mut cur) = (0usize, 0usize);
    for ch in code.chars() {
        if ch == '`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    let fence = "`".repeat((max_run + 1).max(3));
    format!("{fence}{lang}\n{code}\n{fence}")
}

fn render_empty_inset(icon: IconName, message: &'static str, pal: &EditorialPalette) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_3()
        .rounded(px(R_INSET))
        .bg(pal.bg_card)
        .border_1()
        .border_color(pal.border_subtle)
        .text_xs()
        .text_color(pal.text_muted)
        .child(Icon::new(icon).with_size(px(14.0)).text_color(pal.text_muted))
        .child(message)
        .into_any_element()
}

fn render_semantic_cell(text: String, tone: CellSemanticTone, pal: &EditorialPalette) -> AnyElement {
    let (bg, fg, bold) = match tone {
        CellSemanticTone::Normal => return div().min_w_0().w_full().child(text).into_any_element(),
        CellSemanticTone::Green => (pal.green_soft, pal.green, true),
        CellSemanticTone::Amber => (pal.amber_soft, pal.amber, true),
        CellSemanticTone::Red => (pal.red_soft, pal.red, true),
        CellSemanticTone::Muted => (pal.bg_inset, pal.text_muted, false),
    };
    div()
        .px_1p5()
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(bg)
        .text_color(fg)
        .when(bold, |d| d.font_weight(FontWeight::MEDIUM))
        .child(text)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_markdown_inset(
    id_seed: u64,
    id_tag: &'static str,
    markdown: String,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    expanded: bool,
    locale: Locale,
    pal: &EditorialPalette,
) -> AnyElement {
    div()
        .id((id_tag, id_seed))
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .rounded(px(R_INSET))
        .bg(pal.bg_card)
        .border_1()
        .border_color(pal.border_subtle)
        .when(!expanded, |d| d.max_h(px(DEFAULT_MARKDOWN_MAX_HEIGHT_PX)))
        .overflow_y_scrollbar()
        .child(build_safe_markdown_view_with_palette(
            ("plugin-md", id_seed),
            markdown,
            mermaid_cache,
            security_audit,
            pal,
            locale,
            false,
        ))
        .into_any_element()
}

pub(crate) fn render_mermaid_inset(
    id_seed: u64,
    source: &str,
    mermaid_cache: MermaidTextureCache,
    locale: Locale,
    pal: &EditorialPalette,
    window: &Window,
) -> AnyElement {
    let s = crate::i18n::t(locale);
    let scale_factor = window.scale_factor().max(1.0);
    let max_raster_px = (720.0 * scale_factor).round().clamp(360.0, 2048.0) as u32;
    match mermaid_cache.render_or_cached_themed(source, max_raster_px, pal.is_dark) {
        Ok(rendered) => {
            let render_scale = rendered.scale_factor.max(0.5);
            let nat_w = (rendered.width_px as f32 / render_scale).max(1.0);
            let nat_h = (rendered.height_px as f32 / render_scale).max(1.0);
            let fit = (720.0 / nat_w).min(520.0 / nat_h).min(1.0);
            div()
                .id(("plugin-mermaid-scroll", id_seed))
                .w_full()
                .max_w_full()
                .p_2p5()
                .rounded(px(R_INSET))
                .bg(pal.bg_card)
                .border_1()
                .border_color(pal.border_subtle)
                .overflow_x_scrollbar()
                .child(
                    img(rendered.image)
                        .w(px((nat_w * fit).max(120.0)))
                        .h(px((nat_h * fit).max(48.0))),
                )
                .into_any_element()
        }
        Err(err) => div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(R_INSET))
            .bg(pal.red_soft)
            .border_1()
            .border_color(pal.red.alpha(0.32))
            .text_xs()
            .text_color(pal.red)
            .child(
                Icon::new(IconName::CircleAlert)
                    .with_size(px(14.0))
                    .text_color(pal.red),
            )
            .child(div().flex_1().min_w_0().child(crate::i18n::format_placeholders(
                s.mermaid_render_failed,
                &[("err", &err)],
            )))
            .into_any_element(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_table_inset(
    id_seed: u64,
    plugin_id: &str,
    columns: &[String],
    rows: &[Vec<String>],
    on_copied: Option<PluginCopyFn>,
    expanded: bool,
    locale: Locale,
    pal: &EditorialPalette,
) -> AnyElement {
    let ui = ui_text(locale);
    if rows.is_empty() {
        return render_empty_inset(IconName::Table, ui.empty_table, pal);
    }

    let col_count = columns.len().max(1);
    let min_table_w = (col_count as f32) * 116.0;
    let row_count = rows.len();

    let col_is_numeric: Vec<bool> = (0..col_count)
        .map(|c| {
            let mut saw = false;
            for row in rows {
                if let Some(cell) = row.get(c)
                    && !cell.trim().is_empty()
                {
                    saw = true;
                    if !is_numeric_cell(cell) {
                        return false;
                    }
                }
            }
            saw
        })
        .collect();

    let header_row = div()
        .w_full()
        .flex()
        .items_center()
        .bg(pal.bg_inset)
        .border_b_1()
        .border_color(pal.border)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text)
        .font_features(tnum_features())
        .children((0..col_count).map(|c_idx| {
            let raw_col = columns.get(c_idx).map(String::as_str).unwrap_or("");
            let display_col = localize_table_header(plugin_id, raw_col, locale);
            div()
                .flex_1()
                .min_w(px(108.0))
                .px_2p5()
                .py_1p5()
                .flex()
                .items_center()
                .when(col_is_numeric[c_idx], |d| d.justify_end().text_right())
                .when(c_idx + 1 < col_count, |d| {
                    d.border_r_1().border_color(pal.border_subtle)
                })
                .child(div().min_w_0().child(display_col))
        }));

    let click_tip: SharedString = ui.click_to_copy.into();
    let body_rows = rows.iter().enumerate().map(|(r_idx, row)| {
        let row_bg = if r_idx % 2 == 1 { pal.bg_elev } else { pal.bg_card };
        div()
            .w_full()
            .flex()
            .items_stretch()
            .bg(row_bg)
            .when(r_idx + 1 < row_count, |d| {
                d.border_b_1().border_color(pal.border_subtle)
            })
            .text_color(pal.text_secondary)
            .font_features(tnum_features())
            .children((0..col_count).map(|c_idx| {
                let raw_cell = row.get(c_idx).cloned().unwrap_or_default();
                let (display_cell, tone) = localize_table_cell_with_tone(plugin_id, &raw_cell, locale);
                let is_num = is_numeric_cell(&raw_cell);
                let on_copied = on_copied.clone();
                let tip = click_tip.clone();
                let (hover_bg, active_bg) = (pal.bg_hover, pal.bg_active);
                div()
                    .id(SharedString::from(format!(
                        "plugin-tbl-{id_seed}-{r_idx}-{c_idx}"
                    )))
                    .flex_1()
                    .min_w(px(108.0))
                    .px_2p5()
                    .py_1p5()
                    .flex()
                    .items_start()
                    .when(is_num, |d| d.justify_end().text_right())
                    .when(c_idx + 1 < col_count, |d| {
                        d.border_r_1().border_color(pal.border_subtle)
                    })
                    .cursor_pointer()
                    .hover(move |h| h.bg(hover_bg))
                    .active(move |a| a.bg(active_bg))
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, w, cx| copy_text(raw_cell.clone(), &on_copied, w, cx))
                    .child(render_semantic_cell(display_cell, tone, pal))
            }))
    });

    div()
        .id(("plugin-table-scroll", id_seed))
        .w_full()
        .min_w_0()
        .rounded(px(R_INSET))
        .border_1()
        .border_color(pal.border_subtle)
        .bg(pal.bg_card)
        .when(!expanded, |d| d.max_h(px(DEFAULT_DATA_VIEW_MAX_HEIGHT_PX)))
        .overflow_scrollbar()
        .child(
            div()
                .min_w(px(min_table_w))
                .w_full()
                .flex()
                .flex_col()
                .text_xs()
                .child(header_row)
                .children(body_rows),
        )
        .into_any_element()
}

pub(crate) fn render_kv_inset(
    id_seed: u64,
    items: &[KvEntry],
    on_copied: Option<PluginCopyFn>,
    expanded: bool,
    locale: Locale,
    pal: &EditorialPalette,
    cx: &App,
) -> AnyElement {
    let ui = ui_text(locale);
    if items.is_empty() {
        return render_empty_inset(IconName::List, ui.empty_kv, pal);
    }

    let mono_font = cx.theme().mono_font_family.clone();
    let click_tip: SharedString = ui.click_to_copy.into();

    div()
        .id(("plugin-kv-scroll", id_seed))
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(R_INSET))
        .border_1()
        .border_color(pal.border_subtle)
        .bg(pal.bg_card)
        .text_xs()
        .when(!expanded, |d| d.max_h(px(DEFAULT_DATA_VIEW_MAX_HEIGHT_PX)))
        .overflow_y_scrollbar()
        .children(items.iter().enumerate().map(|(idx, item)| {
            let on_copied = on_copied.clone();
            let copy_val = item.value.clone();
            let tip = click_tip.clone();
            let (hover_bg, active_bg) = (pal.bg_hover, pal.bg_active);
            div()
                .id(SharedString::from(format!("plugin-kv-{id_seed}-{idx}")))
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .justify_between()
                .gap_3()
                .px_2p5()
                .py_1p5()
                .when(idx > 0, |d| d.border_t_1().border_color(pal.border_subtle))
                .hover(move |s| s.bg(hover_bg))
                .active(move |a| a.bg(active_bg))
                .cursor_pointer()
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, w, cx| copy_text(copy_val.clone(), &on_copied, w, cx))
                .child(
                    div()
                        .w(px(148.0))
                        .flex_shrink_0()
                        .min_w_0()
                        .font_family(mono_font.clone())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(item.key.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_features(tnum_features())
                        .text_color(pal.text)
                        .child(item.value.clone()),
                )
                .child(
                    div().flex_shrink_0().pt(px(2.0)).child(
                        Icon::new(IconName::Copy)
                            .with_size(px(12.0))
                            .text_color(pal.text_muted),
                    ),
                )
        }))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_code_inset(
    id_seed: u64,
    lang: &str,
    code: &str,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    expanded: bool,
    locale: Locale,
    pal: &EditorialPalette,
    cx: &App,
) -> AnyElement {
    let mono_font = cx.theme().mono_font_family.clone();
    let display_lang = if lang.trim().is_empty() {
        "text"
    } else {
        lang.trim()
    };
    let fenced = fenced_code_markdown(display_lang, code);

    div()
        .id(("plugin-code-scroll", id_seed))
        .w_full()
        .min_w_0()
        .rounded(px(R_INSET))
        .border_1()
        .border_color(pal.border_subtle)
        .bg(pal.bg_inset)
        .font_family(mono_font)
        .text_xs()
        .text_color(pal.text)
        .when(!expanded, |d| d.max_h(px(DEFAULT_DATA_VIEW_MAX_HEIGHT_PX)))
        .overflow_y_scrollbar()
        .child(build_safe_markdown_view_with_palette(
            ("plugin-code-view", id_seed),
            fenced,
            mermaid_cache,
            security_audit,
            pal,
            locale,
            true,
        ))
        .into_any_element()
}

#[derive(IntoElement)]
pub(crate) struct DeclarativeViewElement {
    pub id_seed: u64,
    pub plugin_id: String,
    pub view: DeclarativeView,
    pub mermaid_cache: MermaidTextureCache,
    pub security_audit: MarkdownSecurityAudit,
    pub on_copied: Option<PluginCopyFn>,
    pub view_state: PluginViewState,
    pub locale: Locale,
}

impl RenderOnce for DeclarativeViewElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let id_seed = self.id_seed;
        let locale = self.locale;
        let ui = ui_text(locale);

        match self.view {
            DeclarativeView::Markdown { markdown } => render_markdown_inset(
                id_seed,
                "plugin-md-scroll",
                markdown,
                self.mermaid_cache,
                self.security_audit,
                self.view_state.expanded,
                locale,
                &pal,
            ),
            DeclarativeView::Mermaid { source } => {
                render_mermaid_inset(id_seed, &source, self.mermaid_cache, locale, &pal, window)
            }
            DeclarativeView::Diff {
                before,
                after,
                before_label,
                after_label,
            } => {
                let diff = compute_inline_word_diff(&before, &after);
                render_inline_word_diff_lines_localized(
                    id_seed,
                    &diff,
                    before_label.as_deref(),
                    after_label.as_deref(),
                    locale,
                    self.view_state.expanded,
                    cx,
                )
            }
            DeclarativeView::Table { columns, rows } => render_table_inset(
                id_seed,
                &self.plugin_id,
                &columns,
                &rows,
                self.on_copied,
                self.view_state.expanded,
                locale,
                &pal,
            ),
            DeclarativeView::Kv { items } => render_kv_inset(
                id_seed,
                &items,
                self.on_copied,
                self.view_state.expanded,
                locale,
                &pal,
                cx,
            ),
            DeclarativeView::Code { lang, code } => {
                let display_lang = if lang.trim().is_empty() {
                    "text".to_string()
                } else {
                    lang.trim().to_string()
                };
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(display_lang.clone()),
                            )
                            .child(copy_btn(
                                ("plugin-standalone-code-copy", id_seed),
                                ui.copy,
                                code.clone(),
                                self.on_copied,
                            )),
                    )
                    .child(render_code_inset(
                        id_seed,
                        &display_lang,
                        &code,
                        self.mermaid_cache,
                        self.security_audit,
                        self.view_state.expanded,
                        locale,
                        &pal,
                        cx,
                    ))
                    .into_any_element()
            }
        }
    }
}
