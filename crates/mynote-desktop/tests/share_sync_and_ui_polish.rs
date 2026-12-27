use gpui_kit::{
    Context, Hsla, IntoElement, ParentElement, Render, Rgba, Styled, TestAppContext, Window, div,
};
use mynote_core::share::{ShareDriverKind, ShareLifecycleStatus, ShareProtectionMode, ShareStorageBackend};
use mynote_desktop::prefs::{Locale, ThemePalette, ThemePreference};
use mynote_desktop::protocol::{
    BlockShareDto, ShareTargetConfigDto, ShareTargetDto, SharesSnapshotDto, SpaceQuotaDto,
    UpgradeJobStatusDto, UpgradeStatusResponse,
};
use mynote_desktop::theme::{EditorialPalette, apply_desktop_theme};
use mynote_desktop::ui::{ui_keycap, ui_keycap_pill};
use mynote_desktop::workbench_panels::{
    DevicesPanelActions, SharesManagerActions, SharesManagerTab, SharesPanelState, SpaceDevicePanelState,
    render_devices_panel, render_shares_manager_panel,
};

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn rel_lum(c: Hsla) -> f32 {
    let r = Rgba::from(c);
    0.2126 * srgb_to_linear(r.r) + 0.7152 * srgb_to_linear(r.g) + 0.0722 * srgb_to_linear(r.b)
}

