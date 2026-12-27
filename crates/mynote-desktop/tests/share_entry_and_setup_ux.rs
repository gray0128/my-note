use gpui_kit::{Context, IntoElement, Render, TestAppContext, Window};
use mynote_core::share::{ShareDriverKind, ShareStorageBackend};
use mynote_desktop::prefs::Locale;
use mynote_desktop::prefs::{ThemePalette, ThemePreference};
use mynote_desktop::protocol::{LocalWsFrame, ShareTargetConfigDto, ShareTargetDto, SharesSnapshotDto};
use mynote_desktop::theme::apply_desktop_theme;
use mynote_desktop::workbench_panels::{
    SharesManagerActions, SharesManagerTab, SharesPanelState, render_shares_manager_panel,
};

struct Host {
    state: SharesPanelState,
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render_shares_manager_panel(&self.state, SharesManagerActions::default(), cx)
    }
}

fn target_with_token(id: &str, has_token: bool, is_default: bool) -> ShareTargetDto {
    ShareTargetDto {
        profile_id: id.to_string(),
        driver_kind: ShareDriverKind::CloudflareShare,
        label: id.to_string(),
        config: ShareTargetConfigDto {
            endpoint: "https://share.example.com".to_string(),
            storage_backend: ShareStorageBackend::CfR2,
        },
        is_default,
        updated_at_ms: 1_700_000_000_000,
        has_publish_token: has_token,
    }
}

#[gpui_kit::test]
async fn cloudflare_tab_renders_token_status_and_sync_notice_in_both_locales(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(|app| {
        apply_desktop_theme(ThemePreference::Light, ThemePalette::EditorialWarm, None, app);
    });
    for (locale, sync_enabled) in [(Locale::ZhCn, true), (Locale::ZhCn, false), (Locale::En, true)] {
        let mut st = SharesPanelState {
            locale,
            tab: SharesManagerTab::Cloudflare,
            sync_enabled,
            ..Default::default()
        };
        st.apply_snapshot(SharesSnapshotDto {
            shares: Vec::new(),
            targets: vec![
                target_with_token("cf-default", true, true),
                target_with_token("cf-missing", false, false),
            ],
            active_counts_by_block: Default::default(),
        });
        let (_view, vcx) = cx.add_window_view(|_win, _cx| Host { state: st });
        vcx.run_until_parked();
        vcx.update(|win, cx| {
            let _ = win.draw(cx);
        });
    }
}

#[test]
fn local_ws_frame_deserializes_shares_changed() {
    let frame: LocalWsFrame = serde_json::from_str(r#"{"type":"shares_changed"}"#).unwrap();
    assert_eq!(frame, LocalWsFrame::SharesChanged);
}
