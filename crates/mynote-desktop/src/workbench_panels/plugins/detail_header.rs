//! Plugin detail header card and Usage Guide card.

use gpui_kit::relative;

use super::*;
use crate::i18n::CopyStrings;
use crate::typography::{
    GAP_GROUP_PX, GAP_ITEM_PX, GAP_PAIR_PX, LH_HEADING, LH_UI, SIZE_BODY, SIZE_CAPTION, SIZE_UI,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_plugin_header_card(
    id_seed: u64,
    item: &PluginCatalogItem,
    state: &PluginManagerState,
    actions: &PluginManagerActions,
    display_name: &str,
    display_desc: Option<&str>,
    pal: &EditorialPalette,
    mono_font: &SharedString,
    s: &CopyStrings,
    is_zh: bool,
) -> AnyElement {
    let pid = item.summary.id.clone();
    let (runtime_badge, is_vault_safe) = runtime_badge_label(&item.summary, s);
    let mem_note = item
        .summary
        .memory_limit_bytes
        .map(|b| {
            if is_zh {
                format!(" · 内存上限 {}", format_bytes(b as u64))
            } else {
                format!(" · Memory cap {}", format_bytes(b as u64))
            }
        })
        .unwrap_or_default();
    let slots_line = if is_zh {
        let joined = item
            .summary
            .slots
            .iter()
            .map(|sl| slot_label_for(*sl, true))
            .collect::<Vec<_>>()
            .join("、");
        format!("能力槽位：{joined}{mem_note}")
    } else {
        let joined = item
            .summary
            .slots
            .iter()
            .map(|sl| sl.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        format!("Slots: {joined}{mem_note}")
    };
    let scopes_line = (!item.summary.scopes.is_empty()).then(|| {
        let joined = item.summary.scopes.join(", ");
        if is_zh {
            format!("权限：{joined}")
        } else {
            format!("Scopes: {joined}")
        }
    });
    let reactor_line = state.reactor_stats.get(&pid).map(|st| {
        let err_suffix = st
            .last_error_message
            .as_deref()
            .map(|m| {
                if is_zh {
                    format!(" · 最近异常：{m}")
                } else {
                    format!(" · Last error: {m}")
                }
            })
            .unwrap_or_default();
        if is_zh {
            format!(
                "后台触发：{} 次（限流 {} 次）{}",
                st.invocations, st.rate_limited, err_suffix
            )
        } else {
            format!(
                "Background runs: {} ({} rate-limited){}",
                st.invocations, st.rate_limited, err_suffix
            )
        }
    });

    let deduped_actions = deduplicated_plugin_actions(&item.actions);
    let actions_block = (!deduped_actions.is_empty()).then(|| {
        let mut act_row = div().w_full().flex().flex_wrap().gap_1p5();
        for (a_idx, act) in deduped_actions.iter().enumerate() {
            let exec_cb = actions.on_execute_action.clone();
            let act_pid = pid.clone();
            let slot = act.slot;
            let act_id = act.action_id.clone();
            let meta = localized_plugin_action_meta(
                &pid,
                slot,
                &act_id,
                &act.title,
                &act.languages,
                display_desc,
                is_zh,
            );
            act_row = act_row.child(
                UiButton::new(SharedString::from(format!("pm-act-{id_seed}-{a_idx}")))
                    .secondary()
                    .compact()
                    .label(format!("[{}] {}", meta.slot_label, meta.title))
                    .tooltip(meta.description)
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = exec_cb {
                            cb(act_pid.clone(), slot, act_id.clone(), window, cx);
                        }
                    }),
            );
        }
        div()
            .w_full()
            .pt(px(GAP_GROUP_PX))
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(SIZE_UI))
                    .line_height(relative(LH_HEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_secondary)
                    .child(if is_zh { "可执行动作" } else { "Actions" }),
            )
            .child(act_row)
    });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1p5()
        .p_3()
        .rounded(px(R_INSET))
        .bg(pal.bg_card)
        .border_1()
        .border_color(pal.border)
        .shadow(shadow_card_rest(pal))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .text_size(px(SIZE_BODY))
                        .line_height(relative(LH_HEADING))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(display_name.to_string()),
                )
                .child(
                    compact_badge(pal.bg_inset, pal.text_muted, 5.0)
                        .font_family(mono_font.clone())
                        .child(item.summary.id.clone()),
                )
                .child(
                    div()
                        .text_size(px(SIZE_CAPTION))
                        .text_color(pal.text_muted)
                        .font_features(tnum_features())
                        .child(format!("v{}", item.summary.version)),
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
                        5.0,
                    )
                    .child(runtime_badge),
                ),
        )
        .when_some(display_desc.map(ToString::to_string), |d, desc| {
            d.child(
                div()
                    .text_size(px(SIZE_CAPTION))
                    .line_height(relative(LH_UI))
                    .text_color(pal.text_secondary)
                    .child(desc),
            )
        })
        .child(
            div()
                .text_size(px(SIZE_CAPTION))
                .line_height(relative(LH_UI))
                .text_color(pal.text_muted)
                .font_features(tnum_features())
                .child(slots_line),
        )
        .when_some(scopes_line, |d, line| {
            d.child(
                div()
                    .text_size(px(SIZE_CAPTION))
                    .line_height(relative(LH_UI))
                    .text_color(pal.text_muted)
                    .child(line),
            )
        })
        .when_some(reactor_line, |d, line| {
            d.child(
                div()
                    .text_size(px(SIZE_CAPTION))
                    .line_height(relative(LH_UI))
                    .text_color(pal.text_muted)
                    .font_features(tnum_features())
                    .child(line),
            )
        })
        .when_some(actions_block, |d, blk| d.child(blk))
        .into_any_element()
}

pub(super) fn render_usage_guide_card(
    bi_guide: &[(&'static str, &'static str)],
    pal: &EditorialPalette,
    is_zh: bool,
) -> AnyElement {
    let mut guide_box = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(GAP_ITEM_PX))
        .p_3()
        .rounded(px(R_INSET))
        .bg(pal.bg_card)
        .border_1()
        .border_color(pal.border)
        .shadow(shadow_card_rest(pal))
        .child(
            div()
                .text_size(px(SIZE_UI))
                .line_height(relative(LH_HEADING))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_secondary)
                .child(if is_zh { "使用说明" } else { "Usage Guide" }),
        );
    for (g_title, g_body) in bi_guide {
        guide_box = guide_box.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(GAP_PAIR_PX))
                .child(
                    div()
                        .text_size(px(SIZE_UI))
                        .line_height(relative(LH_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .child(*g_title),
                )
                .child(
                    div()
                        .text_size(px(SIZE_CAPTION))
                        .line_height(relative(LH_UI))
                        .text_color(pal.text_muted)
                        .child(*g_body),
                ),
        );
    }
    guide_box.into_any_element()
}
