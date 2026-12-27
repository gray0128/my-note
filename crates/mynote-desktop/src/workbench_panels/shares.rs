//! Shares Manager modal panel (`Links` list with Sync / Destroy-All + `Cloudflare` target setup).

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Entity, FontWeight, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    Window, div, px,
};
use mynote_core::share::{ShareLifecycleStatus, ShareProtectionMode, ShareStorageBackend, ShareTtlPreset};
use zeroize::{Zeroize, Zeroizing};

use crate::prefs::Locale;
use crate::protocol::{BlockShareDto, ShareTargetDto, SharesSnapshotDto};
use crate::theme::{EditorialPalette, tnum_features};
use crate::ui::{
    ActionTone, R_INSET, R_PILL, UiButton, ui_close_button, ui_segmented_item, ui_segmented_track,
    ui_status_dot,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SharesManagerTab {
    #[default]
    Links,
    Cloudflare,
}

pub struct SharesPanelState {
    pub locale: Locale,
    pub tab: SharesManagerTab,
    pub shares: Vec<BlockShareDto>,
    pub targets: Vec<ShareTargetDto>,
    pub active_counts_by_block: BTreeMap<String, usize>,
    pub sync_enabled: bool,
    pub loading: bool,
    pub busy: bool,
    pub destroy_all_armed: bool,
    pub resync_password_share_id: Option<String>,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
    // ShareBlock creation modal draft state
    pub create_mode: ShareProtectionMode,
    pub create_ttl: ShareTtlPreset,
    pub create_storage_backend: ShareStorageBackend,
    pub create_target_profile_id: Option<String>,
    pub vault_export_confirmed: bool,
    /// Transient `#k=<master_key>` full URL held strictly in RAM; zeroized on close / Vault lock!
    pub just_created_full_url: Option<Zeroizing<String>>,
    pub just_created_is_tier2: bool,
    // Cloudflare target setup state
    pub target_storage_backend: ShareStorageBackend,
    // Persistent IME-safe input entities (created once at init)
    pub password_input: Option<Entity<InputState>>,
    pub resync_pwd_input: Option<Entity<InputState>>,
    pub cf_label_input: Option<Entity<InputState>>,
    pub cf_endpoint_input: Option<Entity<InputState>>,
    pub cf_token_input: Option<Entity<InputState>>,
    pub cf_import_code_input: Option<Entity<InputState>>,
}

impl Default for SharesPanelState {
    fn default() -> Self {
        Self {
            locale: Locale::ZhCn,
            tab: SharesManagerTab::Links,
            shares: Vec::new(),
            targets: Vec::new(),
            active_counts_by_block: BTreeMap::new(),
            sync_enabled: false,
            loading: false,
            busy: false,
            destroy_all_armed: false,
            resync_password_share_id: None,
            status_message: None,
            error_message: None,
            create_mode: ShareProtectionMode::SecretLink,
            create_ttl: ShareTtlPreset::SevenDays,
            create_storage_backend: ShareStorageBackend::Auto,
            create_target_profile_id: None,
            vault_export_confirmed: false,
            just_created_full_url: None,
            just_created_is_tier2: false,
            target_storage_backend: ShareStorageBackend::Auto,
            password_input: None,
            resync_pwd_input: None,
            cf_label_input: None,
            cf_endpoint_input: None,
            cf_token_input: None,
            cf_import_code_input: None,
        }
    }
}

impl SharesPanelState {
    pub fn apply_snapshot(&mut self, snap: SharesSnapshotDto) {
        self.shares = snap.shares;
        self.targets = snap.targets;
        self.active_counts_by_block = snap.active_counts_by_block;
        self.loading = false;
        let still_exists = self
            .create_target_profile_id
            .as_deref()
            .is_some_and(|id| self.targets.iter().any(|t| t.profile_id == id));
        if !still_exists {
            self.create_target_profile_id = self
                .targets
                .iter()
                .find(|t| t.is_default)
                .or_else(|| self.targets.first())
                .map(|t| t.profile_id.clone());
        }
    }

    pub fn active_total(&self) -> usize {
        self.active_counts_by_block.values().sum()
    }

    pub fn zeroize_transient_url(&mut self) {
        if let Some(mut url) = self.just_created_full_url.take() {
            url.zeroize();
        }
        self.just_created_is_tier2 = false;
        self.vault_export_confirmed = false;
        self.destroy_all_armed = false;
        self.resync_password_share_id = None;
    }
}

#[derive(Clone, Default)]
pub struct SharesManagerActions {
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_switch_tab: Option<Rc<dyn Fn(SharesManagerTab, &mut Window, &mut App)>>,
    pub on_refresh: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_sweep: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_destroy_all_click: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_copy_url: Option<Rc<dyn Fn(String, ShareProtectionMode, &mut Window, &mut App)>>,
    pub on_sync_share: Option<Rc<dyn Fn(String, ShareProtectionMode, &mut Window, &mut App)>>,
    pub on_confirm_resync_password: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_cancel_resync_password: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_revoke: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_purge: Option<Rc<dyn Fn(String, bool, &mut Window, &mut App)>>,
    pub on_select_target_storage: Option<Rc<dyn Fn(ShareStorageBackend, &mut Window, &mut App)>>,
    pub on_save_target: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_test_target: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_delete_target: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_export_target_code: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_import_target_code: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

fn format_expiry_badge(expires_at_ms: Option<i64>, is_zh: bool) -> String {
    match expires_at_ms {
        None => {
            if is_zh {
                "永久".to_string()
            } else {
                "Never".to_string()
            }
        }
        Some(ts) => {
            let secs = (ts.max(0) / 1000) as u64;
            let days = secs / 86_400;
            let z = days as i64 + 719_468;
            let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
            let doe = (z - era * 146_097) as u64;
            let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
            let y = yoe as i64 + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let year = if m <= 2 { y + 1 } else { y };
            format!("{year:04}-{m:02}-{d:02}")
        }
    }
}

pub fn render_shares_manager_panel(
    state: &SharesPanelState,
    actions: SharesManagerActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let is_zh = state.locale == Locale::ZhCn;
    let close_cb = actions.on_close.clone();
    let tab_links = actions.on_switch_tab.clone();
    let tab_cf = actions.on_switch_tab.clone();
    let refresh_cb = actions.on_refresh.clone();
    let sweep_cb = actions.on_sweep.clone();
    let destroy_cb = actions.on_destroy_all_click.clone();
    let has_active = state.active_total() > 0;

    let header = div()
        .w_full()
        .px_5()
        .py_3p5()
        .border_b_1()
        .border_color(pal.border_subtle)
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(if is_zh { "分享管理" } else { "Shared Links" }),
                )
                .child(
                    ui_segmented_track(false, &pal)
                        .child(
                            ui_segmented_item(
                                "shares-tab-links",
                                format!(
                                    "{} ({})",
                                    if is_zh { "已分享链接" } else { "Links" },
                                    state.active_total()
                                ),
                                state.tab == SharesManagerTab::Links,
                                false,
                                &pal,
                            )
                            .on_click(move |_, win, cx| {
                                if let Some(ref cb) = tab_links {
                                    cb(SharesManagerTab::Links, win, cx);
                                }
                            }),
                        )
                        .child(
                            ui_segmented_item(
                                "shares-tab-cf",
                                if is_zh { "Cloudflare 配置" } else { "Cloudflare" },
                                state.tab == SharesManagerTab::Cloudflare,
                                false,
                                &pal,
                            )
                            .on_click(move |_, win, cx| {
                                if let Some(ref cb) = tab_cf {
                                    cb(SharesManagerTab::Cloudflare, win, cx);
                                }
                            }),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .when(state.tab == SharesManagerTab::Links, |el| {
                    el.when(has_active, |el| {
                        el.child(
                            UiButton::new("shares-destroy-all-btn")
                                .danger()
                                .compact()
                                .icon(IconName::Trash)
                                .label(if state.destroy_all_armed {
                                    if is_zh {
                                        "再次点击确认销毁"
                                    } else {
                                        "Confirm Destroy All"
                                    }
                                } else if is_zh {
                                    "销毁全部分享"
                                } else {
                                    "Destroy All"
                                })
                                .on_click(move |_, win, cx| {
                                    if let Some(ref cb) = destroy_cb {
                                        cb(win, cx);
                                    }
                                }),
                        )
                    })
                    .child(
                        UiButton::new("shares-sweep-btn")
                            .secondary()
                            .compact()
                            .icon(IconName::Clock)
                            .label(if is_zh { "清理过期" } else { "Sweep" })
                            .on_click(move |_, win, cx| {
                                if let Some(ref cb) = sweep_cb {
                                    cb(win, cx);
                                }
                            }),
                    )
                    .child(
                        UiButton::new("shares-refresh-btn")
                            .secondary()
                            .compact()
                            .icon(IconName::RefreshCw)
                            .tooltip(if is_zh { "刷新" } else { "Refresh" })
                            .on_click(move |_, win, cx| {
                                if let Some(ref cb) = refresh_cb {
                                    cb(win, cx);
                                }
                            }),
                    )
                })
                .child(ui_close_button(
                    "shares-close-btn",
                    if is_zh { "关闭" } else { "Close" },
                    move |_, win, cx| {
                        if let Some(ref cb) = close_cb {
                            cb(win, cx);
                        }
                    },
                )),
        );

    let feedback = div()
        .when_some(state.error_message.as_ref(), |el, msg| {
            el.child(
                div()
                    .mx_5()
                    .mt_3()
                    .px_3()
                    .py_2()
                    .rounded(px(R_INSET))
                    .border_1()
                    .border_color(pal.red)
                    .bg(pal.red_soft)
                    .text_xs()
                    .text_color(pal.red)
                    .child(msg.clone()),
            )
        })
        .when_some(state.status_message.as_ref(), |el, msg| {
            el.child(
                div()
                    .mx_5()
                    .mt_3()
                    .px_3()
                    .py_2()
                    .rounded(px(R_INSET))
                    .border_1()
                    .border_color(pal.border_subtle)
                    .bg(pal.bg_elev)
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .child(msg.clone()),
            )
        });

    let body = match state.tab {
        SharesManagerTab::Links => render_links_tab(state, &actions, &pal, is_zh),
        SharesManagerTab::Cloudflare => render_cloudflare_tab(state, &actions, &pal, is_zh),
    };

    div()
        .w_full()
        .h_full()
        .flex()
        .flex_col()
        .child(header)
        .child(feedback)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .px_5()
                .py_4()
                .child(body),
        )
        .into_any_element()
}

fn render_links_tab(
    state: &SharesPanelState,
    actions: &SharesManagerActions,
    pal: &EditorialPalette,
    is_zh: bool,
) -> AnyElement {
    if state.shares.is_empty() {
        return div()
            .w_full()
            .py_12()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .child(if is_zh {
                        "暂无已发布分享"
                    } else {
                        "No shared links yet"
                    }),
            )
            .child(div().text_xs().text_color(pal.text_muted).child(if is_zh {
                "在任意内容块的更多菜单中选择「分享内容块」即可发布到 Cloudflare"
            } else {
                "Open a block menu and select Share Block to publish via Cloudflare"
            }))
            .into_any_element();
    }

    let mut list = div().w_full().flex().flex_col().gap_2();
    for (idx, item) in state.shares.iter().enumerate() {
        let (status_label, status_color) = match item.status {
            ShareLifecycleStatus::Active => (if is_zh { "生效中" } else { "Active" }, pal.green),
            ShareLifecycleStatus::Revoking => (if is_zh { "待销毁" } else { "Pending destroy" }, pal.amber),
            ShareLifecycleStatus::Revoked => (if is_zh { "已销毁" } else { "Destroyed" }, pal.text_muted),
            ShareLifecycleStatus::Expired => (if is_zh { "已过期" } else { "Expired" }, pal.text_muted),
        };
        let mode_label = match item.protection_mode {
            ShareProtectionMode::SecretLink => {
                if is_zh {
                    "加密链接"
                } else {
                    "E2EE link"
                }
            }
            ShareProtectionMode::Password => {
                if is_zh {
                    "密码加密"
                } else {
                    "Password"
                }
            }
            ShareProtectionMode::Public => {
                if is_zh {
                    "公开网页"
                } else {
                    "Public"
                }
            }
        };
        let storage_label = if item.storage_backend == "s3" {
            "S3"
        } else {
            "CF R2"
        };
        let rev_label = format!("v{}", item.revision.max(1));

        let copy_cb = actions.on_copy_url.clone();
        let copy_id = item.share_id.clone();
        let copy_mode = item.protection_mode;
        let sync_cb = actions.on_sync_share.clone();
        let sync_id = item.share_id.clone();
        let sync_mode = item.protection_mode;
        let confirm_pwd_cb = actions.on_confirm_resync_password.clone();
        let confirm_pwd_id = item.share_id.clone();
        let cancel_pwd_cb = actions.on_cancel_resync_password.clone();
        let revoke_cb = actions.on_revoke.clone();
        let rev_id = item.share_id.clone();
        let purge_cb = actions.on_purge.clone();
        let purge_id = item.share_id.clone();
        let is_revoking = item.status == ShareLifecycleStatus::Revoking;
        let is_awaiting_pwd = state.resync_password_share_id.as_deref() == Some(item.share_id.as_str());

        list = list.child(
            div()
                .w_full()
                .p_3()
                .rounded(px(R_INSET))
                .border_1()
                .border_color(pal.border_subtle)
                .bg(pal.bg_elev)
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(ui_status_dot(status_color, status_color.opacity(0.22)))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text)
                                        .truncate()
                                        .child(item.title_preview.clone()),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(999.0))
                                        .bg(pal.bg_inset)
                                        .text_xs()
                                        .text_color(pal.text_secondary)
                                        .child(mode_label),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(999.0))
                                        .bg(pal.bg_inset)
                                        .text_xs()
                                        .text_color(pal.text_muted)
                                        .child(storage_label),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(999.0))
                                        .bg(pal.bg_inset)
                                        .text_xs()
                                        .font_features(tnum_features())
                                        .text_color(pal.text_muted)
                                        .child(rev_label),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .flex_shrink_0()
                                .when(item.status == ShareLifecycleStatus::Active, |el| {
                                    el.child(
                                        UiButton::new(("share-sync", idx))
                                            .secondary()
                                            .compact()
                                            .icon(IconName::RefreshCw)
                                            .label(if is_zh { "同步更新" } else { "Sync" })
                                            .on_click(move |_, win, cx| {
                                                if let Some(ref cb) = sync_cb {
                                                    cb(sync_id.clone(), sync_mode, win, cx);
                                                }
                                            }),
                                    )
                                })
                                .when(item.status == ShareLifecycleStatus::Active, |el| {
                                    el.child(
                                        UiButton::new(("share-copy", idx))
                                            .secondary()
                                            .compact()
                                            .icon(IconName::Copy)
                                            .label(if is_zh { "复制链接" } else { "Copy" })
                                            .on_click(move |_, win, cx| {
                                                if let Some(ref cb) = copy_cb {
                                                    cb(copy_id.clone(), copy_mode, win, cx);
                                                }
                                            }),
                                    )
                                })
                                .when(
                                    matches!(
                                        item.status,
                                        ShareLifecycleStatus::Active | ShareLifecycleStatus::Revoking
                                    ),
                                    |el| {
                                        el.child(
                                            UiButton::new(("share-revoke", idx))
                                                .danger()
                                                .compact()
                                                .label(if is_revoking {
                                                    if is_zh { "重试销毁" } else { "Retry" }
                                                } else if is_zh {
                                                    "取消分享"
                                                } else {
                                                    "Revoke"
                                                })
                                                .on_click(move |_, win, cx| {
                                                    if let Some(ref cb) = revoke_cb {
                                                        cb(rev_id.clone(), win, cx);
                                                    }
                                                }),
                                        )
                                    },
                                )
                                .when(
                                    matches!(
                                        item.status,
                                        ShareLifecycleStatus::Revoked | ShareLifecycleStatus::Expired
                                    ),
                                    |el| {
                                        el.child(
                                            UiButton::new(("share-purge", idx))
                                                .ghost()
                                                .compact()
                                                .icon(IconName::Trash)
                                                .tooltip(if is_zh { "清理记录" } else { "Remove record" })
                                                .on_click(move |_, win, cx| {
                                                    if let Some(ref cb) = purge_cb {
                                                        cb(purge_id.clone(), false, win, cx);
                                                    }
                                                }),
                                        )
                                    },
                                ),
                        ),
                )
                .when(is_awaiting_pwd, |el| {
                    el.child(
                        div()
                            .w_full()
                            .pt_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when_some(state.resync_pwd_input.as_ref(), |d, inp| {
                                d.child(div().flex_1().child(Input::new(inp)))
                            })
                            .child(
                                UiButton::new(("share-resync-pwd-go", idx))
                                    .tone(ActionTone::Primary)
                                    .compact()
                                    .label(if is_zh { "确认同步" } else { "Confirm Sync" })
                                    .on_click(move |_, win, cx| {
                                        if let Some(ref cb) = confirm_pwd_cb {
                                            cb(confirm_pwd_id.clone(), win, cx);
                                        }
                                    }),
                            )
                            .child(
                                UiButton::new(("share-resync-pwd-cancel", idx))
                                    .ghost()
                                    .compact()
                                    .label(if is_zh { "取消" } else { "Cancel" })
                                    .on_click(move |_, win, cx| {
                                        if let Some(ref cb) = cancel_pwd_cb {
                                            cb(win, cx);
                                        }
                                    }),
                            ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .text_xs()
                        .font_features(tnum_features())
                        .text_color(pal.text_muted)
                        .child(status_label)
                        .child(format!(
                            "{}: {}",
                            if is_zh { "到期" } else { "Expires" },
                            format_expiry_badge(item.expires_at_ms, is_zh)
                        ))
                        .child(item.public_url.clone()),
                )
                .when_some(item.last_error.as_ref(), |el, err| {
                    el.child(div().text_xs().text_color(pal.amber).child(err.clone()))
                }),
        );
    }
    list.into_any_element()
}

