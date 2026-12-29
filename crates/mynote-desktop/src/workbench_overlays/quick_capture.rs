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
    pub selected_hit_index: Option<usize>,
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

    pub fn visible_hits(&self) -> Vec<QuickCaptureHit> {
        let parsed = crate::reader_capture::parse_quick_capture_input(&self.query);
        if parsed.as_ref().is_some_and(|p| p.force_capture) || self.query.contains('\n') {
            return Vec::new();
        }
        self.merged_hits()
    }

    pub fn clamp_hit_selection(&mut self) {
        let hits_len = self.visible_hits().len();
        self.selected_hit_index = match self.selected_hit_index {
            Some(ix) if hits_len > 0 => Some(ix.min(hits_len - 1)),
            _ => None,
        };
    }

    pub fn move_hit_selection(&mut self, delta: isize) {
        let hits_len = self.visible_hits().len();
        if hits_len == 0 {
            self.selected_hit_index = None;
            return;
        }
        self.selected_hit_index = match (self.selected_hit_index, delta.signum()) {
            (None, 1) => Some(0),
            (Some(ix), 1) => Some((ix + 1).min(hits_len - 1)),
            (Some(0), -1) => None,
            (Some(ix), -1) => Some(ix - 1),
            (cur, _) => cur,
        };
    }

    pub fn scrub(&mut self) {
        self.query.clear();
        self.selected_hit_index = None;
        self.local_hits.clear();
        self.remote_hits.clear();
        self.summoned_from_hidden = false;
    }
}

#[derive(Clone, Default)]
pub struct QuickCaptureActions {
    pub input: Option<Entity<TextareaState>>,
    pub default_buffer: String,
    pub on_clear: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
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
    let hits = state.visible_hits();
    let has_capture_row = parsed.is_some();
    let target_chip = format_placeholders(
        s.quick_capture_target_chip,
        &[("buffer", actions.default_buffer.as_str())],
    );
    let has_text = !state.query.is_empty();
    let on_clear_modal = actions.on_clear.clone();

