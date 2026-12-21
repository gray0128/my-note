//! GPUI Desktop tests for the Devices & Sync update card, 426 banner, and upgrade confirm dialog.

use gpui_kit::component::Root;
use gpui_kit::size;
use gpui_kit::{AppContext as _, Context, IntoElement, ParentElement, Render, Styled, Window, div, px};
use mynote_desktop::prefs::{Locale, ThemePreference};
use mynote_desktop::protocol::{UpgradePrepareResponse, UpgradeStatusResponse};
use mynote_desktop::sync_engine::UpgradeGateState;
use mynote_desktop::workbench_overlays::render_upgrade_gate_banner;
use mynote_desktop::workbench_panels::{
    DevicesPanelActions, SpaceDevicePanelState, build_upgrade_confirm_alert_dialog,
    desktop_fallback_upgrade_command, render_devices_panel,
};

struct DevicesHarness {
    state: SpaceDevicePanelState,
}

impl Render for DevicesHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(680.0)).h(px(600.0)).child(render_devices_panel(
            400,
            &self.state,
            DevicesPanelActions::default(),
        ))
    }
}

struct BannerHarness {
    gate: UpgradeGateState,
    locale: Locale,
    cmd: String,
}

impl Render for BannerHarness {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(900.0)).child(render_upgrade_gate_banner(
            &self.gate,
            self.locale,
            &self.cmd,
            None,
            None,
            cx,
        ))
    }
}

#[gpui_kit::test]
async fn upgrade_card_visibility_respects_self_upgrade_capability_and_load_errors(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        mynote_desktop::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    // 1. Direct install with available update shows BOTH card and one-click CTA.
    let mut direct_state = SpaceDevicePanelState::default();
    direct_state.locale = Locale::ZhCn;
    direct_state.upgrade_gate = UpgradeGateState {
        update_available: true,
        latest_client_version: Some("0.7.18".to_string()),
        ..Default::default()
    };
    direct_state.upgrade_status = Some(UpgradeStatusResponse {
        current_version: "0.7.17".to_string(),
        latest_client_version: Some("0.7.18".to_string()),
        update_available: true,
        can_self_upgrade: true,
        recommended_command: desktop_fallback_upgrade_command().to_string(),
        verification_mode: "ed25519_sha256".to_string(),
        release_url: "https://github.com/gray0128/my-note/releases/tag/v0.7.18".to_string(),
        ..Default::default()
    });
    let (_, vcx1) = cx.add_window_view(|window, cx| {
        let v = cx.new(|_| DevicesHarness {
            state: direct_state.clone(),
        });
        Root::new(v, window, cx)
    });
    vcx1.simulate_resize(size(px(720.0), px(640.0)));
    vcx1.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        vcx1.debug_bounds("devices-upgrade-card").is_some(),
        "upgrade card must render when update_available is true"
    );
    assert!(
        vcx1.debug_bounds("devices-upgrade-now-btn").is_some(),
        "one-click update button must render when can_self_upgrade is true"
    );

    // 2. Homebrew-managed install with load_error (e.g. 426 / offline) still renders card,
    //    but hides the direct one-click button.
    direct_state.load_error = Some("426 CLIENT_UPGRADE_REQUIRED".to_string());
    direct_state.upgrade_gate.upgrade_required = true;
    direct_state.upgrade_gate.min_client_version = Some("0.7.18".to_string());
    if let Some(ref mut st) = direct_state.upgrade_status {
        st.can_self_upgrade = false;
        st.cannot_upgrade_reason = Some("Installed via Homebrew".to_string());
        st.recommended_command = "brew upgrade gray0128/tap/mynote".to_string();
        st.upgrade_required = true;
    }
    let (_, vcx2) = cx.add_window_view(|window, cx| {
        let v = cx.new(|_| DevicesHarness { state: direct_state });
        Root::new(v, window, cx)
    });
    vcx2.simulate_resize(size(px(720.0), px(640.0)));
    vcx2.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        vcx2.debug_bounds("devices-upgrade-card").is_some(),
        "upgrade card must remain visible even when devices list fails to load"
    );
    assert!(
        vcx2.debug_bounds("devices-upgrade-now-btn").is_none(),
        "one-click button must be hidden when installation is managed externally"
    );
}

#[gpui_kit::test]
async fn banner_and_confirm_dialog_render_in_both_locales(cx: &mut gpui_kit::TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        mynote_desktop::theme::apply_editorial_theme(ThemePreference::Dark, None, cx);
    });

    let cmd = desktop_fallback_upgrade_command();
    assert!(!cmd.contains("cargo install mynote-cli"));
    assert!(cmd.contains("install.sh") || cmd.contains("upgrade.ps1"));

    let (_, bvcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|_| BannerHarness {
            gate: UpgradeGateState {
                upgrade_required: true,
                min_client_version: Some("0.8.0".to_string()),
                latest_client_version: Some("0.8.1".to_string()),
                update_available: true,
            },
            locale: Locale::En,
            cmd: cmd.to_string(),
        });
        Root::new(v, window, cx)
    });
    bvcx.simulate_resize(size(px(960.0), px(200.0)));
    bvcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });

    cx.update(|cx| {
        let prep = UpgradePrepareResponse {
            confirm_nonce: "nonce-123".to_string(),
            current_version: "0.7.17".to_string(),
            target_version: "0.8.0".to_string(),
            verification_mode: "ed25519_sha256".to_string(),
            bin_dir: "/opt/homebrew/bin".to_string(),
            will_restart_daemon: true,
            will_restart_desktop: true,
            summary: "Upgrade v0.7.17 -> v0.8.0".to_string(),
            ..Default::default()
        };
        let _zh = build_upgrade_confirm_alert_dialog(
            prep.clone(),
            Locale::ZhCn,
            DevicesPanelActions::default(),
            cx,
        );
        let _en = build_upgrade_confirm_alert_dialog(prep, Locale::En, DevicesPanelActions::default(), cx);
    });
}
