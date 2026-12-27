//! Update card & explicit out-of-process upgrade controls rendered inside `DevicesPanelElement`.

use super::*;
use crate::protocol::UpgradeStatusResponse;

pub const DEFAULT_RELEASES_URL: &str = "https://github.com/gray0128/my-note/releases/latest";

/// Canonical out-of-process explicit upgrade command matching `mynote_cli::upgrade::platform_upgrade_command`.
pub fn desktop_fallback_upgrade_command() -> &'static str {
    if cfg!(target_os = "windows") {
        r#"powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\upgrade.ps1""#
    } else {
        "curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh"
    }
}

pub(super) fn render_upgrade_section(
    id_seed: u64,
    state: &SpaceDevicePanelState,
    actions: &DevicesPanelActions,
    pal: &EditorialPalette,
    mono_font: &SharedString,
) -> Option<AnyElement> {
    let s = t(state.locale);
    let is_zh = state.locale == crate::prefs::Locale::ZhCn;

    let status = state.upgrade_status.as_ref();
    let job = status.and_then(|st| st.job.as_ref());
    let active_job = job.is_some_and(|j| j.is_active());
    let has_failed_job = job.is_some_and(|j| j.phase == "failed");
    let current_ver = status
        .map(|st| st.current_version.as_str())
        .filter(|v| !v.is_empty())
        .or(state.daemon_version.as_deref())
        .unwrap_or(env!("CARGO_PKG_VERSION"));
    let has_succeeded_job = job.is_some_and(|j| {
        j.phase == "succeeded"
            && j.target_version.trim_start_matches('v') == current_ver.trim_start_matches('v')
    });
    let latest_ver = status
        .and_then(|st| st.latest_client_version.as_deref())
        .or(state.upgrade_gate.latest_client_version.as_deref())
        .filter(|v| !v.trim().is_empty());
    let min_ver = status
        .and_then(|st| st.min_client_version.as_deref())
        .or(state.upgrade_gate.min_client_version.as_deref())
        .filter(|v| !v.trim().is_empty());

    let upgrade_required =
        state.upgrade_gate.upgrade_required || status.is_some_and(|st| st.upgrade_required);
    let update_available =
        state.upgrade_gate.update_available || status.is_some_and(|st| st.update_available);
    let daemon_mismatch = state
        .daemon_version
        .as_deref()
        .is_some_and(|dv| dv != env!("CARGO_PKG_VERSION"));

    let show_full_card = upgrade_required
        || update_available
        || daemon_mismatch
        || active_job
        || has_failed_job
        || has_succeeded_job
        || state.upgrade_busy
        || state.upgrade_reconnecting
        || state.upgrade_error.is_some();

    if !show_full_card {
        return None;
    }

    let recommended_cmd = status
        .map(|st| st.recommended_command.as_str())
        .filter(|c| !c.trim().is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| desktop_fallback_upgrade_command().to_string());
    let release_url = status
        .map(|st| st.release_url.as_str())
        .filter(|u| !u.trim().is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            if let Some(lat) = latest_ver {
                format!(
                    "https://github.com/gray0128/my-note/releases/tag/v{}",
                    lat.trim_start_matches('v')
                )
            } else {
                DEFAULT_RELEASES_URL.to_string()
            }
        });

    let can_self_upgrade = status.is_some_and(|st| st.can_self_upgrade);
    let verify_badge = match status.map(|st| st.verification_mode.as_str()) {
        Some("ed25519_sha256") => s.sync_upgrade_verify_ed25519,
        _ => s.sync_upgrade_verify_sha256,
    };

    let (title_text, body_text, accent_color, border_color, badge_bg) = if state.upgrade_reconnecting {
        let target = job
            .map(|j| j.target_version.as_str())
            .or(latest_ver)
            .unwrap_or("?");
        (
            format_placeholders(s.sync_upgrade_installing, &[("target", target)]),
            s.sync_upgrade_reconnecting.to_string(),
            pal.accent,
            pal.accent.opacity(0.42),
            pal.accent_soft,
        )
    } else if active_job || state.upgrade_busy {
        let target = job
            .map(|j| j.target_version.as_str())
            .or(latest_ver)
            .unwrap_or("?");
        let msg = job
            .map(|j| j.message.as_str())
            .filter(|m| !m.is_empty())
            .unwrap_or(s.sync_upgrade_reconnecting);
        (
            format_placeholders(s.sync_upgrade_installing, &[("target", target)]),
            msg.to_string(),
            pal.accent,
            pal.accent.opacity(0.42),
            pal.accent_soft,
        )
    } else if has_failed_job || state.upgrade_error.is_some() {
        let err_msg = state
            .upgrade_error
            .as_deref()
            .or_else(|| job.and_then(|j| j.error.as_deref()))
            .or_else(|| job.map(|j| j.message.as_str()))
            .unwrap_or(s.sync_upgrade_failed);
        (
            s.sync_upgrade_failed.to_string(),
            err_msg.to_string(),
            pal.red,
            pal.red.opacity(0.45),
            pal.red_soft,
        )
    } else if has_succeeded_job && !update_available && !upgrade_required {
        let target = job.map(|j| j.target_version.as_str()).unwrap_or(current_ver);
        (
            format_placeholders(s.sync_upgrade_succeeded, &[("target", target)]),
            format!("v{current_ver}"),
            pal.green,
            pal.green.opacity(0.40),
            pal.green_soft,
        )
    } else if upgrade_required {
        let msg = match min_ver {
            Some(min) => format_placeholders(s.sync_upgrade_body, &[("min", min)]),
            None => s.sync_upgrade_body_no_min.to_string(),
        };
        (
            s.sync_upgrade_required.to_string(),
            msg,
            pal.red,
            pal.red.opacity(0.45),
            pal.red_soft,
        )
    } else if daemon_mismatch && !update_available {
        let dv = state.daemon_version.as_deref().unwrap_or("?");
        let msg = if is_zh {
            format!(
                "桌面端 (v{}) 与后台服务 (v{dv}) 版本不一致，请执行升级或重启后台服务。",
                env!("CARGO_PKG_VERSION")
            )
        } else {
            format!(
                "Desktop (v{}) and daemon (v{dv}) versions differ. Upgrade or restart the daemon.",
                env!("CARGO_PKG_VERSION")
            )
        };
        (
            if is_zh {
                "检测到版本不一致".to_string()
            } else {
                "Version Mismatch".to_string()
            },
            msg,
            pal.amber,
            pal.vault_border,
            pal.amber_soft,
        )
    } else {
        let lat = latest_ver.unwrap_or("?");
        (
            format_placeholders(s.sync_update_available_title, &[("latest", lat)]),
            format_placeholders(s.sync_update_available_body, &[("latest", lat)]),
            pal.accent,
            pal.accent.opacity(0.40),
            pal.accent_soft,
        )
    };

    let copy_cmd = recommended_cmd.clone();
    let copy_cb = actions.on_copy_upgrade_cmd.clone();
    let notes_url = release_url.clone();
    let notes_cb = actions.on_open_release_notes.clone();
    let prep_cb = actions.on_prepare_upgrade.clone();
    let target_for_prepare = latest_ver.map(ToOwned::to_owned);
    let busy_or_active = active_job || state.upgrade_busy || state.upgrade_reconnecting;

    let mut card = div()
        .debug_selector(|| "devices-upgrade-card".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(R_INSET))
        .bg(pal.bg_card)
        .border_1()
        .border_color(border_color)
        .shadow(shadow_card_rest(pal))
        .child(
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
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent_color)
                        .child(IconName::ArrowUp)
                        .child(title_text),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_features(tnum_features())
                        .when_some(
                            latest_ver.filter(|lat| {
                                !(has_succeeded_job
                                    && !update_available
                                    && !upgrade_required
                                    && *lat == current_ver)
                            }),
                            |el, lat| {
                                el.child(
                                    div()
                                        .font_family(mono_font.clone())
                                        .text_color(pal.text_muted)
                                        .child(format!("v{current_ver} -> v{lat}")),
                                )
                            },
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(5.0))
                                .bg(badge_bg)
                                .text_color(accent_color)
                                .font_weight(FontWeight::MEDIUM)
                                .child(verify_badge),
                        ),
                ),
        )
        .child(div().text_xs().text_color(pal.text_secondary).child(body_text));

    if let Some(reason) = status
        .and_then(|st: &UpgradeStatusResponse| st.cannot_upgrade_reason.as_deref())
        .filter(|r| !r.trim().is_empty() && !can_self_upgrade)
    {
        card = card.child(
            div()
                .text_xs()
                .text_color(pal.text_muted)
                .child(reason.to_string()),
        );
    }

    if let Some(log_path) = job.and_then(|j| j.log_path.as_deref()).filter(|_| has_failed_job) {
        card = card.child(
            div()
                .font_family(mono_font.clone())
                .text_xs()
                .text_color(pal.text_muted)
                .child(if is_zh {
                    format!("日志：{log_path}")
                } else {
                    format!("Log: {log_path}")
                }),
        );
    }

    let show_cmd_and_copy = !(has_succeeded_job
        && !update_available
        && !upgrade_required
        && !daemon_mismatch
        && !active_job
        && !has_failed_job
        && !state.upgrade_busy
        && !state.upgrade_reconnecting
        && state.upgrade_error.is_none());

    card = card
        .when(show_cmd_and_copy, |c| {
            c.child(
                div()
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(7.0))
                    .bg(pal.bg_inset)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .font_family(mono_font.clone())
                    .text_xs()
                    .text_color(pal.text)
                    .child(recommended_cmd),
            )
        })
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_end()
                .gap_1p5()
                .child(
                    UiButton::new(("dev-upg-notes", id_seed))
                        .ghost()
                        .compact()
                        .icon(IconName::BookOpen)
                        .label(s.sync_release_notes_btn)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = notes_cb {
                                cb(notes_url.clone(), window, cx);
                            } else {
                                cx.open_url(&notes_url);
                            }
                        }),
                )
                .when(show_cmd_and_copy, |row| {
                    row.child(
                        UiButton::new(("dev-upg-copy", id_seed))
                            .debug_selector(|| "devices-upgrade-copy-btn".to_string())
                            .secondary()
                            .compact()
                            .icon(IconName::Copy)
                            .label(s.sync_copy_upgrade_cmd)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = copy_cb {
                                    cb(copy_cmd.clone(), window, cx);
                                } else {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy_cmd.clone()));
                                }
                            }),
                    )
                })
                .when(
                    can_self_upgrade && (update_available || upgrade_required) && !busy_or_active,
                    |row| {
                        let tone = if upgrade_required {
                            ActionTone::DangerSolid
                        } else {
                            ActionTone::Primary
                        };
                        row.child(
                            UiButton::new(("dev-upg-now", id_seed))
                                .debug_selector(|| "devices-upgrade-now-btn".to_string())
                                .tone(tone)
                                .compact()
                                .icon(IconName::ArrowUp)
                                .label(s.sync_upgrade_now_btn)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = prep_cb {
                                        cb(target_for_prepare.clone(), window, cx);
                                    }
                                }),
                        )
                    },
                ),
        );

    Some(card.into_any_element())
}
