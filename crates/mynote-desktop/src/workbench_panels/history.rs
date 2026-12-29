use super::*;

#[derive(Clone, Debug, Default)]
pub struct HistoryPanelState {
    pub locale: crate::prefs::Locale,
    pub block_id: Option<String>,
    pub is_locked_block: bool,
    pub entries: Vec<HistoryEntryDto>,
    pub selected_op_id: Option<String>,
    pub selected_snapshot_text: Option<Zeroizing<String>>,
    pub current_text: Option<Zeroizing<String>>,
    pub word_diff: Option<InlineWordDiff>,
}

impl HistoryPanelState {
    pub fn load_comparison(&mut self, op_id: String, historical: String, current: String) {
        let diff = compute_inline_word_diff(&historical, &current);
        self.selected_op_id = Some(op_id);
        self.selected_snapshot_text = Some(Zeroizing::new(historical));
        self.current_text = Some(Zeroizing::new(current));
        self.word_diff = Some(diff);
    }

    /// Zeroize and scrub all plaintext snapshots and word-diff segments immediately on Vault lock.
    pub fn scrub_if_locked_block(&mut self) {
        if self.is_locked_block {
            if let Some(mut s) = self.selected_snapshot_text.take() {
                s.zeroize();
            }
            if let Some(mut s) = self.current_text.take() {
                s.zeroize();
            }
            if let Some(mut diff) = self.word_diff.take() {
                for seg in &mut diff.segments {
                    seg.text.zeroize();
                }
            }
            self.selected_op_id = None;
        }
    }

    pub fn contains_canary(&self, canary: &str) -> bool {
        self.selected_snapshot_text
            .as_deref()
            .is_some_and(|s| s.contains(canary))
            || self.current_text.as_deref().is_some_and(|s| s.contains(canary))
            || self
                .word_diff
                .as_ref()
                .is_some_and(|d| d.segments.iter().any(|s| s.text.contains(canary)))
    }
}

#[derive(Clone, Default)]
pub struct HistoryPanelActions {
    pub on_select_op: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_revert_to_op: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_copy_block_id: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_refresh: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(IntoElement)]
pub(super) struct HistoryPanelElement {
    pub(super) id_seed: u64,
    pub(super) state: HistoryPanelState,
    pub(super) actions: HistoryPanelActions,
}

impl RenderOnce for HistoryPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);
        let is_zh = state.locale == crate::prefs::Locale::ZhCn;

        let mut header_actions = div().flex().items_center().gap_1p5();
        if let (Some(bid), Some(copy_cb)) = (state.block_id.clone(), actions.on_copy_block_id.clone()) {
            let short = crate::daemon_workbench::format_short_block_id(&bid);
            header_actions = header_actions.child(
                UiButton::new(("hist-copy-id", id_seed))
                    .debug_selector(|| "hist-copy-id".to_string())
                    .ghost()
                    .compact()
                    .icon(IconName::Hash)
                    .tooltip(format!("{} · {short}", s.block_copy_id))
                    .on_click(move |_, window, cx| copy_cb(bid.clone(), window, cx)),
            );
        }
        if let Some(refresh_cb) = actions.on_refresh.clone() {
            header_actions = header_actions.child(
                UiButton::new(("hist-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.common_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("hist-close", id_seed),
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
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(s.history_panel_title),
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
                            .child(format_count(s.history_count_chip, state.entries.len())),
                    )
                    .when_else(
                        state.is_locked_block,
                        |d| {
                            d.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .bg(pal.amber_soft)
                                    .text_xs()
                                    .text_color(pal.amber)
                                    .child(s.history_vault_badge),
                            )
                        },
                        |d| d,
                    ),
            )
            .child(header_actions);

        let diff_section = state.word_diff.as_ref().map(|diff| {
            let revert_btn = state.selected_op_id.clone().and_then(|op_id| {
                let is_shredded = state
                    .entries
                    .iter()
                    .find(|e| e.op_id == op_id)
                    .is_some_and(|e| e.shredded || !e.content_available);
                if is_shredded {
                    return None;
                }
                actions.on_revert_to_op.clone().map(|revert_cb| {
                    UiButton::new(("hist-revert", id_seed))
                        .primary()
                        .compact()
                        .label(s.history_revert_btn)
                        .on_click(move |_, window, cx| revert_cb(op_id.clone(), window, cx))
                })
            });

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(render_inline_word_diff_lines(
                    id_seed + 17,
                    diff,
                    Some(s.history_diff_old_label),
                    Some(s.history_diff_new_label),
                    cx,
                ))
                .when_some(revert_btn, |d, btn| {
                    d.child(div().w_full().flex().justify_end().child(btn))
                })
        });

        let mut list_body = div()
            .id(("hist-scroll", id_seed))
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_1p5()
            .pr_3()
            .overflow_y_scrollbar();

        if state.entries.is_empty() {
            list_body = list_body.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.history_empty))
                        .description(EmptyDescription::new().child(s.history_empty_desc)),
                ),
            );
        } else {
            for (idx, entry) in state.entries.iter().enumerate() {
                let selected = state.selected_op_id.as_deref() == Some(entry.op_id.as_str());
                let select_cb = actions.on_select_op.clone();
                let op_id = entry.op_id.clone();
                let disabled = entry.shredded || !entry.content_available;

                list_body = list_body.child(
                    div()
                        .id(SharedString::from(format!("hist-entry-{id_seed}-{idx}")))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2p5()
                        .rounded(px(R_INSET))
                        .bg(if selected { pal.bg_active } else { pal.bg_card })
                        .border_1()
                        .border_color(if selected { pal.border_focus } else { pal.border })
                        .shadow(shadow_card_rest(&pal))
                        .when_else(
                            !disabled,
                            |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(if selected { pal.bg_active } else { pal.bg_hover }))
                                    .active(|a| a.bg(pal.bg_active))
                            },
                            |d| d.cursor_not_allowed().opacity(0.60),
                        )
                        .on_click(move |_, window, cx| {
                            if !disabled && let Some(ref cb) = select_cb {
                                cb(op_id.clone(), window, cx);
                            }
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .font_features(tnum_features())
                                .child(div().font_weight(FontWeight::MEDIUM).text_color(pal.text).child(
                                    format!(
                                        "{} · {}",
                                        localize_op_type(&entry.op_type, is_zh),
                                        if entry.actor == "human" {
                                            s.history_actor_user
                                        } else {
                                            entry.actor.as_str()
                                        }
                                    ),
                                ))
                                .child(
                                    div()
                                        .text_color(if entry.shredded {
                                            pal.red
                                        } else if entry.is_locked {
                                            pal.amber
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(if entry.shredded {
                                            s.history_tag_shredded
                                        } else if entry.is_locked {
                                            s.history_vault_badge
                                        } else {
                                            s.history_tag_standard
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .font_family(mono_font.clone())
                                .text_xs()
                                .text_color(pal.text_muted)
                                .font_features(tnum_features())
                                .child(format!(
                                    "{} · {} ({})",
                                    format_date_time_ms(entry.created_at_ms),
                                    format_relative_time_ms(entry.created_at_ms, is_zh),
                                    short_id(&entry.device_id),
                                )),
                        ),
                );
            }
        }

        div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .bg(pal.bg_elev)
            .p_3()
            .gap_2p5()
            .child(header)
            .when_some(diff_section, |d, diff_el| d.child(diff_el))
            .child(list_body)
            .into_any_element()
    }
}