fn render_cloudflare_tab(
    state: &SharesPanelState,
    actions: &SharesManagerActions,
    pal: &EditorialPalette,
    is_zh: bool,
) -> AnyElement {
    let mut existing = div().w_full().flex().flex_col().gap_2();
    for (idx, tgt) in state.targets.iter().enumerate() {
        let test_cb = actions.on_test_target.clone();
        let del_cb = actions.on_delete_target.clone();
        let exp_cb = actions.on_export_target_code.clone();
        let tid = tgt.profile_id.clone();
        let eid = tgt.profile_id.clone();
        let did = tgt.profile_id.clone();
        let backend_lbl = match tgt.config.storage_backend {
            ShareStorageBackend::Auto => {
                if is_zh {
                    "自动"
                } else {
                    "Auto"
                }
            }
            ShareStorageBackend::CfR2 => "CF R2",
            ShareStorageBackend::S3 => "S3",
        };
        existing = existing.child(
            div()
                .w_full()
                .px_3()
                .py_2p5()
                .rounded(px(R_INSET))
                .border_1()
                .border_color(pal.border_subtle)
                .bg(pal.bg_elev)
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text)
                                .child(tgt.label.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .truncate()
                                .child(tgt.config.endpoint.clone()),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(999.0))
                                .bg(pal.bg_inset)
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(backend_lbl),
                        )
                        .when(tgt.is_default, |el| {
                            el.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(999.0))
                                    .bg(pal.accent_soft)
                                    .text_xs()
                                    .text_color(pal.accent)
                                    .child(if is_zh { "默认" } else { "Default" }),
                            )
                        })
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(999.0))
                                .bg(if tgt.has_publish_token {
                                    pal.bg_inset
                                } else {
                                    pal.amber_soft
                                })
                                .text_xs()
                                .text_color(if tgt.has_publish_token {
                                    pal.text_secondary
                                } else {
                                    pal.amber
                                })
                                .child(if tgt.has_publish_token {
                                    if is_zh { "Token 已存" } else { "Token saved" }
                                } else if is_zh {
                                    "缺少 Token"
                                } else {
                                    "Token missing"
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .flex_shrink_0()
                        .when(tgt.has_publish_token, |el| {
                            el.child(
                                UiButton::new(("cf-export", idx))
                                    .ghost()
                                    .compact()
                                    .icon(IconName::Copy)
                                    .label(if is_zh { "复制配置码" } else { "Copy Code" })
                                    .tooltip(if is_zh {
                                        "复制含 Worker 域名、存储方式与 Publish Token 的便携配置码（供离线或跨空间导入）"
                                    } else {
                                        "Copy portable setup code containing Worker URL, storage mode, and Publish Token (for offline or cross-space import)"
                                    })
                                    .on_click(move |_, win, cx| {
                                        if let Some(ref cb) = exp_cb {
                                            cb(eid.clone(), win, cx);
                                        }
                                    }),
                            )
                        })
                        .child(
                            UiButton::new(("cf-test", idx))
                                .secondary()
                                .compact()
                                .label(if is_zh { "测试连接" } else { "Test" })
                                .on_click(move |_, win, cx| {
                                    if let Some(ref cb) = test_cb {
                                        cb(tid.clone(), win, cx);
                                    }
                                }),
                        )
                        .child(
                            UiButton::new(("cf-del", idx))
                                .ghost()
                                .compact()
                                .icon(IconName::Trash)
                                .on_click(move |_, win, cx| {
                                    if let Some(ref cb) = del_cb {
                                        cb(did.clone(), win, cx);
                                    }
                                }),
                        ),
                ),
        );
    }

    let mut storage_track = ui_segmented_track(false, pal);
    for (b, lbl) in [
        (ShareStorageBackend::Auto, if is_zh { "自动" } else { "Auto" }),
        (ShareStorageBackend::CfR2, "CF R2"),
        (ShareStorageBackend::S3, if is_zh { "外部 S3" } else { "S3" }),
    ] {
        let cb = actions.on_select_target_storage.clone();
        storage_track = storage_track.child(
            ui_segmented_item(
                ("cf-storage", b as usize),
                lbl,
                state.target_storage_backend == b,
                false,
                pal,
            )
            .on_click(move |_, win, cx| {
                if let Some(ref f) = cb {
                    f(b, win, cx);
                }
            }),
        );
    }

    let save_cb = actions.on_save_target.clone();
    let import_cb = actions.on_import_target_code.clone();
    let field = |label: &'static str, input_opt: &Option<Entity<InputState>>| -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(pal.text_secondary).child(label))
            .when_some(input_opt.as_ref(), |el, inp| el.child(Input::new(inp)))
            .into_any_element()
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_4()
        .when(!state.targets.is_empty(), |el| el.child(existing))
        .child(
            div()
                .w_full()
                .p_4()
                .rounded(px(R_INSET))
                .border_1()
                .border_color(pal.border_subtle)
                .bg(pal.bg_card)
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text)
                                .child(if is_zh {
                                    "Cloudflare 分享发布服务（cloud-share）"
                                } else {
                                    "Cloudflare Share Worker (cloud-share)"
                                }),
                        )
                        .child(storage_track),
                )
                .child(div().text_xs().text_color(pal.text_muted).child(if is_zh {
                    if state.sync_enabled {
                        "填写你已提前部署好的 cloud-share Worker 域名与 Publish Token（不会自动创建域名或部署 Worker）。保存后将通过空间主密钥 E2EE 自动同步到你的其他已登录设备。"
                    } else {
                        "填写你已提前部署好的 cloud-share Worker 域名与 Publish Token（不会自动创建域名或部署 Worker）。"
                    }
                } else if state.sync_enabled {
                    "Enter an already-deployed cloud-share Worker URL and publish token (no auto-provisioning). Saved targets sync E2EE via your Space Master Key to other read-write devices."
                } else {
                    "Enter an already-deployed cloud-share Worker URL and publish token (no auto-provisioning)."
                }))
                .child(field(if is_zh { "显示名称" } else { "Label" }, &state.cf_label_input))
                .child(field(
                    if is_zh { "已部署的 Worker 域名（如 https://share.example.com）" } else { "Deployed Worker Endpoint (https://share.example.com)" },
                    &state.cf_endpoint_input,
                ))
                .child(field(
                    if is_zh { "Publish Token（首次必填，仅存系统钥匙串）" } else { "Publish Token (required on first save, OS Keyring only)" },
                    &state.cf_token_input,
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .pt_1()
                        .child(
                            UiButton::new("cf-save-btn")
                                .tone(ActionTone::Primary)
                                .label(if is_zh { "保存并设为默认" } else { "Save as Default" })
                                .on_click(move |_, win, cx| {
                                    if let Some(ref cb) = save_cb {
                                        cb(win, cx);
                                    }
                                }),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .p_4()
                .rounded(px(R_INSET))
                .border_1()
                .border_color(pal.border_subtle)
                .bg(pal.bg_elev)
                .flex()
                .flex_col()
                .gap_2p5()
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
                                .child(if is_zh {
                                    "配置码导入"
                                } else {
                                    "Import Setup Code"
                                }),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(R_PILL))
                                .bg(pal.bg_inset)
                                .text_xs()
                                .text_color(pal.text_muted)
                                .child(if is_zh { "可选" } else { "Optional" }),
                        ),
                )
                .child(div().text_xs().text_color(pal.text_muted).child(if is_zh {
                    if state.sync_enabled {
                        "同空间已登录桌面设备会自动通过 E2EE 同步分享配置，通常无需手动导入。如需在离线/本机模式或不同空间复用同一分享服务，可在已配置设备点击上方「复制配置码」后粘贴到此处导入（配置码含 Publish Token，请妥善保管）。"
                    } else {
                        "配置码包含已部署的 Worker 域名、存储方式与 Publish Token。可在已配置设备点击上方「复制配置码」后粘贴到此处一键导入（含发布令牌，请妥善保管，切勿公开分享）。"
                    }
                } else if state.sync_enabled {
                    "Read-write devices in the same space sync share targets automatically via E2EE. Use a setup code only for offline/local-only devices or reusing the same Worker across spaces: click Copy Code on a configured device and paste it here (contains your Publish Token — keep it private)."
                } else {
                    "A setup code bundles the Worker endpoint, storage mode, and Publish Token. Click Copy Code on a configured device and paste it here to import in one step (contains your Publish Token — keep it private)."
                }))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(state.cf_import_code_input.as_ref(), |el, inp| {
                            el.child(div().flex_1().min_w_0().child(Input::new(inp)))
                        })
                        .child(
                            UiButton::new("cf-import-code-btn")
                                .secondary()
                                .medium()
                                .label(if is_zh { "导入配置码" } else { "Import Code" })
                                .on_click(move |_, win, cx| {
                                    if let Some(ref cb) = import_cb {
                                        cb(win, cx);
                                    }
                                }),
                        ),
                ),
        )
        .into_any_element()
}
