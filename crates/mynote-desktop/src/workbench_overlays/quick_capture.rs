use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickCaptureHit {
    pub block_id: String,
    pub buffer_id: String,
    pub buffer_name: String,
    pub lang: String,
    pub preview: String,
}

#[derive(Clone, Debug, Default)]
pub struct QuickCaptureState {
    pub query: String,
    pub selected_index: usize,
    pub local_hits: Vec<QuickCaptureHit>,
    pub remote_hits: Vec<QuickCaptureHit>,
    pub search_req_seq: u64,
    pub summoned_from_hidden: bool,
}

impl QuickCaptureState {
    pub fn merged_hits(&self) -> Vec<QuickCaptureHit> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for hit in self.local_hits.iter().chain(self.remote_hits.iter()) {
            if seen.insert(hit.block_id.clone()) {
                out.push(hit.clone());
            }
            if out.len() >= 12 {
                break;
            }
        }
        out
    }

    pub fn scrub(&mut self) {
        self.query.clear();
        self.selected_index = 0;
        self.local_hits.clear();
        self.remote_hits.clear();
        self.summoned_from_hidden = false;
    }
}

#[derive(Clone, Default)]
pub struct QuickCaptureActions {
    pub input: Option<Entity<InputState>>,
    pub default_buffer: String,
    pub on_select_hit: Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>>,
    pub on_capture_new: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

pub fn render_quick_capture_modal(
    state: &QuickCaptureState,
    locale: Locale,
    actions: QuickCaptureActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let parsed = crate::reader_capture::parse_quick_capture_input(&state.query);
    let force_capture = parsed.as_ref().is_some_and(|p| p.force_capture);
    let hits = if force_capture {
        Vec::new()
    } else {
        state.merged_hits()
    };
    let has_capture_row = parsed.is_some();
    let target_chip = format_placeholders(
        s.quick_capture_target_chip,
        &[("buffer", actions.default_buffer.as_str())],
    );

    let mut body = div().flex().flex_col().w_full();
    body = body.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2p5()
            .border_b_1()
            .border_color(pal.border_subtle)
            .child(div().text_sm().text_color(pal.accent).child(IconName::Plus))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(actions.input.clone(), |el, input| {
                        el.child(Input::new(&input).appearance(false).cleanable(true))
                    })
                    .when(actions.input.is_none(), |el| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.quick_capture_placeholder),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(pal.bg_inset)
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .child(target_chip),
            )
            .child(ui_keycap("Esc", &pal)),
    );

    let mut list = div()
        .id("quick-capture-results-scroll")
        .flex()
        .flex_col()
        .max_h(px(340.0))
        .overflow_y_scrollbar()
        .p_2()
        .gap(px(2.0));

    if hits.is_empty() && !has_capture_row {
        list = list.child(
            div()
                .px_3()
                .py_5()
                .text_xs()
                .text_color(pal.text_muted)
                .child(s.quick_capture_empty_hint),
        );
    } else {
        for (pos, hit) in hits.iter().enumerate() {
            let selected = pos == state.selected_index;
            let on_sel = actions.on_select_hit.clone();
            let bid = hit.block_id.clone();
            let buf_id = hit.buffer_id.clone();
            list = list.child(
                div()
                    .id(("qc-hit-row", pos))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if selected {
                        pal.bg_active
                    } else {
                        transparent_black()
                    })
                    .hover(move |h| h.bg(if selected { pal.bg_active } else { pal.bg_hover }))
                    .active(|a| a.bg(pal.bg_active))
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_sel {
                            cb(buf_id.clone(), bid.clone(), window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .text_color(pal.text)
                            .child(hit.preview.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.5))
                                    .rounded(px(5.0))
                                    .bg(pal.bg_inset)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent)
                                    .child(hit.buffer_name.clone()),
                            )
                            .child(div().text_xs().text_color(pal.text_muted).child(hit.lang.clone())),
                    ),
            );
        }

        if let Some(payload) = parsed {
            let create_selected = state.selected_index >= hits.len();
            let on_cap = actions.on_capture_new.clone();
            let create_label = format_placeholders(
                s.quick_capture_create_row,
                &[
                    ("lang", payload.lang.as_str()),
                    ("buffer", actions.default_buffer.as_str()),
                ],
            );
            list = list.child(
                div()
                    .id("qc-create-row")
                    .mt_1()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if create_selected {
                        pal.accent_soft
                    } else {
                        pal.bg_elev
                    })
                    .border_1()
                    .border_color(if create_selected {
                        pal.border_focus
                    } else {
                        pal.border_subtle
                    })
                    .hover(move |h| {
                        h.bg(if create_selected {
                            pal.accent_soft_hover
                        } else {
                            pal.bg_hover
                        })
                    })
                    .active(|a| a.bg(pal.accent_soft_active))
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_cap {
                            cb(window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.accent)
                            .child(IconName::Plus)
                            .child(create_label),
                    )
                    .child(ui_keycap(format_shortcut("Mod+Enter"), &pal)),
            );
        }
    }

    body = body.child(list).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .rounded_b(px(R_MODAL))
            .border_t_1()
            .border_color(pal.border_subtle)
            .bg(pal.bg_elev)
            .text_xs()
            .text_color(pal.text_muted)
            .child(s.quick_capture_footer),
    );

    render_modal_backdrop(
        "modal-quick-capture",
        620.0,
        actions.on_close,
        body.into_any_element(),
        cx,
    )
}

