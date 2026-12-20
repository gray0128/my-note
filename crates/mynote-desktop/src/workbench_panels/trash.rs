use super::*;

#[derive(Clone, Debug)]
pub struct PendingTrashConfirmation {
    pub action: String,
    pub confirm_nonce: String,
    pub key_count: usize,
    pub target_block_ids: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TrashPanelState {
    pub locale: crate::prefs::Locale,
    pub items: Vec<TrashItemDto>,
    pub pending_confirm: Option<PendingTrashConfirmation>,
    pub pending_confirm_count: usize,
    pub next_shred_ms: Option<i64>,
}

impl TrashPanelState {
    pub fn set_prepared(&mut self, resp: TrashActionPrepareResponse, target_block_ids: Vec<String>) {
        self.pending_confirm = Some(PendingTrashConfirmation {
            action: resp.action,
            confirm_nonce: resp.confirm_nonce,
            key_count: resp.key_count,
            target_block_ids,
        });
    }

    pub fn take_pending_nonce(&mut self) -> Option<PendingTrashConfirmation> {
        self.pending_confirm.take()
    }
}

#[derive(Clone, Default)]
pub struct TrashPanelActions {
    pub on_restore: Option<Rc<dyn Fn(String, bool, &mut Window, &mut App)>>,
    pub on_prepare_shred: Option<Rc<dyn Fn(String, Vec<String>, &mut Window, &mut App)>>,
    pub on_commit_pending: Option<Rc<dyn Fn(PendingTrashConfirmation, &mut Window, &mut App)>>,
    pub on_cancel_pending: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_refresh: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(IntoElement)]
pub(super) struct TrashPanelElement {
    pub(super) id_seed: u64,
    pub(super) state: TrashPanelState,
    pub(super) actions: TrashPanelActions,
}

impl RenderOnce for TrashPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);

        let mut header_actions = div().flex().items_center().gap_1p5();
        if !state.items.is_empty()
            && let Some(expedite_all_cb) = actions.on_prepare_shred.clone()
        {
            let all_ids: Vec<String> = state.items.iter().map(|i| i.id.clone()).collect();
            header_actions = header_actions.child(
                UiButton::new(("trash-expedite-all", id_seed))
                    .danger()
                    .compact()
                    .label(s.trash_expedite_all)
                    .on_click(move |_, window, cx| {
                        expedite_all_cb("expedite_shred".to_string(), all_ids.clone(), window, cx);
                    }),
            );
        }
        if let Some(refresh_cb) = actions.on_refresh.clone() {
            header_actions = header_actions.child(
                UiButton::new(("trash-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.common_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("trash-close", id_seed),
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
                            .child(s.trash_panel_title),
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
                            .child(format_count(s.clip_count_chip, state.items.len())),
                    ),
            )
            .child(header_actions);

        let pending_item_ids: Vec<String> = state
            .items
            .iter()
            .filter(|i| i.shred_state == "pending_confirm")
            .map(|i| i.id.clone())
            .collect();
        let pending_count = state.pending_confirm_count.max(pending_item_ids.len());

        let pending_shred_banner = if pending_count > 0 {
            let prep_cb = actions.on_prepare_shred.clone();
            let target_ids = pending_item_ids;
            Some(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .p_2p5()
                    .rounded(px(R_INSET))
                    .bg(pal.amber_soft)
                    .border_1()
                    .border_color(pal.vault_border)
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(pal.amber)
                            .font_features(tnum_features())
                            .child(format_count(s.trash_pending_alert, pending_count)),
                    )
                    .child(
                        UiButton::new(("trash-confirm-pending-all", id_seed))
                            .danger()
                            .compact()
                            .label(format_count(s.trash_confirm_pending, pending_count))
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = prep_cb {
                                    cb("confirm_pending".to_string(), target_ids.clone(), window, cx);
                                }
                            }),
                    ),
            )
        } else {
            None
        };

        let confirm_card = state.pending_confirm.as_ref().map(|confirm| {
            let commit_cb = actions.on_commit_pending.clone();
            let cancel_cb = actions.on_cancel_pending.clone();
            let confirm_payload = confirm.clone();

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(R_INSET))
                .bg(pal.red_soft)
                .border_1()
                .border_color(pal.red.opacity(0.40))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.red)
                        .font_features(tnum_features())
                        .child(format_placeholders(
                            s.trash_second_confirm_banner,
                            &[
                                ("action", confirm.action.as_str()),
                                ("keys", &confirm.key_count.to_string()),
                            ],
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1p5()
                        .child(
                            UiButton::new(("trash-commit-cancel", id_seed))
                                .secondary()
                                .compact()
                                .label(s.common_cancel)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = cancel_cb {
                                        cb(window, cx);
                                    }
                                }),
                        )
                        .child(
                            UiButton::new(("trash-commit-ok", id_seed))
                                .danger_solid()
                                .compact()
                                .label(s.shred_confirm_btn)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = commit_cb {
                                        cb(confirm_payload.clone(), window, cx);
                                    }
                                }),
                        ),
                )
        });

        let mut list_body = div()
            .id(("trash-scroll", id_seed))
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .pr_3()
            .overflow_y_scrollbar();

        if state.items.is_empty() {
            list_body = list_body.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.trash_empty))
                        .description(EmptyDescription::new().child(s.trash_empty_desc)),
                ),
            );
        } else {
            for (idx, item) in state.items.iter().enumerate() {
                let restore_cb = actions.on_restore.clone();
                let expedite_cb = actions.on_prepare_shred.clone();
                let id_restore = item.id.clone();
                let id_shred = item.id.clone();
                let is_locked = item.is_locked;
                let preview_text = if item.is_locked {
                    s.trash_locked_card_preview.to_string()
                } else {
                    item.preview
                        .clone()
                        .unwrap_or_else(|| s.trash_empty_block_preview.to_string())
                };

                list_body = list_body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_2p5()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(pal.border)
                        .shadow(shadow_card_rest(&pal))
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
                                        if item.buffer_name.is_empty() {
                                            short_id(&item.buffer_id)
                                        } else {
                                            item.buffer_name.as_str()
                                        },
                                        short_id(&item.id)
                                    ),
                                ))
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .bg(if item.shred_state == "pending_confirm" {
                                            pal.amber_soft
                                        } else {
                                            pal.bg_inset
                                        })
                                        .text_color(if item.shred_state == "pending_confirm" {
                                            pal.amber
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(if item.shred_state == "pending_confirm" {
                                            s.trash_state_pending_confirm.to_string()
                                        } else if let Some(nb) = item.shred_not_before_ms {
                                            format_placeholders(
                                                s.trash_shred_earliest,
                                                &[("time", &format_date_time_ms(nb))],
                                            )
                                        } else {
                                            s.trash_within_grace.to_string()
                                        }),
                                ),
                        )
                        .child(div().text_xs().text_color(pal.text_secondary).child(preview_text))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap_1p5()
                                .child(
                                    UiButton::new(SharedString::from(format!(
                                        "trash-restore-{id_seed}-{idx}"
                                    )))
                                    .secondary()
                                    .compact()
                                    .label(s.trash_restore)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = restore_cb {
                                            cb(id_restore.clone(), is_locked, window, cx);
                                        }
                                    }),
                                )
                                .child(
                                    UiButton::new(SharedString::from(format!(
                                        "trash-expedite-{id_seed}-{idx}"
                                    )))
                                    .danger()
                                    .compact()
                                    .label(s.trash_expedite)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = expedite_cb {
                                            cb(
                                                "expedite_shred".to_string(),
                                                vec![id_shred.clone()],
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                                ),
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
            .when_some(pending_shred_banner, |d, b| d.child(b))
            .when_some(confirm_card, |d, c| d.child(c))
            .child(list_body)
            .into_any_element()
    }
}
