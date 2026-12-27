//! Progressive-disclosure Options & Secrets form for the Plugin Manager detail pane.
//! Renders Basic options above the fold, collapses Advanced options behind a disclosure row
//! with customized count badge, provides semantic Segmented / Presets / Multiline controls,
//! and validates Number fields before invoking `on_save_options`.

use gpui_kit::component::Icon;
use gpui_kit::relative;

use super::catalog_list::render_option_label_row;
use super::*;
use crate::i18n::CopyStrings;
use crate::plugin_catalog::{
    OptionControlKind, OptionEnumChoice, OptionTier, OptionUiMeta, is_plugin_option_customized,
    option_ui_meta,
};
use crate::typography::{GAP_GROUP_PX, GAP_ITEM_PX, GAP_PAIR_PX, LH_HEADING, LH_UI, SIZE_CAPTION, SIZE_UI};

struct FormCtx<'a> {
    id_seed: u64,
    pid: &'a str,
    item: &'a PluginCatalogItem,
    state: &'a PluginManagerState,
    actions: &'a PluginManagerActions,
    pal: &'a EditorialPalette,
    mono_font: &'a SharedString,
    s: &'a CopyStrings,
    is_zh: bool,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_options_section(
    id_seed: u64,
    item: &PluginCatalogItem,
    state: &PluginManagerState,
    actions: &PluginManagerActions,
    pal: &EditorialPalette,
    mono_font: &SharedString,
    s: &CopyStrings,
    is_zh: bool,
    cx: &App,
) -> AnyElement {
    let ctx = FormCtx {
        id_seed,
        pid: &item.summary.id,
        item,
        state,
        actions,
        pal,
        mono_font,
        s,
        is_zh,
    };
    let mut opts_section = div()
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
                .child(s.plugins_section_options),
        );

    if item.options.is_empty() {
        return opts_section
            .child(
                div()
                    .text_size(px(SIZE_CAPTION))
                    .line_height(relative(LH_UI))
                    .text_color(pal.text_muted)
                    .child(s.plugins_options_empty),
            )
            .into_any_element();
    }

    let (mut basic_opts, mut adv_opts) = (Vec::new(), Vec::new());
    for (o_idx, opt) in item.options.iter().enumerate() {
        let meta = option_ui_meta(ctx.pid, &opt.key);
        match meta.tier {
            OptionTier::Basic => basic_opts.push((o_idx, opt, meta)),
            OptionTier::Advanced => adv_opts.push((o_idx, opt, meta)),
        }
    }

    opts_section = append_grouped_option_rows(opts_section, &basic_opts, &ctx, cx);
    if !adv_opts.is_empty() {
        opts_section = append_advanced_disclosure(opts_section, &adv_opts, &ctx, cx);
    }
    if let Some(save_cb) = actions.on_save_options.clone() {
        opts_section = opts_section.child(render_save_footer(&ctx, save_cb));
    }
    opts_section.into_any_element()
}