/// Render a borderless, transparent-backed standalone floating Quick Capture bar (Spotlight-style).
/// When the input is empty, only the compact input header renders; results expand smoothly downward.
pub fn render_quick_capture_floating_card(
    state: &QuickCaptureState,
    locale: Locale,
    actions: QuickCaptureActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let parsed = crate::reader_capture::parse_quick_capture_input(&state.query);
    let force_capture = parsed.as_ref().is_some_and(|p| p.force_capture);
    let hits = if force_capture {
        Vec::new()
    } else {
        state.merged_hits()
    };
    let show_dropdown = !state.query.trim().is_empty();
    let target_chip = format_placeholders(
        s.quick_capture_target_chip,
        &[("buffer", actions.default_buffer.as_str())],
    );
    let close_bg = actions.on_close.clone();

    let mut card_body = div().flex().flex_col().w_full();
    card_body = card_body.child(
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2p5()
            .px_4()
            .py(px(12.0))
            .when(show_dropdown, |el| {
                el.border_b_1().border_color(pal.border_subtle)
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_base()
                    .text_color(pal.accent)
                    .child(if force_capture {
                        IconName::Plus
                    } else {
                        IconName::Search
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(actions.input.clone(), |el, input| {
                        el.child(Input::new(&input).appearance(false).cleanable(true))
                    })
                    .when(actions.input.is_none(), |el| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.quick_capture_placeholder),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(5.0))
                    .bg(pal.bg_inset)
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .child(target_chip),
            )
            .child(ui_keycap("Esc", &pal)),
    );

    if show_dropdown {
        let mut list = div()
            .id("qc-floating-results-scroll")
            .flex()
            .flex_col()
            .max_h(px(268.0))
            .overflow_y_scrollbar()
            .p_2()
            .gap(px(2.0));

        for (pos, hit) in hits.iter().enumerate() {
            let selected = pos == state.selected_index;
            let on_sel = actions.on_select_hit.clone();
            let bid = hit.block_id.clone();
            let buf_id = hit.buffer_id.clone();
            list = list.child(
                div()
                    .id(("qc-flt-hit-row", pos))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if selected {
                        pal.bg_active
                    } else {
                        transparent_black()
                    })
                    .hover(move |h| h.bg(if selected { pal.bg_active } else { pal.bg_hover }))
                    .active(|a| a.bg(pal.bg_active))
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_sel {
                            cb(buf_id.clone(), bid.clone(), window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .text_color(pal.text)
                            .child(hit.preview.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.5))
                                    .rounded(px(5.0))
                                    .bg(pal.bg_inset)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent)
                                    .child(hit.buffer_name.clone()),
                            )
                            .child(div().text_xs().text_color(pal.text_muted).child(hit.lang.clone())),
                    ),
            );
        }

        if let Some(payload) = parsed {
            let create_selected = state.selected_index >= hits.len();
            let on_cap = actions.on_capture_new.clone();
            let create_label = format_placeholders(
                s.quick_capture_create_row,
                &[
                    ("lang", payload.lang.as_str()),
                    ("buffer", actions.default_buffer.as_str()),
                ],
            );
            list = list.child(
                div()
                    .id("qc-flt-create-row")
                    .when(!hits.is_empty(), |el| el.mt_1())
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if create_selected {
                        pal.accent_soft
                    } else {
                        pal.bg_elev
                    })
                    .border_1()
                    .border_color(if create_selected {
                        pal.border_focus
                    } else {
                        pal.border_subtle
                    })
                    .hover(move |h| {
                        h.bg(if create_selected {
                            pal.accent_soft_hover
                        } else {
                            pal.bg_hover
                        })
                    })
                    .active(|a| a.bg(pal.accent_soft_active))
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_cap {
                            cb(window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.accent)
                            .child(IconName::Plus)
                            .child(create_label),
                    )
                    .child(ui_keycap(format_shortcut("Mod+Enter"), &pal)),
            );
        }

        card_body = card_body.child(list).child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .px_4()
                .py_1p5()
                .rounded_b(px(R_MODAL))
                .border_t_1()
                .border_color(pal.border_subtle)
                .bg(pal.bg_elev)
                .text_xs()
                .text_color(pal.text_muted)
                .child(s.quick_capture_footer),
        );
    }

    div()
        .id("qc-floating-root")
        .size_full()
        .p(px(14.0))
        .flex()
        .flex_col()
        .items_center()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if let Some(ref cb) = close_bg {
                cb(window, cx);
            }
        })
        .child(
            ui_modal_surface(9999.0, &pal)
                .debug_selector(|| "qc-floating-card".to_string())
                .child(card_body),
        )
        .into_any_element()
}

