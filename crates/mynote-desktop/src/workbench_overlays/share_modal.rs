//! `ShareBlock` modal (`560px`) for publishing snapshot shares to Cloudflare (`cloud-share`).

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window, div,
    px,
};
use mynote_core::share::{ShareProtectionMode, ShareStorageBackend, ShareTtlPreset};

use crate::prefs::Locale;
use crate::theme::EditorialPalette;
use crate::ui::{ActionTone, R_INSET, UiButton, ui_close_button, ui_segmented_item, ui_segmented_track};
use crate::workbench_panels::SharesPanelState;

#[derive(Clone, Default)]
pub struct ShareBlockActions {
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_set_mode: Option<Rc<dyn Fn(ShareProtectionMode, &mut Window, &mut App)>>,
    pub on_set_ttl: Option<Rc<dyn Fn(ShareTtlPreset, &mut Window, &mut App)>>,
    pub on_set_storage: Option<Rc<dyn Fn(ShareStorageBackend, &mut Window, &mut App)>>,
    pub on_select_target: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_toggle_vault_confirm: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_open_cloudflare: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_submit: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_copy_created: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
}

pub fn render_share_block_modal(
    block_is_locked: bool,
    state: &SharesPanelState,
    actions: ShareBlockActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let is_zh = state.locale == Locale::ZhCn;
    let close_cb = actions.on_close.clone();
    let mode_cb_s = actions.on_set_mode.clone();
    let mode_cb_p = actions.on_set_mode.clone();
    let mode_cb_u = actions.on_set_mode.clone();
    let submit_cb = actions.on_submit.clone();
    let open_cf_cb = actions.on_open_cloudflare.clone();
    let open_cf_cb2 = actions.on_open_cloudflare.clone();
    let vault_cb = actions.on_toggle_vault_confirm.clone();
    let has_target = !state.targets.is_empty();

    let mut ttl_track = ui_segmented_track(false, &pal);
    for (preset, lbl) in [
        (ShareTtlPreset::OneHour, if is_zh { "1 小时" } else { "1h" }),
        (ShareTtlPreset::OneDay, if is_zh { "24 小时" } else { "24h" }),
        (ShareTtlPreset::SevenDays, if is_zh { "7 天" } else { "7d" }),
        (ShareTtlPreset::ThirtyDays, if is_zh { "30 天" } else { "30d" }),
        (ShareTtlPreset::Never, if is_zh { "永久" } else { "Never" }),
    ] {
        let cb = actions.on_set_ttl.clone();
        ttl_track = ttl_track.child(
            ui_segmented_item(
                ("share-ttl", preset as usize),
                lbl,
                state.create_ttl == preset,
                false,
                &pal,
            )
            .on_click(move |_, win, cx| {
                if let Some(ref f) = cb {
                    f(preset, win, cx);
                }
            }),
        );
    }

    let mut storage_track = ui_segmented_track(false, &pal);
    for (backend, lbl) in [
        (ShareStorageBackend::Auto, if is_zh { "默认" } else { "Auto" }),
        (ShareStorageBackend::CfR2, "CF R2"),
        (ShareStorageBackend::S3, if is_zh { "外部 S3" } else { "S3" }),
    ] {
        let cb = actions.on_set_storage.clone();
        storage_track = storage_track.child(
            ui_segmented_item(
                ("share-storage", backend as usize),
                lbl,
                state.create_storage_backend == backend,
                false,
                &pal,
            )
            .on_click(move |_, win, cx| {
                if let Some(ref f) = cb {
                    f(backend, win, cx);
                }
            }),
        );
    }

    let mut target_row = div().flex().flex_wrap().items_center().gap_1p5();
    for (idx, t) in state.targets.iter().enumerate() {
        let selected = state.create_target_profile_id.as_deref() == Some(t.profile_id.as_str());
        let pid = t.profile_id.clone();
        let cb = actions.on_select_target.clone();
        target_row = target_row.child(
            UiButton::new(("share-target-pick", idx))
                .secondary()
                .compact()
                .when(selected, |b| b.label(format!("• {}", t.label)))
                .when(!selected, |b| b.label(t.label.clone()))
                .on_click(move |_, win, cx| {
                    if let Some(ref f) = cb {
                        f(pid.clone(), win, cx);
                    }
                }),
        );
    }
    target_row = target_row.child(
        UiButton::new("share-open-cf")
            .ghost()
            .compact()
            .icon(IconName::Settings)
            .label(if is_zh { "配置 Cloudflare" } else { "Configure" })
            .on_click(move |_, win, cx| {
                if let Some(ref f) = open_cf_cb {
                    f(win, cx);
                }
            }),
    );

    let can_submit = has_target && !state.busy && (!block_is_locked || state.vault_export_confirmed);

    div()
        .w_full()
        .p_5()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(if is_zh { "发布内容块到 Cloudflare" } else { "Share via Cloudflare" }),
                )
                .child(ui_close_button(
                    "share-modal-close",
                    if is_zh { "关闭" } else { "Close" },
                    move |_, win, cx| {
                        if let Some(ref cb) = close_cb {
                            cb(win, cx);
                        }
                    },
                )),
        )
        .when(!has_target, |el| {
            el.child(
                div()
                    .w_full()
                    .p_3()
                    .rounded(px(R_INSET))
                    .border_1()
                    .border_color(pal.amber)
                    .bg(pal.amber_soft)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(pal.amber)
                            .child(if is_zh {
                                "尚未配置 Cloudflare 分享服务，请先填入 Worker 地址与 Publish Token。"
                            } else {
                                "No Cloudflare Share target configured yet. Add your Worker URL and Publish Token first."
                            }),
                    )
                    .child(
                        UiButton::new("share-empty-setup-cf")
                            .secondary()
                            .compact()
                            .label(if is_zh { "前往配置" } else { "Setup" })
                            .on_click(move |_, win, cx| {
                                if let Some(ref f) = open_cf_cb2 {
                                    f(win, cx);
                                }
                            }),
                    ),
            )
        })
        .when_some(state.just_created_full_url.as_ref(), |el, url_z| {
            let full_url = url_z.as_str().to_string();
            let copy_cb = actions.on_copy_created.clone();
            el.child(
                div()
                    .w_full()
                    .p_3()
                    .rounded(px(R_INSET))
                    .border_1()
                    .border_color(pal.green)
                    .bg(pal.green_soft)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.green)
                            .child(if is_zh {
                                "已同步到 Cloudflare 并复制完整分享链接（密钥片段不写入 SQLite）"
                            } else {
                                "Published to Cloudflare and copied link (#k= fragment is never stored in SQLite)"
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(pal.text)
                                    .truncate()
                                    .child(full_url.clone()),
                            )
                            .child(
                                UiButton::new("share-created-copy")
                                    .secondary()
                                    .compact()
                                    .icon(IconName::Copy)
                                    .label(if is_zh { "再次复制" } else { "Copy" })
                                    .on_click(move |_, win, cx| {
                                        if let Some(ref cb) = copy_cb {
                                            cb(full_url.clone(), win, cx);
                                        }
                                    }),
                            ),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(if is_zh { "保护方式" } else { "Protection" }),
                )
                .child(
                    ui_segmented_track(false, &pal)
                        .child(
                            ui_segmented_item(
                                "share-mode-secret",
                                if is_zh { "加密链接 (#k)" } else { "E2EE link (#k)" },
                                state.create_mode == ShareProtectionMode::SecretLink,
                                false,
                                &pal,
                            )
                            .on_click(move |_, win, cx| {
                                if let Some(ref cb) = mode_cb_s {
                                    cb(ShareProtectionMode::SecretLink, win, cx);
                                }
                            }),
                        )
                        .child(
                            ui_segmented_item(
                                "share-mode-password",
                                if is_zh { "密码双重加密" } else { "Password" },
                                state.create_mode == ShareProtectionMode::Password,
                                false,
                                &pal,
                            )
                            .on_click(move |_, win, cx| {
                                if let Some(ref cb) = mode_cb_p {
                                    cb(ShareProtectionMode::Password, win, cx);
                                }
                            }),
                        )
                        .when(!block_is_locked, |t| {
                            t.child(
                                ui_segmented_item(
                                    "share-mode-public",
                                    if is_zh { "公开网页" } else { "Public" },
                                    state.create_mode == ShareProtectionMode::Public,
                                    false,
                                    &pal,
                                )
                                .on_click(move |_, win, cx| {
                                    if let Some(ref cb) = mode_cb_u {
                                        cb(ShareProtectionMode::Public, win, cx);
                                    }
                                }),
                            )
                        }),
                ),
        )
        .when(state.create_mode == ShareProtectionMode::Password, |el| {
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(if is_zh { "访问密码" } else { "Share password" }),
                    )
                    .when_some(state.password_input.as_ref(), |d, inp| d.child(Input::new(inp))),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(if is_zh { "有效时长" } else { "Expiration" }),
                )
                .child(ttl_track),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(if is_zh { "文件存储平面" } else { "File storage plane" }),
                )
                .child(storage_track),
        )
        .when(has_target, |el| {
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(if is_zh { "Cloudflare 发布服务" } else { "Cloudflare target" }),
                    )
                    .child(target_row),
            )
        })
        .child(
            div()
                .w_full()
                .p_3()
                .rounded(px(R_INSET))
                .border_1()
                .border_color(if block_is_locked { pal.amber } else { pal.border_subtle })
                .bg(if block_is_locked { pal.amber_soft } else { pal.bg_elev })
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(if block_is_locked { pal.amber } else { pal.text_muted })
                        .child(if block_is_locked {
                            if is_zh {
                                "保险库内容块仅在客户端内存端到端加密后发布（禁止公开模式），Daemon 与云端全程不可见明文。"
                            } else {
                                "Vault blocks are sealed strictly in client RAM (Public mode disabled). Daemon and storage never see plaintext."
                            }
                        } else if is_zh {
                            "发布为快照链接，后续可在「分享管理」中点击「同步更新」覆盖原链接；取消分享立即物理销毁远端文件。"
                        } else {
                            "Publishes a snapshot URL. Click Sync Latest in Shares Manager to update in place; revoking physically destroys remote files."
                        }),
                )
                .when(block_is_locked, |el| {
                    el.child(
                        Checkbox::new("share-vault-confirm")
                            .checked(state.vault_export_confirmed)
                            .label(if is_zh {
                                "我已知晓此加密快照将离开保险库碎纸边界"
                            } else {
                                "I understand this encrypted snapshot leaves the Vault shred boundary"
                            })
                            .on_click(move |checked, win, cx| {
                                if let Some(ref cb) = vault_cb {
                                    cb(*checked, win, cx);
                                }
                            }),
                    )
                }),
        )
        .when_some(state.error_message.as_ref(), |el, msg| {
            el.child(
                div()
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
        .child(
            div()
                .w_full()
                .flex()
                .justify_end()
                .pt_1()
                .child(
                    UiButton::new("share-submit-btn")
                        .tone(ActionTone::Primary)
                        .disabled(!can_submit)
                        .label(if state.busy {
                            if is_zh { "正在同步到 Cloudflare..." } else { "Publishing..." }
                        } else if is_zh {
                            "发布并复制分享链接"
                        } else {
                            "Publish & Copy Link"
                        })
                        .on_click(move |_, win, cx| {
                            if let Some(ref cb) = submit_cb {
                                cb(win, cx);
                            }
                        }),
                ),
        )
        .into_any_element()
}
