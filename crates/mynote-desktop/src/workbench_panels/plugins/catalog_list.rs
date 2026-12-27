//! Modal top chrome (header, plugins dir bar, diagnostics, filter) and calm flat editorial sidebar list.
//! Uses hairline borders + subtle accent_soft selection state with zero card shadows or border-left stripes.

use gpui_kit::relative;

use super::*;
use crate::i18n::CopyStrings;
use crate::typography::{LH_HEADING, LH_UI, SIZE_BODY, SIZE_MICRO, SIZE_UI};

pub(super) fn render_panel_chrome(
    id_seed: u64,
    state: &PluginManagerState,
    actions: &PluginManagerActions,
    pal: &EditorialPalette,
    mono_font: &SharedString,
    s: &CopyStrings,
) -> AnyElement {
    let mut header_actions = div().flex().items_center().gap_1p5();
    if let Some(refresh_cb) = actions.on_refresh_catalog.clone() {
        header_actions = header_actions.child(
            UiButton::new(("pm-refresh", id_seed))
                .ghost()
                .compact()
                .icon(IconName::RefreshCw)
                .tooltip(s.plugins_refresh)
                .on_click(move |_, window, cx| refresh_cb(window, cx)),
        );
    }
    if let Some(close_cb) = actions.on_close.clone() {
        header_actions = header_actions.child(ui_close_button(
            ("pm-close", id_seed),
            s.common_close,
            move |_, window, cx| close_cb(window, cx),
        ));
    }

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(px(SIZE_BODY))
                        .line_height(relative(LH_HEADING))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(s.plugins_panel_title),
                )
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(5.0))
                        .bg(pal.bg_inset)
                        .text_xs()
                        .text_color(pal.text_muted)
                        .font_features(tnum_features())
                        .child(format_count(s.plugins_found_chip, state.catalog.len())),
                ),
        )
        .child(header_actions);

    let dir_row = state.plugins_dir.clone().map(|dir| {
        let copy_cb = actions.on_copy_dir.clone();
        let dir_copy = dir.clone();
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2p5()
            .py_1()
            .rounded(px(8.0))
            .bg(pal.bg_inset)
            .border_1()
            .border_color(pal.border_subtle)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_family(mono_font.clone())
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .child(dir),
            )
            .child(
                UiButton::new(("pm-copy-dir", id_seed))
                    .secondary()
                    .compact()
                    .icon(IconName::Copy)
                    .label(s.plugins_copy_dir)
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(dir_copy.clone()));
                        if let Some(ref cb) = copy_cb {
                            cb(dir_copy.clone(), window, cx);
                        }
                    }),
            )
    });

    let errors_banner = (!state.errors.is_empty()).then(|| {
        let mut err_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2p5()
            .rounded(px(8.0))
            .bg(pal.amber_soft)
            .border_1()
            .border_color(pal.vault_border)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.amber)
                    .child(format_count(s.plugins_diag_heading, state.errors.len())),
            );
        for diag in state.errors.iter().take(4) {
            let who = diag.plugin_id.as_deref().unwrap_or(diag.manifest_path.as_str());
            err_col = err_col.child(
                div()
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .child(format!("· {who}: {}", diag.message)),
            );
        }
        err_col
    });

    let search_row = actions
        .search_input
        .as_ref()
        .map(|inp| Input::new(inp).small().cleanable(true));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(header)
        .when_some(dir_row, |d, r| d.child(r))
        .when_some(errors_banner, |d, e| d.child(e))
        .when_some(search_row, |d, s| d.child(s))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_catalog_list(
    id_seed: u64,
    state: &PluginManagerState,
    actions: &PluginManagerActions,
    pal: &EditorialPalette,
    mono_font: &SharedString,
    s: &CopyStrings,
    is_zh: bool,
) -> AnyElement {
    let query_lower = state.search_query.trim().to_ascii_lowercase();
    let filtered_catalog: Vec<&PluginCatalogItem> = state
        .catalog
        .iter()
        .filter(|c| {
            if query_lower.is_empty() {
                return true;
            }
            let (loc_name, loc_desc) = localized_plugin_title_and_desc(
                &c.summary.id,
                &c.summary.name,
                c.summary.description.as_deref(),
                is_zh,
            );
            c.summary.id.to_ascii_lowercase().contains(&query_lower)
                || c.summary.name.to_ascii_lowercase().contains(&query_lower)
                || c.summary
                    .description
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains(&query_lower)
                || loc_name.to_lowercase().contains(&query_lower)
                || loc_desc
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&query_lower)
        })
        .collect();

    let mut catalog_col = div()
        .id(("pm-catalog-scroll", id_seed))
        .w(px(256.0))
        .flex_shrink_0()
        .h_full()
        .flex()
        .flex_col()
        .gap_1()
        .pr_3()
        .pb_3()
        .border_r_1()
        .border_color(pal.border_subtle)
        .overflow_y_scrollbar();

    if filtered_catalog.is_empty() {
        return catalog_col
            .child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.plugins_empty_title))
                        .description(EmptyDescription::new().child(s.plugins_empty_desc)),
                ),
            )
            .into_any_element();
    }

    for (idx, item) in filtered_catalog.iter().enumerate() {
        let selected = state.selected_plugin_id.as_deref() == Some(item.summary.id.as_str());
        let select_cb = actions.on_select_plugin.clone();
        let pid = item.summary.id.clone();
        let (display_name, _) = localized_plugin_title_and_desc(
            &item.summary.id,
            &item.summary.name,
            item.summary.description.as_deref(),
            is_zh,
        );
        let (runtime_label, is_vault_safe) = runtime_badge_label(&item.summary, s);
        let row_bg = if selected {
            pal.accent_soft
        } else {
            transparent_black()
        };
        let row_hover_bg = if selected {
            pal.accent_soft_hover
        } else {
            pal.bg_hover
        };
        let row_active_bg = if selected {
            pal.accent_soft_active
        } else {
            pal.bg_active
        };
        let row_border = if selected {
            pal.border_focus
        } else {
            pal.border_subtle
        };

        catalog_col = catalog_col.child(
            div()
                .id(SharedString::from(format!("pm-item-{id_seed}-{idx}")))
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .px_2p5()
                .py_2()
                .rounded(px(8.0))
                .bg(row_bg)
                .border_1()
                .border_color(row_border)
                .cursor_pointer()
                .hover(move |st| st.bg(row_hover_bg))
                .active(move |st| st.bg(row_active_bg))
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = select_cb {
                        cb(pid.clone(), window, cx);
                    }
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(SIZE_UI))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if selected { pal.accent } else { pal.text })
                                .child(display_name),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(SIZE_MICRO))
                                .text_color(pal.text_muted)
                                .font_features(tnum_features())
                                .child(format!("v{}", item.summary.version)),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .text_xs()
                        .child(
                            div()
                                .min_w_0()
                                .flex_shrink_0()
                                .max_w(px(92.0))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .font_family(mono_font.clone())
                                .text_color(pal.text_muted)
                                .child(item.summary.id.clone()),
                        )
                        .child(
                            compact_badge(
                                if is_vault_safe {
                                    pal.amber_soft
                                } else {
                                    pal.bg_inset
                                },
                                if is_vault_safe {
                                    pal.amber
                                } else {
                                    pal.text_secondary
                                },
                                4.0,
                            )
                            .min_w_0()
                            .flex_shrink(1.0)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(runtime_label),
                        ),
                ),
        );
    }

    catalog_col.into_any_element()
}

pub(super) fn render_option_label_row(
    label: &str,
    required: bool,
    unit: Option<&'static str>,
    format_cue: Option<&'static str>,
    pal: &EditorialPalette,
    is_zh: bool,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .text_size(px(SIZE_UI))
                        .line_height(relative(LH_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .child(label.to_string()),
                )
                .when(required, |d| {
                    d.child(
                        compact_badge(pal.amber_soft, pal.amber, 4.0)
                            .font_weight(FontWeight::MEDIUM)
                            .child(if is_zh { "必填" } else { "Required" }),
                    )
                }),
        )
        .when(unit.is_some() || format_cue.is_some(), |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when_some(format_cue, |r, cue| {
                        r.child(compact_badge(pal.bg_inset, pal.text_muted, 4.0).child(cue))
                    })
                    .when_some(unit, |r, u| {
                        r.child(
                            compact_badge(pal.bg_inset, pal.text_secondary, 4.0)
                                .font_features(tnum_features())
                                .child(u),
                        )
                    }),
            )
        })
        .into_any_element()
}