    let mut body = div().flex().flex_col().w_full();
    body = body.child(
        div()
            .flex()
            .items_start()
            .gap_2()
            .px_3()
            .py(px(10.0))
            .border_b_1()
            .border_color(pal.border_subtle)
            .child(
                div()
                    .h(px(24.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        gpui_kit::component::Icon::new(IconName::Plus)
                            .with_size(px(15.0))
                            .text_color(pal.accent),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(actions.input.clone(), |el, input| {
                        el.child(
                            Textarea::new(&input)
                                .small()
                                .appearance(false)
                                .bordered(false)
                                .line_height(px(20.0)),
                        )
                    })
                    .when(actions.input.is_none(), |el| {
                        el.child(
                            div()
                                .h(px(24.0))
                                .flex()
                                .items_center()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.quick_capture_placeholder),
                        )
                    }),
            )
            .child(
                div()
                    .h(px(24.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(has_text && on_clear_modal.is_some(), |el| {
                        let cb = on_clear_modal.clone().unwrap();
                        el.child(
                            UiButton::new("qc-modal-clear")
                                .debug_selector(|| "qc-modal-clear".to_string())
                                .ghost()
                                .compact()
                                .icon(IconName::X)
                                .tooltip(s.common_clear)
                                .on_click(move |_, window, cx| cb(window, cx)),
                        )
                    })
                    .child(
                        div()
                            .h(px(22.0))
                            .flex_shrink_0()
                            .px_2()
                            .rounded(px(4.0))
                            .bg(pal.bg_inset)
                            .flex()
                            .items_center()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(target_chip),
                    )
                    .child(ui_keycap("Esc", &pal)),
            ),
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
            let selected = state.selected_hit_index == Some(pos);
            let on_sel = actions.on_select_hit.clone();
            let bid = hit.block_id.clone();
            let debug_bid = hit.block_id.clone();
            let buf_id = hit.buffer_id.clone();
            list = list.child(
                div()
                    .id(("qc-hit-row", pos))
                    .debug_selector(move || format!("qc-hit-row:{debug_bid}"))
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
                            .child(div().text_xs().text_color(pal.text_muted).child(hit.lang.clone()))
                            .when(selected, |el| el.child(ui_keycap("↵", &pal))),
                    ),
            );
        }

        if let Some(payload) = parsed {
            let create_selected = state.selected_hit_index.is_none();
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
    let force_capture = parsed.as_ref().is_some_and(|p| p.force_capture) || state.query.contains('\n');
    let hits = state.visible_hits();
    let show_dropdown = !state.query.trim().is_empty();
    let has_text = !state.query.is_empty();
    let on_clear_flt = actions.on_clear.clone();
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
            .items_start()
            .gap_2p5()
            .px_4()
            .py(px(12.0))
            .when(show_dropdown, |el| {
                el.border_b_1().border_color(pal.border_subtle)
            })
            .child(
                div()
                    .debug_selector(|| "qc-flt-leading-icon".to_string())
                    .h(px(24.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        gpui_kit::component::Icon::new(if force_capture {
                            IconName::Plus
                        } else {
                            IconName::Search
                        })
                        .with_size(px(15.0))
                        .text_color(pal.accent),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "qc-flt-input-wrap".to_string())
                    .flex_1()
                    .min_w_0()
                    .when_some(actions.input.clone(), |el, input| {
                        el.child(
                            Textarea::new(&input)
                                .small()
                                .appearance(false)
                                .bordered(false)
                                .line_height(px(20.0)),
                        )
                    })
                    .when(actions.input.is_none(), |el| {
                        el.child(
                            div()
                                .h(px(24.0))
                                .flex()
                                .items_center()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.quick_capture_placeholder),
                        )
                    }),
            )
            .child(
                div()
                    .debug_selector(|| "qc-flt-trailing-meta".to_string())
                    .h(px(24.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(has_text && on_clear_flt.is_some(), |el| {
                        let cb = on_clear_flt.clone().unwrap();
                        el.child(
                            UiButton::new("qc-flt-clear")
                                .ghost()
                                .compact()
                                .icon(IconName::X)
                                .tooltip(s.common_clear)
                                .on_click(move |_, window, cx| cb(window, cx)),
                        )
                    })
                    .child(
                        div()
                            .h(px(22.0))
                            .flex_shrink_0()
                            .px_2()
                            .rounded(px(5.0))
                            .bg(pal.bg_inset)
                            .flex()
                            .items_center()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(target_chip),
                    )
                    .child(ui_keycap("Esc", &pal)),
            ),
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
            let selected = state.selected_hit_index == Some(pos);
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
                            .child(div().text_xs().text_color(pal.text_muted).child(hit.lang.clone()))
                            .when(selected, |el| el.child(ui_keycap("↵", &pal))),
                    ),
            );
        }

        if let Some(payload) = parsed {
            let create_selected = state.selected_hit_index.is_none();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_hit(id: &str) -> QuickCaptureHit {
        QuickCaptureHit {
            block_id: id.to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: "Inbox".to_string(),
            lang: "markdown".to_string(),
            preview: format!("Preview {id}"),
        }
    }

    #[test]
    fn quick_capture_hit_selection_starts_in_editor_steps_and_returns_on_up() {
        let mut st = QuickCaptureState {
            query: "meeting".to_string(),
            local_hits: vec![sample_hit("b1"), sample_hit("b2")],
            ..Default::default()
        };
        assert_eq!(st.selected_hit_index, None);

        st.move_hit_selection(1);
        assert_eq!(st.selected_hit_index, Some(0));

        st.move_hit_selection(1);
        assert_eq!(st.selected_hit_index, Some(1));

        // Clamps at last hit
        st.move_hit_selection(1);
        assert_eq!(st.selected_hit_index, Some(1));

        // Up moves back to first hit, then returns to editor (None)
        st.move_hit_selection(-1);
        assert_eq!(st.selected_hit_index, Some(0));
        st.move_hit_selection(-1);
        assert_eq!(st.selected_hit_index, None);
    }

    #[test]
    fn quick_capture_multiline_and_plus_prefix_hide_hits_and_clear_selection() {
        let mut st = QuickCaptureState {
            query: "line 1\nline 2".to_string(),
            selected_hit_index: Some(0),
            local_hits: vec![sample_hit("b1")],
            ..Default::default()
        };
        assert!(st.visible_hits().is_empty());
        st.clamp_hit_selection();
        assert_eq!(st.selected_hit_index, None);

        st.query = "+ capture only".to_string();
        st.selected_hit_index = Some(0);
        assert!(st.visible_hits().is_empty());
        st.clamp_hit_selection();
        assert_eq!(st.selected_hit_index, None);
    }
}