fn append_advanced_disclosure(
    mut opts_section: gpui_kit::Div,
    adv_opts: &[(usize, &PluginOptionSpec, OptionUiMeta)],
    ctx: &FormCtx<'_>,
    cx: &App,
) -> gpui_kit::Div {
    let pal = ctx.pal;
    let is_expanded = ctx.state.is_advanced_expanded(ctx.pid);
    let customized_adv_count = adv_opts
        .iter()
        .filter(|(_, opt, _)| {
            let live = current_live_option_value(opt, ctx.state, ctx.item, ctx.actions, cx);
            is_plugin_option_customized(opt, live.as_ref())
        })
        .count();

    let toggle_state = ctx.state.advanced_expanded.clone();
    let toggle_pid = ctx.pid.to_string();
    let toggle_label = if ctx.is_zh {
        format!("高级选项（{}）", adv_opts.len())
    } else {
        format!("Advanced options ({})", adv_opts.len())
    };
    let custom_badge = (customized_adv_count > 0).then(|| {
        if ctx.is_zh {
            format!("{customized_adv_count} 项已自定义")
        } else {
            format!("{customized_adv_count} customized")
        }
    });
    let (hover_bg, active_bg) = (pal.bg_hover, pal.bg_active);

    opts_section = opts_section.child(
        div()
            .id(SharedString::from(format!(
                "pm-adv-toggle-{}-{}",
                ctx.id_seed, ctx.pid
            )))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .rounded(px(8.0))
            .bg(pal.bg_inset)
            .border_1()
            .border_color(pal.border_subtle)
            .cursor_pointer()
            .hover(move |st| st.bg(hover_bg))
            .active(move |st| st.bg(active_bg))
            .on_click(move |_, window, _| {
                let mut set = toggle_state.borrow_mut();
                if !set.remove(&toggle_pid) {
                    set.insert(toggle_pid.clone());
                }
                window.refresh();
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        Icon::new(if is_expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .with_size(px(13.0))
                        .text_color(pal.text_secondary),
                    )
                    .child(
                        div()
                            .text_size(px(SIZE_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .font_features(tnum_features())
                            .child(toggle_label),
                    ),
            )
            .when_some(custom_badge, |d, badge| {
                d.child(
                    compact_badge(pal.accent_soft, pal.accent, 999.0)
                        .font_weight(FontWeight::MEDIUM)
                        .font_features(tnum_features())
                        .child(badge),
                )
            }),
    );

    if is_expanded {
        let adv_box = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(GAP_ITEM_PX))
            .p_2p5()
            .rounded(px(8.0))
            .bg(pal.bg_elev)
            .border_1()
            .border_color(pal.border_subtle);
        opts_section = opts_section.child(append_grouped_option_rows(adv_box, adv_opts, ctx, cx));
    }
    opts_section
}

fn append_grouped_option_rows(
    mut container: gpui_kit::Div,
    rows: &[(usize, &PluginOptionSpec, OptionUiMeta)],
    ctx: &FormCtx<'_>,
    cx: &App,
) -> gpui_kit::Div {
    let mut prev_section: Option<&'static str> = None;
    for &(o_idx, opt, meta) in rows {
        let sec = meta.section(ctx.is_zh);
        if let Some(sec_label) = sec
            && prev_section != Some(sec_label)
        {
            let has_prev = prev_section.is_some();
            container = container.child(
                div()
                    .w_full()
                    .when(has_prev, |d| d.pt(px(GAP_GROUP_PX)))
                    .text_size(px(SIZE_CAPTION))
                    .line_height(relative(LH_HEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ctx.pal.text_muted)
                    .child(sec_label),
            );
        }
        prev_section = sec;
        container = container.child(render_single_option_row(o_idx, opt, meta, ctx, cx));
    }
    container
}

fn render_single_option_row(
    o_idx: usize,
    opt: &PluginOptionSpec,
    meta: OptionUiMeta,
    ctx: &FormCtx<'_>,
    cx: &App,
) -> AnyElement {
    let (opt_label, opt_desc, _) = localized_plugin_option_meta(ctx.pid, opt, ctx.is_zh);
    let live_val = current_live_option_value(opt, ctx.state, ctx.item, ctx.actions, cx);
    let pal = ctx.pal;

    match opt.kind {
        PluginOptionKind::Boolean => {
            let checked = live_val.as_ref().and_then(|v| v.as_bool()).unwrap_or(false);
            let toggle_cb = ctx.actions.on_toggle_bool_option.clone();
            let (t_pid, t_key) = (ctx.pid.to_string(), opt.key.clone());
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(GAP_PAIR_PX))
                        .child(render_option_label_row(
                            &opt_label,
                            opt.required,
                            None,
                            None,
                            pal,
                            ctx.is_zh,
                        ))
                        .when_some(opt_desc, |d, desc| {
                            d.child(
                                div()
                                    .text_size(px(SIZE_CAPTION))
                                    .line_height(relative(LH_UI))
                                    .text_color(pal.text_muted)
                                    .child(desc),
                            )
                        }),
                )
                .child(
                    div().flex_shrink_0().child(
                        Switch::new(SharedString::from(format!("pm-opt-bool-{}-{o_idx}", ctx.id_seed)))
                            .small()
                            .checked(checked)
                            .on_change(move |val, window, cx| {
                                if let Some(ref cb) = toggle_cb {
                                    cb(t_pid.clone(), t_key.clone(), *val, window, cx);
                                }
                            }),
                    ),
                )
                .into_any_element()
        }
        PluginOptionKind::Secret => {
            let is_configured = ctx.item.configured_secrets.iter().any(|k| k == &opt.key);
            let unset_cb = ctx.actions.on_unset_secret.clone();
            let (u_pid, u_key) = (ctx.pid.to_string(), opt.key.clone());
            let sec_input = ctx.actions.secret_inputs.get(&opt.key).cloned();
            let status_chip = if is_configured {
                compact_badge(pal.green_soft, pal.green, 999.0)
                    .flex()
                    .items_center()
                    .gap_1()
                    .font_weight(FontWeight::MEDIUM)
                    .child(
                        Icon::new(IconName::ShieldCheck)
                            .with_size(px(11.0))
                            .text_color(pal.green),
                    )
                    .child(ctx.s.plugins_secret_configured)
            } else {
                compact_badge(
                    if opt.required {
                        pal.amber_soft
                    } else {
                        pal.bg_inset
                    },
                    if opt.required { pal.amber } else { pal.text_muted },
                    999.0,
                )
                .child(ctx.s.plugins_secret_unset)
            };

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(GAP_PAIR_PX))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(render_option_label_row(
                            &opt_label,
                            opt.required,
                            None,
                            None,
                            pal,
                            ctx.is_zh,
                        ))
                        .child(div().flex().items_center().gap_1().child(status_chip).when(
                            is_configured,
                            |d| {
                                d.child(
                                    UiButton::new(SharedString::from(format!(
                                        "pm-unset-{}-{o_idx}",
                                        ctx.id_seed
                                    )))
                                    .danger_ghost()
                                    .compact()
                                    .label(ctx.s.plugins_clear_secret)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = unset_cb {
                                            cb(u_pid.clone(), u_key.clone(), window, cx);
                                        }
                                    }),
                                )
                            },
                        )),
                )
                .when_some(sec_input.as_ref(), |d, inp| {
                    d.child(Input::new(inp).small().cleanable(true))
                })
                .when_some(opt_desc, |d, desc| {
                    d.child(
                        div()
                            .text_size(px(SIZE_CAPTION))
                            .line_height(relative(LH_UI))
                            .text_color(pal.text_muted)
                            .child(desc),
                    )
                })
                .into_any_element()
        }
        PluginOptionKind::String | PluginOptionKind::Number => {
            let opt_input = ctx.actions.option_inputs.get(&opt.key).cloned();
            let live_str = live_string_for_control(opt, live_val.as_ref());
            let format_cue = matches!(meta.control, OptionControlKind::Multiline).then(|| {
                if opt.key == "extra_json" {
                    "JSON"
                } else if ctx.is_zh {
                    "多行文本"
                } else {
                    "Multiline"
                }
            });
            let control_el = match meta.control {
                OptionControlKind::Segmented(choices) => render_choice_control(
                    ctx.id_seed,
                    o_idx,
                    choices,
                    &live_str,
                    opt_input,
                    pal,
                    ctx.is_zh,
                    true,
                ),
                OptionControlKind::Presets(choices) => render_choice_control(
                    ctx.id_seed,
                    o_idx,
                    choices,
                    &live_str,
                    opt_input,
                    pal,
                    ctx.is_zh,
                    false,
                ),
                OptionControlKind::Multiline => div()
                    .w_full()
                    .p_1()
                    .rounded(px(8.0))
                    .bg(pal.bg_inset)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .font_family(ctx.mono_font.clone())
                    .when_some(opt_input.as_ref(), |d, inp| {
                        d.child(Input::new(inp).cleanable(true))
                    })
                    .into_any_element(),
                OptionControlKind::Default => div()
                    .w_full()
                    .when_some(opt_input.as_ref(), |d, inp| {
                        d.child(Input::new(inp).small().cleanable(true))
                    })
                    .into_any_element(),
            };

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(GAP_PAIR_PX))
                .child(render_option_label_row(
                    &opt_label,
                    opt.required,
                    meta.unit(ctx.is_zh),
                    format_cue,
                    pal,
                    ctx.is_zh,
                ))
                .child(control_el)
                .when_some(opt_desc, |d, desc| {
                    d.child(
                        div()
                            .text_size(px(SIZE_CAPTION))
                            .line_height(relative(LH_UI))
                            .text_color(pal.text_muted)
                            .child(desc),
                    )
                })
                .into_any_element()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_choice_control(
    id_seed: u64,
    o_idx: usize,
    choices: &'static [OptionEnumChoice],
    live_str: &str,
    opt_input: Option<Entity<InputState>>,
    pal: &EditorialPalette,
    is_zh: bool,
    segmented: bool,
) -> AnyElement {
    let trimmed = live_str.trim();
    if segmented {
        let mut track = ui_segmented_track(false, pal);
        for (c_idx, choice) in choices.iter().enumerate() {
            let active = trimmed.eq_ignore_ascii_case(choice.value);
            let (inp_opt, val) = (opt_input.clone(), choice.value);
            let id = SharedString::from(format!("pm-opt-seg-{id_seed}-{o_idx}-{c_idx}"));
            track = track.child(
                ui_segmented_item(id, choice.label(is_zh), active, false, pal).on_click(
                    move |_, window, cx| {
                        if let Some(ref inp) = inp_opt {
                            inp.update(cx, |st, cx| st.set_value(val.to_string(), window, cx));
                            window.refresh();
                        }
                    },
                ),
            );
        }
        return div()
            .w_full()
            .flex()
            .items_center()
            .child(track)
            .into_any_element();
    }

    let mut chips = div().w_full().flex().flex_wrap().items_center().gap_1();
    for (c_idx, choice) in choices.iter().enumerate() {
        let active = trimmed.eq_ignore_ascii_case(choice.value);
        let (inp_opt, val) = (opt_input.clone(), choice.value);
        let tone = if active {
            ActionTone::SoftAccent
        } else {
            ActionTone::Secondary
        };
        let id = SharedString::from(format!("pm-opt-pre-{id_seed}-{o_idx}-{c_idx}"));
        chips = chips.child(
            UiButton::new(id)
                .tone(tone)
                .compact()
                .pill()
                .selected(active)
                .label(choice.label(is_zh))
                .tooltip(choice.value)
                .on_click(move |_, window, cx| {
                    if let Some(ref inp) = inp_opt {
                        inp.update(cx, |st, cx| st.set_value(val.to_string(), window, cx));
                        window.refresh();
                    }
                }),
        );
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1p5()
        .when_some(opt_input.as_ref(), |d, inp| {
            d.child(Input::new(inp).small().cleanable(true))
        })
        .child(chips)
        .into_any_element()
}

type SaveOptionsCb = Rc<
    dyn Fn(
        String,
        BTreeMap<String, serde_json::Value>,
        BTreeMap<String, String>,
        Vec<String>,
        &mut Window,
        &mut App,
    ),
>;

fn render_save_footer(ctx: &FormCtx<'_>, save_cb: SaveOptionsCb) -> AnyElement {
    let snap = SaveFormSnapshot {
        pid: ctx.pid.to_string(),
        opt_specs: ctx.item.options.clone(),
        draft_vals: ctx.state.draft_values.clone(),
        draft_secs: ctx.state.draft_secrets.clone(),
        unset_keys: ctx.state.unset_keys.clone(),
        opt_inputs: ctx.actions.option_inputs.clone(),
        sec_inputs: ctx.actions.secret_inputs.clone(),
        is_zh: ctx.is_zh,
    };
    let validation_err_cell = ctx.state.validation_error.clone();
    let label = if ctx.state.saving_options {
        if ctx.is_zh { "保存中..." } else { "Saving..." }
    } else {
        ctx.s.plugins_save_options
    };
    div()
        .w_full()
        .pt_1()
        .flex()
        .justify_end()
        .child(
            UiButton::new(("pm-save-opts", ctx.id_seed))
                .primary()
                .medium()
                .loading(ctx.state.saving_options)
                .label(label)
                .on_click(move |_, window, cx| match snap.collect_validated(cx) {
                    Ok((vals, secs, next_unset)) => {
                        *validation_err_cell.borrow_mut() = None;
                        save_cb(snap.pid.clone(), vals, secs, next_unset, window, cx);
                    }
                    Err(msg) => {
                        *validation_err_cell.borrow_mut() = Some(msg);
                        window.refresh();
                    }
                }),
        )
        .into_any_element()
}
