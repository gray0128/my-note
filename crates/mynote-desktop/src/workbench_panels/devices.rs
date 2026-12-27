use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpaceOnboardTab {
    #[default]
    Create,
    Claim,
    Recover,
}

#[derive(Clone, Debug)]
pub struct PendingDeviceConfirmation {
    pub action: String,
    pub confirm_nonce: String,
    pub summary: serde_json::Value,
}

#[derive(Clone, Debug, Default)]
pub struct SpaceDevicePanelState {
    pub locale: crate::prefs::Locale,
    pub loading: bool,
    pub load_error: Option<String>,
    pub show_revoked: bool,
    pub devices_json: Option<serde_json::Value>,
    pub unclaimed_fresh: bool,
    pub space_id: Option<String>,
    pub space_locator: Option<String>,
    pub pending_confirm: Option<PendingDeviceConfirmation>,
    pub transient_recovery_words: Option<Zeroizing<String>>,
    pub active_onboard_tab: SpaceOnboardTab,
    pub active_qr_svg: Option<Zeroizing<String>>,
    pub active_pairing_code: Option<Zeroizing<String>>,
    pub sync_url: Option<String>,
    pub space_quota: Option<SpaceQuotaDto>,
    pub revoke_reason: String,
    pub revoke_confirm_self: bool,
    pub upgrade_gate: crate::sync_engine::UpgradeGateState,
    pub daemon_version: Option<String>,
    pub upgrade_status: Option<UpgradeStatusResponse>,
    pub pending_upgrade_confirm: Option<UpgradePrepareResponse>,
    pub upgrade_busy: bool,
    pub upgrade_error: Option<String>,
    pub upgrade_reconnecting: bool,
}

impl SpaceDevicePanelState {
    pub fn has_active_upgrade_job(&self) -> bool {
        self.upgrade_status
            .as_ref()
            .and_then(|s| s.job.as_ref())
            .is_some_and(|j| j.is_active())
            || self.upgrade_reconnecting
    }
    pub fn set_prepared(&mut self, action: String, resp: DeviceActionPrepareResponse) {
        self.pending_confirm = Some(PendingDeviceConfirmation {
            action,
            confirm_nonce: resp.confirm_nonce,
            summary: resp.summary,
        });
    }

    pub fn parsed_devices(&self) -> Vec<DeviceInfoDto> {
        let Some(ref val) = self.devices_json else {
            return Vec::new();
        };
        if let Some(arr) = val.get("devices").and_then(|v| v.as_array()) {
            return arr
                .iter()
                .filter_map(|item| serde_json::from_value::<DeviceInfoDto>(item.clone()).ok())
                .collect();
        }
        if let Some(arr) = val.as_array() {
            return arr
                .iter()
                .filter_map(|item| serde_json::from_value::<DeviceInfoDto>(item.clone()).ok())
                .collect();
        }
        Vec::new()
    }

    pub fn clear_sensitive(&mut self) {
        if let Some(mut words) = self.transient_recovery_words.take() {
            words.zeroize();
        }
        if let Some(mut qr) = self.active_qr_svg.take() {
            qr.zeroize();
        }
        if let Some(mut code) = self.active_pairing_code.take() {
            code.zeroize();
        }
    }
}

impl Drop for SpaceDevicePanelState {
    fn drop(&mut self) {
        self.clear_sensitive();
    }
}

