use gpui_kit::{IntoElement, ParentElement, Render, Styled, TestAppContext, Window, div};
use mynote_core::share::{ShareDriverKind, ShareLifecycleStatus, ShareProtectionMode, ShareStorageBackend};
use mynote_desktop::prefs::{Locale, ThemePalette, ThemePreference};
use mynote_desktop::protocol::{BlockShareDto, ShareTargetConfigDto, ShareTargetDto, SharesSnapshotDto};
use mynote_desktop::theme::apply_desktop_theme;
use mynote_desktop::workbench_overlays::{ShareBlockActions, render_share_block_modal};
use mynote_desktop::workbench_panels::{
    SharesManagerActions, SharesManagerTab, SharesPanelState, render_shares_manager_panel,
};

fn sample_snapshot() -> SharesSnapshotDto {
    let mut snap = SharesSnapshotDto {
        shares: vec![
            BlockShareDto {
                share_id: "01TESTSHARE000000000000001".to_string(),
                block_id: "01BLK1".to_string(),
                buffer_id: "01BUF1".to_string(),
                lang: "markdown".to_string(),
                title_preview: "Architecture Spec".to_string(),
                protection_mode: ShareProtectionMode::SecretLink,
                driver_kind: ShareDriverKind::CloudflareShare,
                profile_id: "cf-default".to_string(),
                public_url: "https://share.example.com/s/01TESTSHARE000000000000001".to_string(),
                storage_backend: "cf_r2".to_string(),
                object_key: "shares/blobs/01TESTSHARE000000000000001.bin".to_string(),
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
                share_id: "01TESTSHARE000000000000002".to_string(),
                block_id: "01BLK2".to_string(),
                buffer_id: "01BUF1".to_string(),
                lang: "rust".to_string(),
                title_preview: "S3 Private Artifact".to_string(),
                protection_mode: ShareProtectionMode::Password,
                driver_kind: ShareDriverKind::CloudflareShare,
                profile_id: "cf-default".to_string(),
                public_url: "https://share.example.com/s/01TESTSHARE000000000000002".to_string(),
                storage_backend: "s3".to_string(),
                object_key: "shares/blobs/01TESTSHARE000000000000002.bin".to_string(),
                revision: 1,
                theme: "warm_light".to_string(),
                server_enforced_ttl: true,
                max_views: Some(3),
                created_at_ms: 1_760_000_000_000,
                updated_at_ms: 1_760_000_000_000,
                expires_at_ms: None,
                revoked_at_ms: None,
                status: ShareLifecycleStatus::Revoking,
                content_sha256: "def".to_string(),
                last_error: Some("network timeout".to_string()),
            },
        ],
        targets: vec![ShareTargetDto {
            profile_id: "cf-default".to_string(),
            driver_kind: ShareDriverKind::CloudflareShare,
            label: "Personal Cloudflare".to_string(),
            config: ShareTargetConfigDto {
                endpoint: "https://share.example.com".to_string(),
                storage_backend: ShareStorageBackend::Auto,
            },
            is_default: true,
            updated_at_ms: 1_760_000_000_000,
            has_publish_token: true,
        }],
        active_counts_by_block: Default::default(),
    };
    snap.active_counts_by_block.insert("01BLK1".to_string(), 1);
    snap.active_counts_by_block.insert("01BLK2".to_string(), 1);
    snap
}

struct ShareHostView {
    kind: u8,
    state: SharesPanelState,
    locked: bool,
}

impl Render for ShareHostView {
    fn render(&mut self, _win: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let body = if self.kind == 0 {
            render_share_block_modal(self.locked, &self.state, ShareBlockActions::default(), cx)
        } else {
            render_shares_manager_panel(&self.state, SharesManagerActions::default(), cx)
        };
        div().w_full().h_full().child(body)
    }
}

#[gpui_kit::test]
async fn share_modals_render_headless_across_palettes_and_cloudflare_tabs(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(|app| {
        apply_desktop_theme(ThemePreference::Light, ThemePalette::EditorialWarm, None, app);
    });

    for (kind, locale, tab, locked, with_targets, armed) in [
        (0u8, Locale::ZhCn, SharesManagerTab::Links, false, false, false),
        (0u8, Locale::En, SharesManagerTab::Links, true, true, false),
        (1u8, Locale::ZhCn, SharesManagerTab::Links, false, true, false),
        (1u8, Locale::ZhCn, SharesManagerTab::Links, false, true, true),
        (1u8, Locale::En, SharesManagerTab::Cloudflare, false, true, false),
    ] {
        let mut st = SharesPanelState {
            locale,
            tab,
            destroy_all_armed: armed,
            ..Default::default()
        };
        if with_targets {
            st.apply_snapshot(sample_snapshot());
        }
        let (_view, vcx) = cx.add_window_view(|_win, _cx| ShareHostView {
            kind,
            state: st,
            locked,
        });
        vcx.run_until_parked();
        vcx.update(|win, cx| {
            let _ = win.draw(cx);
        });
    }

    // Zeroize clears transient `#k=` key and resets armed destroy-all confirmation.
    let mut st = SharesPanelState {
        just_created_full_url: Some(zeroize::Zeroizing::new(
            "https://share.example.com/s/abc#k=secret".to_string(),
        )),
        destroy_all_armed: true,
        ..Default::default()
    };
    st.zeroize_transient_url();
    assert!(st.just_created_full_url.is_none());
    assert!(!st.destroy_all_armed);
}