fn contrast(fg: Hsla, bg: Hsla) -> f32 {
    let (hi, lo) = {
        let a = rel_lum(fg);
        let b = rel_lum(bg);
        if a >= b { (a, b) } else { (b, a) }
    };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn keycap_ink_meets_wcag_aa_across_all_four_palettes() {
    for style in [ThemePalette::EditorialWarm, ThemePalette::QuartzCool] {
        for is_dark in [false, true] {
            let pal = EditorialPalette::for_style(style, is_dark);
            let bg = if is_dark { pal.bg_hover } else { pal.bg_inset };
            let ratio = contrast(pal.text_muted, bg);
            assert!(
                ratio >= 4.5,
                "keycap text_muted on bg failed WCAG AA ({ratio:.2}:1) for {style:?} dark={is_dark}"
            );
        }
    }
}

struct SharesHost {
    state: SharesPanelState,
}

impl Render for SharesHost {
    fn render(&mut self, _win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().w_full().h_full().child(render_shares_manager_panel(
            &self.state,
            SharesManagerActions::default(),
            cx,
        ))
    }
}

struct DevicesHost {
    state: SpaceDevicePanelState,
}

impl Render for DevicesHost {
    fn render(&mut self, _win: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w_full().h_full().child(render_devices_panel(
            42,
            &self.state,
            DevicesPanelActions::default(),
        ))
    }
}

#[gpui_kit::test]
async fn devices_shares_and_keycaps_render_headless_across_palettes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for (pref, style) in [
        (ThemePreference::Light, ThemePalette::EditorialWarm),
        (ThemePreference::Dark, ThemePalette::QuartzCool),
    ] {
        cx.update(|app| apply_desktop_theme(pref, style, None, app));

        // Shares manager: Links (active + revoked) and Cloudflare (sync on/off, zh/en).
        for (locale, tab, sync_enabled) in [
            (Locale::ZhCn, SharesManagerTab::Links, true),
            (Locale::ZhCn, SharesManagerTab::Cloudflare, true),
            (Locale::ZhCn, SharesManagerTab::Cloudflare, false),
            (Locale::En, SharesManagerTab::Cloudflare, true),
        ] {
            let mut st = SharesPanelState {
                locale,
                tab,
                sync_enabled,
                ..Default::default()
            };
            st.apply_snapshot(SharesSnapshotDto {
                shares: vec![
                    BlockShareDto {
                        share_id: "01ACTIVE000000000000000001".to_string(),
                        block_id: "01B1".to_string(),
                        buffer_id: "01BUF1".to_string(),
                        lang: "markdown".to_string(),
                        title_preview: "Active Synced Share".to_string(),
                        protection_mode: ShareProtectionMode::SecretLink,
                        driver_kind: ShareDriverKind::CloudflareShare,
                        profile_id: "cf-default".to_string(),
                        public_url: "https://share.example.com/s/01ACTIVE".to_string(),
                        storage_backend: "cf_r2".to_string(),
                        object_key: "shares/blobs/01ACTIVE.bin".to_string(),
                        revision: 2,
                        theme: "auto".to_string(),
                        server_enforced_ttl: true,
                        max_views: None,
                        created_at_ms: 1_760_000_000_000,
                        updated_at_ms: 1_760_000_060_000,
                        expires_at_ms: Some(1_760_604_800_000),
                        revoked_at_ms: None,
                        status: ShareLifecycleStatus::Active,
                        content_sha256: "abc".to_string(),
                        last_error: None,
                    },
                    BlockShareDto {
                        share_id: "01REVOKED00000000000000002".to_string(),
                        block_id: "01B2".to_string(),
                        buffer_id: "01BUF1".to_string(),
                        lang: "markdown".to_string(),
                        title_preview: "Revoked Synced Share".to_string(),
                        protection_mode: ShareProtectionMode::SecretLink,
                        driver_kind: ShareDriverKind::CloudflareShare,
                        profile_id: "cf-default".to_string(),
                        public_url: "https://share.example.com/s/01REVOKED".to_string(),
                        storage_backend: "cf_r2".to_string(),
                        object_key: "shares/blobs/01REVOKED.bin".to_string(),
                        revision: 1,
                        theme: "auto".to_string(),
                        server_enforced_ttl: true,
                        max_views: None,
                        created_at_ms: 1_760_000_000_000,
                        updated_at_ms: 1_760_000_060_000,
                        expires_at_ms: None,
                        revoked_at_ms: Some(1_760_000_090_000),
                        status: ShareLifecycleStatus::Revoked,
                        content_sha256: "def".to_string(),
                        last_error: None,
                    },
                ],
                targets: vec![ShareTargetDto {
                    profile_id: "cf-default".to_string(),
                    driver_kind: ShareDriverKind::CloudflareShare,
                    label: "Personal Share".to_string(),
                    config: ShareTargetConfigDto {
                        endpoint: "https://share.example.com".to_string(),
                        storage_backend: ShareStorageBackend::CfR2,
                    },
                    is_default: true,
                    updated_at_ms: 1_760_000_000_000,
                    has_publish_token: true,
                }],
                active_counts_by_block: [("01B1".to_string(), 1)].into_iter().collect(),
            });
            let (_view, vcx) = cx.add_window_view(|_w, _c| SharesHost { state: st });
            vcx.run_until_parked();
            vcx.update(|win, cx| {
                let _ = win.draw(cx);
            });
        }

        // Devices panel with succeeded upgrade card (same version), space quota, active & revoked devices.
        let mut dev_state = SpaceDevicePanelState::default();
        dev_state.locale = Locale::ZhCn;
        dev_state.space_id = Some("primary".to_string());
        dev_state.daemon_version = Some("0.7.26".to_string());
        dev_state.space_quota = Some(SpaceQuotaDto {
            active_devices: 2,
            max_devices: None,
            ops_bytes_used: 1_642_218,
            ops_bytes_limit: None,
            clip_bytes_used: 80_216_511,
            clip_bytes_limit: Some(5_368_709_120),
        });
        dev_state.devices_json = Some(serde_json::json!({
            "devices": [
                {
                    "device_id": "dev_xsv1p2fr8z10jvrp",
                    "device_name": "MacMini",
                    "scope": "read-write",
                    "status": "active",
                    "online": true,
                    "is_current": true,
                    "last_seen_at_ms": 1_798_374_199_449i64
                },
                {
                    "device_id": "dev_xvynjks39zwvpd8x",
                    "device_name": "MBP",
                    "scope": "read-write",
                    "status": "active",
                    "online": true,
                    "is_current": false,
                    "last_seen_at_ms": 1_798_374_172_002i64
                }
            ]
        }));
        dev_state.upgrade_status = Some(UpgradeStatusResponse {
            current_version: "0.7.26".to_string(),
            latest_client_version: Some("0.7.26".to_string()),
            verification_mode: "ed25519_sha256".to_string(),
            job: Some(UpgradeJobStatusDto {
                phase: "succeeded".to_string(),
                from_version: "0.7.25".to_string(),
                target_version: "0.7.26".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        });
        let (_dview, dvcx) = cx.add_window_view(|_w, _c| DevicesHost { state: dev_state });
        dvcx.run_until_parked();
        dvcx.update(|win, cx| {
            let _ = win.draw(cx);
            let pal = EditorialPalette::from_cx(cx);
            let _ = ui_keycap("⌘↵", &pal);
            let _ = ui_keycap_pill("⌘K", &pal);
        });
    }

    // Stale succeeded job (target 0.7.26 while current is 0.7.27) MUST NOT render upgrade card.
    let mut stale_state = SpaceDevicePanelState::default();
    stale_state.locale = Locale::ZhCn;
    stale_state.upgrade_status = Some(UpgradeStatusResponse {
        current_version: "0.7.27".to_string(),
        latest_client_version: Some("0.7.27".to_string()),
        verification_mode: "ed25519_sha256".to_string(),
        job: Some(UpgradeJobStatusDto {
            phase: "succeeded".to_string(),
            from_version: "0.7.25".to_string(),
            target_version: "0.7.26".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    });
    let (_, svc1) = cx.add_window_view(|_w, _c| DevicesHost { state: stale_state });
    svc1.update(|win, cx| {
        win.refresh();
        win.draw(cx).clear(cx);
    });
    assert!(
        svc1.debug_bounds("devices-upgrade-card").is_none(),
        "stale succeeded job from older version must stay hidden"
    );

    // Fresh succeeded job matching current version renders confirmation card WITHOUT copy command button.
    let mut fresh_state = SpaceDevicePanelState::default();
    fresh_state.locale = Locale::ZhCn;
    fresh_state.upgrade_status = Some(UpgradeStatusResponse {
        current_version: "0.7.27".to_string(),
        latest_client_version: Some("0.7.27".to_string()),
        verification_mode: "ed25519_sha256".to_string(),
        job: Some(UpgradeJobStatusDto {
            phase: "succeeded".to_string(),
            from_version: "0.7.26".to_string(),
            target_version: "0.7.27".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    });
    let (_, svc2) = cx.add_window_view(|_w, _c| DevicesHost { state: fresh_state });
    svc2.update(|win, cx| {
        win.refresh();
        win.draw(cx).clear(cx);
    });
    assert!(
        svc2.debug_bounds("devices-upgrade-card").is_some(),
        "fresh matching succeeded job should display confirmation card"
    );
    assert!(
        svc2.debug_bounds("devices-upgrade-copy-btn").is_none(),
        "already-upgraded confirmation card must omit redundant upgrade command copy button"
    );
}