#[derive(Clone, Default)]
pub struct DevicesPanelActions {
    pub on_select_onboard_tab: Option<Rc<dyn Fn(SpaceOnboardTab, &mut Window, &mut App)>>,
    pub on_prepare_space_create: Option<Rc<dyn Fn(String, Option<String>, &mut Window, &mut App)>>,
    pub on_prepare_space_claim: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_prepare_space_recover:
        Option<Rc<dyn Fn(String, String, Option<String>, bool, &mut Window, &mut App)>>,
    pub on_prepare_add_device: Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>>,
    pub on_prepare_revoke_device: Option<Rc<dyn Fn(String, String, bool, &mut Window, &mut App)>>,
    pub on_commit_pending: Option<Rc<dyn Fn(PendingDeviceConfirmation, &mut Window, &mut App)>>,
    pub on_cancel_pending: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_clear_transient_secrets: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_revoke_existing: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_toggle_revoke_confirm_self: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_toggle_show_revoked: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_sync_now: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_refresh: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_copy_upgrade_cmd: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_open_release_notes: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_prepare_upgrade: Option<Rc<dyn Fn(Option<String>, &mut Window, &mut App)>>,
    pub on_commit_upgrade: Option<Rc<dyn Fn(UpgradePrepareResponse, &mut Window, &mut App)>>,
    pub on_cancel_upgrade_confirm: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub invite_code_input: Option<Entity<InputState>>,
    pub device_name_input: Option<Entity<InputState>>,
    pub pairing_code_input: Option<Entity<InputState>>,
    pub space_locator_input: Option<Entity<InputState>>,
    pub recovery_words_input: Option<Entity<InputState>>,
    pub revoke_existing_on_recover: bool,
}

/// Interactive Vault unlock & macOS biometric (Touch ID / Owner Auth) panel state.
#[derive(IntoElement)]
pub(super) struct DevicesPanelElement {
    pub(super) id_seed: u64,
    pub(super) state: SpaceDevicePanelState,
    pub(super) actions: DevicesPanelActions,
}

