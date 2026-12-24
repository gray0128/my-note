use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px, relative,
};

use crate::i18n::{format_count, t};
use crate::prefs::Locale;
use crate::theme::{EditorialPalette, tnum_features};

use super::{
    FrontmatterField, FrontmatterValue, ParsedFrontmatter, SUMMARY_VALUE_MAX_CHARS, compute_key_column_width,
    summarize_frontmatter, truncate_summary_chars,
};

/// Render an editorial recessed YAML frontmatter metadata panel.
///
/// Uses equal-sided 1px hairline borders (zero left accent stripes), tabular monospace numerals,
/// semantic chips for booleans/lists/cron strings, and optional click-to-toggle header behavior
/// that stops mouse-down/click propagation so toggling never focuses the block editor.
#[allow(clippy::too_many_arguments)]
pub fn render_frontmatter_panel(
    id: impl Into<ElementId>,
    fm: &ParsedFrontmatter,
    expanded: bool,
    pal: &EditorialPalette,
    locale: Locale,
    debug_selector: Option<String>,
    on_toggle: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let mono = cx.theme().mono_font_family.clone();
    let s = t(locale);
    let summary = summarize_frontmatter(fm);
    let title_text = summary
        .primary_title
        .clone()
        .unwrap_or_else(|| s.block_frontmatter_title.to_string());
    let has_custom_title = summary.primary_title.is_some();
    let count_label = format_count(s.block_frontmatter_fields_count, fm.fields.len());
    let tip = SharedString::from(s.block_frontmatter_toggle_tooltip);
    let interactive = on_toggle.is_some();
    let hover_bg = pal.bg_hover.opacity(0.65);
    let active_bg = pal.bg_active.opacity(0.8);

    let mut header = div()
        .id(id)
        .w_full()
        .min_h(px(32.0))
        .px(px(10.0))
        .py(px(5.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .when_some(debug_selector, |el, dbg| el.debug_selector(move || dbg.clone()))
        .when(interactive, |el| {
            el.cursor_pointer()
                .hover(move |h| h.bg(hover_bg))
                .active(move |a| a.bg(active_bg))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
        })
        .when_some(on_toggle, |el, cb| {
            el.on_click(move |_, window, cx| {
                cx.stop_propagation();
                cb(window, cx);
            })
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .when(interactive, |row| {
                    row.child(
                        div()
                            .w(px(14.0))
                            .h(px(14.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .with_size(px(12.5))
                                .text_color(pal.text_muted),
                            ),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(12.0))
                        .font_weight(if has_custom_title {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if has_custom_title {
                            pal.text
                        } else {
                            pal.text_secondary
                        })
                        .when(has_custom_title, |el| el.font_family(mono.clone()))
                        .child(title_text),
                )
                .when(!expanded, |row| {
                    row.children(
                        summary
                            .highlights
                            .into_iter()
                            .map(|field| render_summary_pill(field, &mono, pal)),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(pal.text_muted)
                .font_features(tnum_features())
                .whitespace_nowrap()
                .child(count_label),
        );

    if !expanded {
        header = header.rounded(px(8.0));
    }

    let key_col_w = compute_key_column_width(fm);

    div()
        .w_full()
        .min_w_0()
        .mb(px(10.0))
        .rounded(px(8.0))
        .bg(pal.bg_elev)
        .border_1()
        .border_color(pal.border_subtle)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header)
        .when(expanded, |card| {
            card.child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .px(px(10.0))
                    .py(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .children(
                        fm.fields
                            .iter()
                            .map(|field| render_expanded_row(field, key_col_w, &mono, pal)),
                    ),
            )
        })
        .into_any_element()
}

fn render_summary_pill(field: &FrontmatterField, mono: &SharedString, pal: &EditorialPalette) -> AnyElement {
    match &field.value {
        FrontmatterValue::Bool(true) => div()
            .flex_shrink_0()
            .px(px(6.0))
            .py(px(1.0))
            .rounded(px(999.0))
            .bg(pal.green_soft)
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(div().w(px(5.0)).h(px(5.0)).rounded(px(999.0)).bg(pal.green))
            .child(
                div()
                    .font_family(mono.clone())
                    .text_size(px(10.5))
                    .text_color(pal.green)
                    .font_features(tnum_features())
                    .whitespace_nowrap()
                    .child(format!("{}: true", field.key)),
            )
            .into_any_element(),
        FrontmatterValue::Bool(false) => div()
            .flex_shrink_0()
            .px(px(6.0))
            .py(px(1.0))
            .rounded(px(999.0))
            .bg(pal.bg_inset)
            .border_1()
            .border_color(pal.border_subtle)
            .font_family(mono.clone())
            .text_size(px(10.5))
            .text_color(pal.text_muted)
            .font_features(tnum_features())
            .whitespace_nowrap()
            .child(format!("{}: false", field.key))
            .into_any_element(),
        FrontmatterValue::Code(_) | FrontmatterValue::Number(_) => {
            let val = truncate_summary_chars(&field.value.display_plain(), SUMMARY_VALUE_MAX_CHARS);
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(5.0))
                .bg(pal.bg_inset)
                .border_1()
                .border_color(pal.border_subtle)
                .font_family(mono.clone())
                .text_size(px(10.5))
                .text_color(pal.text_secondary)
                .font_features(tnum_features())
                .whitespace_nowrap()
                .child(val)
                .into_any_element()
        }
        other => {
            let val = truncate_summary_chars(&other.display_plain(), SUMMARY_VALUE_MAX_CHARS);
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(5.0))
                .bg(pal.bg_inset)
                .border_1()
                .border_color(pal.border_subtle)
                .text_size(px(11.0))
                .text_color(pal.text_secondary)
                .whitespace_nowrap()
                .child(val)
                .into_any_element()
        }
    }
}

fn render_expanded_row(
    field: &FrontmatterField,
    key_col_w: f32,
    mono: &SharedString,
    pal: &EditorialPalette,
) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_start()
        .gap(px(8.0))
        .child(
            div()
                .w(px(key_col_w))
                .flex_shrink_0()
                .pt(px(1.0))
                .font_family(mono.clone())
                .text_size(px(11.5))
                .text_color(pal.text_muted)
                .font_features(tnum_features())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(field.key.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(render_field_value(&field.value, mono, pal)),
        )
        .into_any_element()
}

fn render_field_value(value: &FrontmatterValue, mono: &SharedString, pal: &EditorialPalette) -> AnyElement {
    match value {
        FrontmatterValue::Bool(true) => div()
            .flex()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.5))
                    .px(px(6.5))
                    .py(px(0.5))
                    .rounded(px(999.0))
                    .bg(pal.green_soft)
                    .child(div().w(px(5.0)).h(px(5.0)).rounded(px(999.0)).bg(pal.green))
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.green)
                            .font_features(tnum_features())
                            .child("true"),
                    ),
            )
            .into_any_element(),
        FrontmatterValue::Bool(false) => div()
            .flex()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(px(6.5))
                    .py(px(0.5))
                    .rounded(px(999.0))
                    .bg(pal.bg_inset)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .font_family(mono.clone())
                    .text_size(px(11.5))
                    .text_color(pal.text_muted)
                    .font_features(tnum_features())
                    .child("false"),
            )
            .into_any_element(),
        FrontmatterValue::Number(num) => div()
            .font_family(mono.clone())
            .text_size(px(12.0))
            .line_height(relative(1.45))
            .text_color(pal.text)
            .font_features(tnum_features())
            .child(num.clone())
            .into_any_element(),
        FrontmatterValue::Code(code) => {
            if code.contains(' ') {
                div()
                    .flex()
                    .child(
                        div()
                            .flex()
                            .px(px(5.5))
                            .py(px(0.5))
                            .rounded(px(4.0))
                            .bg(pal.bg_inset)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .font_family(mono.clone())
                            .text_size(px(12.0))
                            .line_height(relative(1.35))
                            .text_color(pal.text)
                            .font_features(tnum_features())
                            .child(code.clone()),
                    )
                    .into_any_element()
            } else {
                div()
                    .font_family(mono.clone())
                    .text_size(px(12.0))
                    .line_height(relative(1.45))
                    .text_color(pal.text)
                    .font_features(tnum_features())
                    .child(code.clone())
                    .into_any_element()
            }
        }
        FrontmatterValue::List(items) => div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(4.0))
            .children(items.iter().map(|item| {
                div()
                    .px(px(6.0))
                    .py(px(0.5))
                    .rounded(px(4.0))
                    .bg(pal.bg_inset)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .text_size(px(11.5))
                    .text_color(pal.text_secondary)
                    .child(item.clone())
            }))
            .into_any_element(),
        FrontmatterValue::Text(text) => div()
            .text_size(px(12.5))
            .line_height(relative(1.45))
            .text_color(pal.text)
            .child(text.clone())
            .into_any_element(),
        FrontmatterValue::Empty => div()
            .text_size(px(12.0))
            .text_color(pal.text_muted)
            .child("—")
            .into_any_element(),
    }
}