/// Compact non-activating floating HUD pill used to confirm background global quick-excerpt results.
pub fn render_floating_hud_pill(tone: crate::platform_shell::HudTone, message: &str, cx: &App) -> AnyElement {
    use crate::platform_shell::HudTone;
    let pal = EditorialPalette::from_cx(cx);
    let (dot_color, border_color) = match tone {
        HudTone::Success => (pal.green, pal.green),
        HudTone::Warning => (pal.amber, pal.amber),
        HudTone::Error => (pal.red, pal.red),
    };
    div()
        .size_full()
        .pt(px(8.0))
        .px_3()
        .flex()
        .items_start()
        .justify_center()
        .child(
            div()
                .debug_selector(|| "qe-hud-pill".to_string())
                .relative()
                .max_w(px(440.0))
                .px_3p5()
                .py(px(9.0))
                .rounded(px(999.0))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(pal.glass_surface_top, 0.0),
                    linear_color_stop(pal.glass_surface, 1.0),
                ))
                .border_1()
                .border_color(border_color.alpha(0.45))
                .shadow(shadow_popover(&pal))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(9.0))
                .child(
                    div()
                        .debug_selector(move || {
                            match tone {
                                HudTone::Success => "qe-hud-dot-success",
                                HudTone::Warning => "qe-hud-dot-warning",
                                HudTone::Error => "qe-hud-dot-error",
                            }
                            .to_string()
                        })
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded(px(999.0))
                        .flex_shrink_0()
                        .bg(dot_color)
                        .shadow(shadow_status_dot(dot_color.alpha(0.28))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .child(message.to_string()),
                ),
        )
        .into_any_element()
}