impl RenderOnce for DevicesPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);
        let is_zh = state.locale == crate::prefs::Locale::ZhCn;

        let mut header_actions = div().flex().items_center().gap_1p5();
        if let Some(sync_cb) = actions.on_sync_now.clone() {
            header_actions = header_actions.child(
                UiButton::new(("dev-sync", id_seed))
                    .secondary()
                    .compact()
                    .label(s.devices_sync_now)
                    .on_click(move |_, window, cx| sync_cb(window, cx)),
            );
        }
        if let Some(refresh_cb) = actions.on_refresh.clone() {
            header_actions = header_actions.child(
                UiButton::new(("dev-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.common_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("dev-close", id_seed),
                s.common_close,
                move |_, window, cx| close_cb(window, cx),
            ));
        }

        let header = div()
            .w_full()
            .px_5()
            .py_3p5()
            .border_b_1()
            .border_color(pal.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(s.devices_panel_title),
            )
            .child(header_actions);

        let pending_confirm_card = state.pending_confirm.as_ref().map(|confirm| {
            let commit_cb = actions.on_commit_pending.clone();
            let cancel_cb = actions.on_cancel_pending.clone();
            let confirm_payload = confirm.clone();
            let is_destructive = confirm.action.contains("revoke") || confirm.action.contains("recover");

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(R_INSET))
                .bg(if is_destructive {
                    pal.red_soft
                } else {
                    pal.amber_soft
                })
                .border_1()
                .border_color(if is_destructive {
                    pal.red.opacity(0.40)
                } else {
                    pal.vault_border
                })
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_destructive { pal.red } else { pal.amber })
                        .child(format_placeholders(
                            s.devices_pending_confirm,
                            &[("action", confirm.action.as_str())],
                        )),
                )
                .child(
                    div()
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(confirm.summary.to_string()),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1p5()
                        .child(
                            UiButton::new(("dev-confirm-cancel", id_seed))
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
                            UiButton::new(("dev-confirm-ok", id_seed))
                                .tone(if is_destructive {
                                    ActionTone::DangerSolid
                                } else {
                                    ActionTone::Primary
                                })
                                .compact()
                                .label(s.devices_confirm_submit)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = commit_cb {
                                        cb(confirm_payload.clone(), window, cx);
                                    }
                                }),
                        ),
                )
        });

        let upgrade_card =
            super::devices_upgrade::render_upgrade_section(id_seed, &state, &actions, &pal, &mono_font);

        let mut pinned_top_items: Vec<AnyElement> = Vec::new();
        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2();

        if state.loading && state.devices_json.is_none() && !state.unclaimed_fresh {
            body = body.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.devices_loading))
                        .description(EmptyDescription::new().child(s.devices_loading_desc)),
                ),
            );
        } else if let Some(ref err_msg) = state.load_error
            && state.devices_json.is_none()
            && !state.unclaimed_fresh
        {
            let retry_cb = actions.on_refresh.clone();
            body = body.child(
                div()
                    .w_full()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .py_8()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(if is_zh {
                                "当前处于本机模式或尚未连接同步服务"
                            } else {
                                "Local mode or sync relay not configured"
                            }),
                    )
                    .child(
                        div()
                            .max_w(px(460.0))
                            .text_center()
                            .text_xs()
                            .text_color(pal.text_muted)
                            .child(err_msg.clone()),
                    )
                    .when_some(retry_cb, |el, cb| {
                        el.child(
                            UiButton::new(("dev-retry-load", id_seed))
                                .secondary()
                                .medium()
                                .icon(IconName::RefreshCw)
                                .label(s.common_refresh)
                                .on_click(move |_, window, cx| cb(window, cx)),
                        )
                    }),
            );
        } else if state.unclaimed_fresh {
            // 3-tab onboarding switcher (unified segmented track)
            let mut tabs_track = ui_segmented_track(false, &pal);
            for (tab, label) in [
                (SpaceOnboardTab::Create, s.onboard_tab_create),
                (SpaceOnboardTab::Claim, s.onboard_tab_join),
                (SpaceOnboardTab::Recover, s.onboard_tab_recover),
            ] {
                let active = state.active_onboard_tab == tab;
                let cb = actions.on_select_onboard_tab.clone();
                tabs_track = tabs_track.child(
                    ui_segmented_item(
                        SharedString::from(format!("dev-tab-{id_seed}-{label}")),
                        label,
                        active,
                        false,
                        &pal,
                    )
                    .on_click(move |_, window, cx| {
                        if let Some(ref f) = cb {
                            f(tab, window, cx);
                        }
                    }),
                );
            }
            let tabs_row = div().w_full().flex().items_center().child(tabs_track);

            let tab_content = match state.active_onboard_tab {
                SpaceOnboardTab::Create => {
                    let invite_ent = actions.invite_code_input.clone();
                    let name_ent = actions.device_name_input.clone();
                    let create_cb = actions.on_prepare_space_create.clone();
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(pal.border)
                        .shadow(shadow_card_rest(&pal))
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(s.devices_create_space_hint),
                        )
                        .when_some(invite_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .when_some(name_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .child(
                            div().flex().justify_end().child(
                                UiButton::new(("dev-onboard-create", id_seed))
                                    .primary()
                                    .medium()
                                    .label(s.onboard_tab_create)
                                    .on_click(move |_, window, cx| {
                                        let invite = invite_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().to_string())
                                            .unwrap_or_default();
                                        let name = name_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().trim().to_string())
                                            .filter(|s| !s.is_empty());
                                        if let Some(ref cb) = create_cb {
                                            cb(invite, name, window, cx);
                                        }
                                    }),
                            ),
                        )
                }
                SpaceOnboardTab::Claim => {
                    let pair_ent = actions.pairing_code_input.clone();
                    let claim_cb = actions.on_prepare_space_claim.clone();
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(pal.border)
                        .shadow(shadow_card_rest(&pal))
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(s.devices_join_space_hint),
                        )
                        .when_some(pair_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .child(
                            div().flex().justify_end().child(
                                UiButton::new(("dev-onboard-claim", id_seed))
                                    .primary()
                                    .medium()
                                    .label(s.devices_join_btn)
                                    .on_click(move |_, window, cx| {
                                        let code = pair_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().to_string())
                                            .unwrap_or_default();
                                        if let Some(ref cb) = claim_cb {
                                            cb(code, window, cx);
                                        }
                                    }),
                            ),
                        )
                }
                SpaceOnboardTab::Recover => {
                    let loc_ent = actions.space_locator_input.clone();
                    let words_ent = actions.recovery_words_input.clone();
                    let name_ent = actions.device_name_input.clone();
                    let recover_cb = actions.on_prepare_space_recover.clone();
                    let revoke_existing = actions.revoke_existing_on_recover;
                    let toggle_revoke_cb = actions.on_toggle_revoke_existing.clone();
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(pal.border)
                        .shadow(shadow_card_rest(&pal))
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(s.devices_recover_hint),
                        )
                        .when_some(loc_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .when_some(words_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .child(
                            Checkbox::new(("dev-recover-revoke", id_seed))
                                .checked(revoke_existing)
                                .label(s.devices_recover_revoke_label)
                                .on_click(move |checked, window, cx| {
                                    if let Some(ref cb) = toggle_revoke_cb {
                                        cb(*checked, window, cx);
                                    }
                                }),
                        )
                        .child(
                            div().flex().justify_end().child(
                                UiButton::new(("dev-onboard-recover", id_seed))
                                    .primary()
                                    .medium()
                                    .label(s.devices_recover_btn)
                                    .on_click(move |_, window, cx| {
                                        let loc = loc_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().to_string())
                                            .unwrap_or_default();
                                        let words = words_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().to_string())
                                            .unwrap_or_default();
                                        let name = name_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().trim().to_string())
                                            .filter(|s| !s.is_empty());
                                        if let Some(ref cb) = recover_cb {
                                            cb(loc, words, name, revoke_existing, window, cx);
                                        }
                                    }),
                            ),
                        )
                }
            };

            body = body.child(tabs_row).child(tab_content);
        } else {
            // Bound space summary + quota (pinned above scroll list so it never scrolls away)
            pinned_top_items.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border)
                    .shadow(shadow_card_rest(&pal))
                    .text_xs()
                    .font_features(tnum_features())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(format!(
                                "{}：{}",
                                if is_zh { "空间" } else { "Space" },
                                state.space_id.as_deref().unwrap_or(if is_zh {
                                    "本地模式"
                                } else {
                                    "Local only"
                                })
                            )),
                    )
                    .when_some(state.space_locator.as_ref(), |d, loc| {
                        d.child(
                            div()
                                .font_family(mono_font.clone())
                                .text_color(pal.text_muted)
                                .child(loc.clone()),
                        )
                    })
                    .when_some(state.space_quota.as_ref(), |d, q| {
                        d.child(div().text_color(pal.text_secondary).child(if is_zh {
                            format!(
                                "活跃设备 {} / {} · 笔记日志 {} · 云端剪贴板 {}",
                                q.active_devices,
                                q.max_devices
                                    .map(|m| m.to_string())
                                    .unwrap_or_else(|| "不限".to_string()),
                                format_bytes(q.ops_bytes_used),
                                format_bytes(q.clip_bytes_used),
                            )
                        } else {
                            format!(
                                "Active {} / {} · Ops {} · Clip {}",
                                q.active_devices,
                                q.max_devices
                                    .map(|m| m.to_string())
                                    .unwrap_or_else(|| "∞".to_string()),
                                format_bytes(q.ops_bytes_used),
                                format_bytes(q.clip_bytes_used),
                            )
                        }))
                    })
                    .into_any_element(),
            );

            // Add device bar (pinned above scroll list)
            if let Some(add_cb) = actions.on_prepare_add_device.clone() {
                let name_ent = actions.device_name_input.clone();
                pinned_top_items.push(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(name_ent.as_ref(), |d, inp| {
                            d.child(div().flex_1().min_w_0().child(Input::new(inp)))
                        })
                        .child(
                            UiButton::new(("dev-add-device", id_seed))
                                .primary()
                                .medium()
                                .icon(IconName::Plus)
                                .label(s.devices_add_btn)
                                .on_click(move |_, window, cx| {
                                    let dev_name = name_ent
                                        .as_ref()
                                        .map(|e| e.read(cx).value().trim().to_string())
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or_else(|| "New Device".to_string());
                                    add_cb(dev_name, "read+clip".to_string(), window, cx);
                                }),
                        )
                        .into_any_element(),
                );
            }

            // Transient QR / Pairing code / 24-word recovery secret card (with wipe button)
            if state.transient_recovery_words.is_some()
                || state.active_qr_svg.is_some()
                || state.active_pairing_code.is_some()
            {
                let clear_cb = actions.on_clear_transient_secrets.clone();
                let mut sec_card = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.amber_soft)
                    .border_1()
                    .border_color(pal.vault_border)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.amber)
                                    .child(s.devices_ephemeral_notice),
                            )
                            .child(
                                UiButton::new(("dev-wipe-sec", id_seed))
                                    .danger_ghost()
                                    .compact()
                                    .label(s.devices_wipe_now)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = clear_cb {
                                            cb(window, cx);
                                        }
                                    }),
                            ),
                    );

                if let Some(ref qr_svg) = state.active_qr_svg
                    && let Ok(rendered_qr) = rasterize_svg_to_render_image(qr_svg.as_str(), 220)
                {
                    sec_card = sec_card.child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .p_2()
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(pal.image_outline)
                            .bg(pal.bg_card)
                            .child(img(rendered_qr.image).w(px(160.0)).h(px(160.0))),
                    );
                }
                if let Some(ref code) = state.active_pairing_code {
                    let copy_code = code.as_str().to_string();
                    sec_card = sec_card.child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .p_2()
                            .rounded(px(7.0))
                            .bg(pal.bg_card)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(pal.text)
                                    .child(code.as_str().to_string()),
                            )
                            .child(
                                UiButton::new(("dev-copy-pair", id_seed))
                                    .secondary()
                                    .compact()
                                    .icon(IconName::Copy)
                                    .label(s.common_copy)
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(copy_code.clone()));
                                    }),
                            ),
                    );
                }
                if let Some(ref words) = state.transient_recovery_words {
                    let copy_words = words.as_str().to_string();
                    sec_card = sec_card.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .p_2p5()
                            .rounded(px(7.0))
                            .bg(pal.bg_card)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(pal.text)
                                    .child(words.as_str().to_string()),
                            )
                            .child(
                                div().w_full().flex().justify_end().child(
                                    UiButton::new(("dev-copy-words", id_seed))
                                        .secondary()
                                        .compact()
                                        .icon(IconName::Copy)
                                        .label(s.devices_copy_recovery_words)
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_words.clone(),
                                            ));
                                        }),
                                ),
                            ),
                    );
                }
                body = body.child(sec_card);
            }

            // Device list: separate active devices from collapsible revoked devices (matching Web)
            let devices = state.parsed_devices();
            let (revoked_devs, active_devs): (Vec<_>, Vec<_>) = devices
                .into_iter()
                .partition(|d| d.revoked_at_ms.is_some() || d.status == "revoked");
            if active_devs.is_empty() && revoked_devs.is_empty() {
                body = body.child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(s.devices_empty_title))
                            .description(EmptyDescription::new().child(s.devices_empty_desc)),
                    ),
                );
            } else {
                let render_dev_row = |idx: usize, dev: DeviceInfoDto, is_revoked: bool| {
                    let revoke_cb = actions.on_prepare_revoke_device.clone();
                    let dev_id = dev.device_id.clone();
                    let reason = if state.revoke_reason.is_empty() {
                        "retired".to_string()
                    } else {
                        state.revoke_reason.clone()
                    };
                    let confirm_self = state.revoke_confirm_self || dev.is_current;
                    let seen_label = dev
                        .last_seen_at_ms
                        .map(|ms| format_relative_time_ms(ms, is_zh))
                        .unwrap_or_default();
                    let status_text = if is_revoked {
                        if is_zh {
                            "已移除".to_string()
                        } else {
                            "Revoked".to_string()
                        }
                    } else if dev.online {
                        if seen_label.is_empty() {
                            if is_zh {
                                "在线".to_string()
                            } else {
                                "Online".to_string()
                            }
                        } else if is_zh {
                            format!("在线 · {seen_label}")
                        } else {
                            format!("Online · {seen_label}")
                        }
                    } else if !seen_label.is_empty() {
                        if is_zh {
                            format!("离线 · {seen_label}")
                        } else {
                            format!("Offline · {seen_label}")
                        }
                    } else if is_zh {
                        "离线".to_string()
                    } else {
                        "Offline".to_string()
                    };
                    let (dot_color, dot_halo) = if is_revoked {
                        (pal.red, pal.red.alpha(0.22))
                    } else if dev.online {
                        (pal.green, pal.green.alpha(0.24))
                    } else {
                        (pal.text_muted, transparent_black())
                    };

                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .p_3()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(if dev.is_current {
                            pal.border_focus
                        } else {
                            pal.border
                        })
                        .shadow(if dev.is_current {
                            shadow_card_focus(&pal)
                        } else {
                            shadow_card_rest(&pal)
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(ui_status_dot(dot_color, dot_halo))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text)
                                                .child(dev.device_name.clone()),
                                        )
                                        .when(dev.is_current, |d| {
                                            d.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(5.0))
                                                    .bg(pal.accent_soft)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.accent)
                                                    .child(if is_zh {
                                                        "当前设备"
                                                    } else {
                                                        "This device"
                                                    }),
                                            )
                                        })
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded(px(5.0))
                                                .bg(pal.bg_inset)
                                                .font_family(mono_font.clone())
                                                .text_color(pal.text_muted)
                                                .child(dev.scope.clone()),
                                        ),
                                )
                                .when_else(
                                    !is_revoked,
                                    |d| {
                                        d.child(
                                            UiButton::new(SharedString::from(format!(
                                                "dev-revoke-{id_seed}-{idx}"
                                            )))
                                            .danger()
                                            .compact()
                                            .label(if is_zh { "移除" } else { "Remove" })
                                            .on_click(
                                                move |_, window, cx| {
                                                    if let Some(ref cb) = revoke_cb {
                                                        cb(
                                                            dev_id.clone(),
                                                            reason.clone(),
                                                            confirm_self,
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                },
                                            ),
                                        )
                                    },
                                    |d| d,
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .font_features(tnum_features())
                                .child(
                                    div()
                                        .font_family(mono_font.clone())
                                        .text_color(pal.text_muted)
                                        .child(short_id(&dev.device_id).to_string()),
                                )
                                .child(
                                    div()
                                        .text_color(if is_revoked {
                                            pal.red
                                        } else if dev.online {
                                            pal.green
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(status_text),
                                ),
                        )
                };

                for (idx, dev) in active_devs.into_iter().enumerate() {
                    body = body.child(render_dev_row(idx, dev, false));
                }
                if !revoked_devs.is_empty() {
                    let rev_count = revoked_devs.len();
                    let toggle_rev = actions.on_toggle_show_revoked.clone();
                    let expanded = state.show_revoked;
                    body = body.child(
                        div().w_full().pt_1().child(
                            UiButton::new(("dev-toggle-revoked", id_seed))
                                .ghost()
                                .compact()
                                .label(if is_zh {
                                    format!("{} 已移除设备 ({rev_count})", if expanded { "▾" } else { "▸" })
                                } else {
                                    format!(
                                        "{} Revoked devices ({rev_count})",
                                        if expanded { "▾" } else { "▸" }
                                    )
                                })
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = toggle_rev {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                    );
                    if expanded {
                        for (r_idx, dev) in revoked_devs.into_iter().enumerate() {
                            body = body.child(render_dev_row(1000 + r_idx, dev, true));
                        }
                    }
                }
            }
        }

        let has_top_section =
            upgrade_card.is_some() || pending_confirm_card.is_some() || !pinned_top_items.is_empty();
        let top_section = has_top_section.then(|| {
            let mut s_div = div()
                .w_full()
                .px_5()
                .pt_4()
                .pb_2()
                .flex()
                .flex_col()
                .gap_2p5();
            if let Some(c) = upgrade_card {
                s_div = s_div.child(c);
            }
            if let Some(c) = pending_confirm_card {
                s_div = s_div.child(c);
            }
            for item in pinned_top_items {
                s_div = s_div.child(item);
            }
            s_div
        });

        div()
            .debug_selector(|| "devices-panel".to_string())
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .when_some(top_section, |d, sec| d.child(sec))
            .child(
                div()
                    .id(("dev-scroll", id_seed))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .w_full()
                            .px_5()
                            .when(has_top_section, |d| d.pt_1())
                            .when(!has_top_section, |d| d.pt_4())
                            .pb_5()
                            .child(body),
                    ),
            )
            .into_any_element()
    }
}
