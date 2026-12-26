use super::*;
use crate::protocol::PluginSummaryDto;

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00,
    0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00,
    0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01,
    0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[test]
fn decode_safe_clip_thumbnail_accepts_png_and_rejects_svg() {
    let png_url = format!("data:image/png;base64,{}", B64.encode(TINY_PNG));
    let (_img, w, h) = decode_safe_clip_thumbnail(&png_url).expect("PNG thumbnail decodes");
    assert_eq!((w, h), (1, 1));

    let svg_url = format!(
        "data:image/svg+xml;base64,{}",
        B64.encode(b"<svg xmlns='http://www.w3.org/2000/svg'/>")
    );
    assert!(decode_safe_clip_thumbnail(&svg_url).is_none());
}

#[test]
fn plugin_manager_state_applies_catalog_and_scrubs_secrets() {
    let mut mgr = PluginManagerState::default();
    mgr.apply_discovery_report(&PluginDiscoveryReportDto {
        plugins: vec![PluginSummaryDto {
            id: "calc".to_string(),
            name: "Calculator".to_string(),
            version: "0.1.0".to_string(),
            description: Some("Math".to_string()),
            runtime: "wasm".to_string(),
            tier2_capable: true,
            slots: vec![PluginSlot::Inspector, PluginSlot::Command],
            memory_limit_bytes: Some(16 * 1024 * 1024),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert_eq!(mgr.selected_plugin_id.as_deref(), Some("calc"));
    assert!(mgr.selected_plugin().is_some());

    mgr.draft_secrets
        .insert("api_token".to_string(), "sk-secret-canary".to_string());
    mgr.clear_draft_secrets();
    assert!(mgr.draft_secrets.is_empty());
}

struct PanelsHarness;

impl gpui_kit::Render for PanelsHarness {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let png_url = format!("data:image/png;base64,{}", B64.encode(TINY_PNG));
        let mut clip = ClipboardDrawerState::default();
        clip.apply_page(
            ClipListResponse {
                items: vec![
                    ClipItemDto {
                        clip_id: "c1".into(),
                        clip_kid: "k1".into(),
                        device_id: "d1".into(),
                        kind: "text".into(),
                        mime: "text/plain".into(),
                        source_mode: "manual".into(),
                        created_at_ms: 1,
                        expires_at_ms: 999999,
                        text_preview: Some("hello clipboard".into()),
                        has_blob: false,
                        blob_bytes: None,
                        blob_sha256: None,
                        width: None,
                        height: None,
                        thumb_mime: None,
                        thumb_data_url: None,
                        cached_locally: true,
                    },
                    ClipItemDto {
                        clip_id: "c2".into(),
                        clip_kid: "k1".into(),
                        device_id: "d1".into(),
                        kind: "image".into(),
                        mime: "image/png".into(),
                        source_mode: "watch".into(),
                        created_at_ms: 2,
                        expires_at_ms: 999999,
                        text_preview: None,
                        has_blob: true,
                        blob_bytes: Some(68),
                        blob_sha256: None,
                        width: Some(1),
                        height: Some(1),
                        thumb_mime: Some("image/png".into()),
                        thumb_data_url: Some(png_url),
                        cached_locally: true,
                    },
                ],
                has_more: true,
                total_count: 2,
                cloud_quota: Some(CloudClipQuotaDto {
                    used_bytes: 850,
                    limit_bytes: 1000,
                    item_count: 2,
                    item_limit: 100,
                }),
                has_undo: true,
                watch_enabled: true,
                ..Default::default()
            },
            false,
        );
        clip.lightbox_clip_id = Some("c2".into());
        clip.cleanup_open = true;
        clip.cleanup_preview_text = Some("将删除 1 条，预计释放 68 B".into());
        clip.cleanup_error = Some("sample cleanup error".into());

        let mut hist = HistoryPanelState {
            block_id: Some("b1".into()),
            entries: vec![HistoryEntryDto {
                op_id: "op-1".into(),
                op_type: "patch".into(),
                hlc: "1".into(),
                device_id: "dev1".into(),
                actor: "human".into(),
                content_available: true,
                has_content: true,
                is_locked: false,
                shredded: false,
                key_id: None,
                created_at_ms: 1000,
            }],
            ..Default::default()
        };
        hist.load_comparison(
            "op-1".into(),
            "line one\nold value".into(),
            "line one\nnew value\nline three".into(),
        );

        let trash = TrashPanelState {
            items: vec![TrashItemDto {
                id: "t1".into(),
                buffer_id: "buf1".into(),
                buffer_name: "Inbox".into(),
                is_locked: false,
                preview: Some("deleted note".into()),
                deleted_at_ms: 100,
                deleted_by_device: "dev1".into(),
                actor: "human".into(),
                shred_not_before_ms: None,
                shred_state: "pending_confirm".into(),
            }],
            pending_confirm: Some(PendingTrashConfirmation {
                action: "confirm_pending".into(),
                confirm_nonce: "nonce-1".into(),
                key_count: 1,
                target_block_ids: vec!["t1".into()],
            }),
            pending_confirm_count: 1,
            next_shred_ms: None,
            ..Default::default()
        };

        let mut devices = SpaceDevicePanelState::default();
        devices.unclaimed_fresh = true;
        devices.active_onboard_tab = SpaceOnboardTab::Recover;

        let mut mgr = PluginManagerState::default();
        mgr.apply_discovery_report(&PluginDiscoveryReportDto {
            plugins: vec![PluginSummaryDto {
                id: "calc".into(),
                name: "Calculator".into(),
                version: "0.1.0".into(),
                description: Some("Math".into()),
                runtime: "wasm".into(),
                tier2_capable: true,
                slots: vec![PluginSlot::Inspector, PluginSlot::Command],
                memory_limit_bytes: Some(16 * 1024 * 1024),
                ..Default::default()
            }],
            ..Default::default()
        });

        div().size_full().flex().children([
            render_clipboard_panel(1, &clip, ClipboardPanelActions::default()),
            render_history_panel(2, &hist, HistoryPanelActions::default()),
            render_trash_panel(3, &trash, TrashPanelActions::default()),
            render_devices_panel(4, &devices, DevicesPanelActions::default()),
            render_plugin_manager_panel(5, &mgr, PluginManagerActions::default()),
        ])
    }
}

#[gpui_kit::test]
fn interactive_workbench_panels_render_cleanly_in_light_and_dark_themes(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::base::Root;
    use gpui_kit::component::theme::{Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, size};

    cx.update(gpui_kit::init);
    let handle = cx.open_window(size(px(1800.), px(900.)), |window, cx| {
        let view = cx.new(|_| PanelsHarness);
        Root::new(view, window, cx)
    });
    cx.update_window(handle.into(), |_, window, cx| {
        Theme::change(ThemeMode::Light, Some(window), cx);
        window.render_frame(cx);
        Theme::change(ThemeMode::Dark, Some(window), cx);
        window.render_frame(cx);

        let _trash_dlg = build_trash_confirm_alert_dialog(
            PendingTrashConfirmation {
                action: "confirm_pending".into(),
                confirm_nonce: "n1".into(),
                key_count: 2,
                target_block_ids: vec!["b1".into()],
            },
            crate::prefs::Locale::En,
            TrashPanelActions::default(),
            cx,
        );
        let _dev_dlg = build_device_confirm_alert_dialog(
            PendingDeviceConfirmation {
                action: "revoke".into(),
                confirm_nonce: "n2".into(),
                summary: serde_json::json!({"device_id": "d1"}),
            },
            crate::prefs::Locale::En,
            DevicesPanelActions::default(),
            cx,
        );
    })
    .unwrap();
}

#[test]
fn decode_safe_clip_image_bytes_and_full_cache_lru_bounds() {
    let mut png_bytes = Vec::new();
    let img_buf = RgbaImage::from_pixel(4, 2, image::Rgba([0x12, 0x34, 0x56, 0xff]));
    let mut cursor = std::io::Cursor::new(&mut png_bytes);
    img_buf
        .write_to(&mut cursor, image::ImageFormat::Png)
        .expect("encode test png");

    let (render_img, w, h) = decode_safe_clip_image_bytes("image/png; charset=binary", &png_bytes)
        .expect("valid png bytes must decode");
    assert_eq!((w, h), (4, 2));

    assert!(decode_safe_clip_image_bytes("image/svg+xml", b"<svg/>").is_none());
    assert!(
        decode_safe_clip_image_bytes("image/png", b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_none()
    );

    let cache = ClipFullImageCache::default();
    for i in 0..(MAX_FULL_CLIP_IMAGES_CACHED + 2) {
        cache.insert(format!("clip-{i}"), render_img.clone(), w, h);
    }
    assert!(cache.get("clip-0").is_none(), "oldest full image must evict");
    assert!(
        cache.get("clip-1").is_none(),
        "second oldest full image must evict"
    );
    assert!(
        cache.get("clip-2").is_some(),
        "recent full image must remain cached"
    );
}

#[test]
fn clip_cleanup_rule_builds_expected_prune_requests() {
    for scope in [
        ClipDeleteScope::Local,
        ClipDeleteScope::Cloud,
        ClipDeleteScope::All,
    ] {
        for dry_run in [true, false] {
            let r30 = ClipCleanupRule::OlderThan30Days
                .build_prune_request(scope, dry_run)
                .expect("30d rule builds prune request");
            assert_eq!(r30.scope, Some(scope));
            assert_eq!(r30.before_days, Some(30));
            assert_eq!(r30.keep_latest, None);
            assert_eq!(r30.kind, None);
            assert_eq!(r30.dry_run, dry_run);

            let r7 = ClipCleanupRule::OlderThan7Days
                .build_prune_request(scope, dry_run)
                .expect("7d rule builds prune request");
            assert_eq!(r7.scope, Some(scope));
            assert_eq!(r7.before_days, Some(7));
            assert_eq!(r7.dry_run, dry_run);

            let r200 = ClipCleanupRule::KeepLatest200
                .build_prune_request(scope, dry_run)
                .expect("keep200 rule builds prune request");
            assert_eq!(r200.scope, Some(scope));
            assert_eq!(r200.keep_latest, Some(200));
            assert_eq!(r200.before_days, None);
            assert_eq!(r200.dry_run, dry_run);

            let rimg = ClipCleanupRule::ImagesOnly
                .build_prune_request(scope, dry_run)
                .expect("images rule builds prune request");
            assert_eq!(rimg.scope, Some(scope));
            assert_eq!(rimg.kind.as_deref(), Some("image"));
            assert_eq!(rimg.dry_run, dry_run);

            assert!(
                ClipCleanupRule::All.build_prune_request(scope, dry_run).is_none(),
                "All rule uses DELETE /v1/local/clip rather than prune"
            );
        }
    }
}

#[gpui_kit::test]
fn piclist_option_metadata_guide_and_panel_localize_cleanly(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::base::Root;
    use gpui_kit::component::input::InputState;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, size};

    fn contains_cjk(s: &str) -> bool {
        s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
    }

    let summary = PluginSummaryDto {
        id: "piclist".into(),
        name: "PicList Image Auto-Uploader".into(),
        version: "0.1.0".into(),
        description: Some("Markdown-only PicList HTTP image uploader".into()),
        runtime: "exec".into(),
        slots: vec![PluginSlot::Transform, PluginSlot::Command, PluginSlot::Inspector],
        options: vec![
            mynote_core::plugin::PluginOptionDef {
                key: "endpoint".into(),
                kind: mynote_core::plugin::PluginOptionKind::String,
                label: Some("PicList Upload Endpoint".into()),
                description: Some("PicList HTTP Server upload URL".into()),
                required: false,
                default: Some(serde_json::json!("http://192.168.31.254:36677/upload")),
            },
            mynote_core::plugin::PluginOptionDef {
                key: "picbed".into(),
                kind: mynote_core::plugin::PluginOptionKind::String,
                label: Some("Target PicBed Type".into()),
                description: Some("Optional PicList picbed type override".into()),
                required: false,
                default: Some(serde_json::json!("")),
            },
            mynote_core::plugin::PluginOptionDef {
                key: "auto_upload_paste".into(),
                kind: mynote_core::plugin::PluginOptionKind::Boolean,
                label: Some("Auto-Upload Pasted & Dropped Images".into()),
                description: Some("Automatically upload pasted raster images".into()),
                required: false,
                default: Some(serde_json::json!(true)),
            },
            mynote_core::plugin::PluginOptionDef {
                key: "server_key".into(),
                kind: mynote_core::plugin::PluginOptionKind::Secret,
                label: Some("PicList Server Key".into()),
                description: Some("Optional server auth key".into()),
                required: false,
                default: None,
            },
        ],
        ..Default::default()
    };
    let item = PluginCatalogItem::from(summary.clone());

    for opt in &item.options {
        let (zh_lbl, zh_desc, zh_ph) = localized_plugin_option_meta("piclist", opt, true);
        assert!(
            !zh_lbl.contains("Auto-Upload") && !zh_lbl.contains("Target PicBed"),
            "zh label must not leak raw English: {zh_lbl}"
        );
        let zh_d = zh_desc.expect("piclist options always provide helper description");
        assert!(
            !zh_d.contains("Optional PicList") && !zh_d.contains("Comma-separated"),
            "zh description must not leak raw English: {zh_d}"
        );
        assert!(!zh_ph.is_empty());

        let (en_lbl, en_desc, en_ph) = localized_plugin_option_meta("piclist", opt, false);
        assert!(!contains_cjk(&en_lbl));
        assert!(!contains_cjk(en_desc.as_deref().unwrap_or("")));
        assert!(!contains_cjk(&en_ph));
    }

    let zh_guide = builtin_plugin_guide("piclist", true);
    let en_guide = builtin_plugin_guide("piclist", false);
    assert_eq!(zh_guide.len(), 3);
    assert_eq!(en_guide.len(), 3);
    for (title, body) in &en_guide {
        assert!(!contains_cjk(title) && !contains_cjk(body));
    }

    struct PiclistPanelHarness {
        mgr: PluginManagerState,
        acts: PluginManagerActions,
    }

    impl gpui_kit::Render for PiclistPanelHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
            render_plugin_manager_panel(99, &self.mgr, self.acts.clone())
        }
    }

    cx.update(gpui_kit::init);
    let handle = cx.open_window(size(px(1100.0), px(820.0)), |window, cx| {
        let mut mgr = PluginManagerState::default();
        mgr.locale = crate::prefs::Locale::ZhCn;
        mgr.apply_discovery_report(&PluginDiscoveryReportDto {
            plugins: vec![summary.clone()],
            ..Default::default()
        });
        let mut option_inputs = BTreeMap::new();
        option_inputs.insert("endpoint".to_string(), cx.new(|cx| InputState::new(window, cx)));
        option_inputs.insert("picbed".to_string(), cx.new(|cx| InputState::new(window, cx)));
        let mut secret_inputs = BTreeMap::new();
        secret_inputs.insert(
            "server_key".to_string(),
            cx.new(|cx| InputState::new(window, cx).masked(true)),
        );
        let view = cx.new(|_| PiclistPanelHarness {
            mgr,
            acts: PluginManagerActions {
                option_inputs,
                secret_inputs,
                ..Default::default()
            },
        });
        Root::new(view, window, cx)
    });
    cx.update_window(handle.into(), |root, window, cx| {
        window.render_frame(cx);
        let harness = root
            .downcast::<Root>()
            .unwrap()
            .read(cx)
            .view()
            .clone()
            .downcast::<PiclistPanelHarness>()
            .unwrap();
        harness.update(cx, |h, _| {
            h.mgr.locale = crate::prefs::Locale::En;
        });
        window.render_frame(cx);
    })
    .unwrap();
}

#[test]
fn all_14_plugins_have_complete_chinese_titles_actions_and_options() {
    let plugin_ids = [
        "agent-board",
        "ahub-routines",
        "bi-translate",
        "calc",
        "clip-inbox",
        "dead-drop",
        "dev-toolkit",
        "html-capsule",
        "json-inspect",
        "micro-handoff",
        "oplog-timeline",
        "piclist",
        "query-runner",
        "quick-excerpt",
    ];

    for pid in plugin_ids {
        let (zh_title, zh_desc) = localized_plugin_title_and_desc(
            pid,
            "Fallback English Name",
            Some("Fallback English Description"),
            true,
        );
        assert!(
            zh_title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) || pid == "piclist",
            "plugin `{pid}` Chinese title missing CJK: {zh_title}"
        );
        assert!(
            zh_desc
                .as_deref()
                .unwrap_or("")
                .chars()
                .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
            "plugin `{pid}` Chinese description missing CJK"
        );

        let (_, bi_opts) = builtin_plugin_metadata(pid, true);
        assert!(
            !bi_opts.is_empty(),
            "plugin `{pid}` should define localized built-in option metadata"
        );
        for opt in &bi_opts {
            let (zh_lbl, zh_d, _) = localized_plugin_option_meta(pid, opt, true);
            assert!(
                zh_lbl.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) || opt.key == "api_key",
                "plugin `{pid}` option `{}` Chinese label missing CJK: {zh_lbl}",
                opt.key
            );
            assert!(
                zh_d.as_deref()
                    .unwrap_or("")
                    .chars()
                    .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "plugin `{pid}` option `{}` Chinese desc missing CJK",
                opt.key
            );
        }
    }

    // Verify ahub-routines actions also localize cleanly in Chinese.
    for (slot, act_id) in [
        (PluginSlot::Command, "new-routine"),
        (PluginSlot::Command, "toggle-routine"),
        (PluginSlot::Inspector, "inspect-routines-table"),
        (PluginSlot::Inspector, "inspect-routine-kv"),
    ] {
        let meta = localized_plugin_action_meta(
            "ahub-routines",
            slot,
            act_id,
            "Fallback",
            &["markdown".to_string()],
            None,
            true,
        );
        assert!(
            meta.title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
            "ahub-routines action `{act_id}` title missing CJK: {}",
            meta.title
        );
    }
}

#[test]
fn plugin_manager_state_tracks_advanced_disclosure_and_validation() {
    let mut mgr = PluginManagerState::default();
    assert!(!mgr.is_advanced_expanded("bi-translate"));
    assert!(mgr.toggle_advanced_expanded("bi-translate"));
    assert!(mgr.is_advanced_expanded("bi-translate"));
    assert!(!mgr.toggle_advanced_expanded("bi-translate"));
    assert!(!mgr.is_advanced_expanded("bi-translate"));

    mgr.error_message = Some("backend error".into());
    assert_eq!(mgr.effective_error_message().as_deref(), Some("backend error"));
    mgr.set_validation_error(Some("invalid number".into()));
    assert_eq!(mgr.effective_error_message().as_deref(), Some("invalid number"));

    mgr.select_plugin("calc");
    assert_eq!(mgr.effective_error_message(), None);

    // Numeric input parsing strictly rejects non-numbers instead of sending Value::String
    assert_eq!(parse_numeric_option_input(""), Ok(None));
    assert_eq!(parse_numeric_option_input("   "), Ok(None));
    assert_eq!(parse_numeric_option_input("25"), Ok(Some(serde_json::json!(25))));
    assert_eq!(parse_numeric_option_input("-3"), Ok(Some(serde_json::json!(-3))));
    assert_eq!(
        parse_numeric_option_input("2.5"),
        Ok(Some(serde_json::json!(2.5)))
    );
    assert!(parse_numeric_option_input("abc").is_err());
    assert!(parse_numeric_option_input("NaN").is_err());
    assert!(parse_numeric_option_input("inf").is_err());
    assert!(parse_numeric_option_input("10s").is_err());
}

#[gpui_kit::test]
fn plugin_manager_renders_progressive_disclosure_and_semantic_controls_cleanly(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::base::Root;
    use gpui_kit::component::input::InputState;
    use gpui_kit::component::theme::{Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, size};

    struct RichPluginPanelHarness {
        mgr: PluginManagerState,
        acts: PluginManagerActions,
    }

    impl gpui_kit::Render for RichPluginPanelHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
            render_plugin_manager_panel(202, &self.mgr, self.acts.clone())
        }
    }

    cx.update(gpui_kit::init);
    let handle = cx.open_window(size(px(1180.0), px(780.0)), |window, cx| {
        let mut mgr = PluginManagerState::default();
        mgr.locale = crate::prefs::Locale::ZhCn;
        mgr.status_message = Some("插件设置已保存".into());
        mgr.apply_discovery_report(&PluginDiscoveryReportDto {
            plugins: vec![
                PluginSummaryDto {
                    id: "bi-translate".into(),
                    name: "LLM Bidirectional Translator & Dictionary".into(),
                    version: "0.2.0".into(),
                    description: Some("OpenAI-compatible translator".into()),
                    runtime: "exec".into(),
                    tier2_capable: false,
                    slots: vec![PluginSlot::Transform, PluginSlot::Inspector],
                    configured_secrets: vec!["api_key".into()],
                    ..Default::default()
                },
                PluginSummaryDto {
                    id: "query-runner".into(),
                    name: "HTTP & Read-Only SQL Query Runner".into(),
                    version: "0.1.0".into(),
                    description: Some("HTTP + SQLite runner".into()),
                    runtime: "exec".into(),
                    tier2_capable: false,
                    slots: vec![PluginSlot::Command, PluginSlot::Inspector],
                    ..Default::default()
                },
                PluginSummaryDto {
                    id: "html-capsule".into(),
                    name: "Offline HTML Brief & Encrypted Capsule".into(),
                    version: "0.1.0".into(),
                    description: Some("Offline HTML exporter".into()),
                    runtime: "exec".into(),
                    tier2_capable: false,
                    slots: vec![PluginSlot::Command, PluginSlot::Inspector],
                    ..Default::default()
                },
            ],
            ..Default::default()
        });

        let mut option_inputs = BTreeMap::new();
        for (k, initial) in [
            ("base_url", "https://api.openai.com/v1"),
            ("model", "gpt-4o-mini"),
            ("target_language", "zh-Hans"),
            ("insert_style", "blockquote"),
            ("glossary", "LLM -> 大模型"),
            ("http_timeout_sec", "20"),
            ("theme", "dark"),
            ("sql_db_path", ":memory:"),
        ] {
            let init_s = initial.to_string();
            option_inputs.insert(
                k.to_string(),
                cx.new(|cx| {
                    let mut st = InputState::new(window, cx);
                    st.set_value(init_s, window, cx);
                    st
                }),
            );
        }
        let mut secret_inputs = BTreeMap::new();
        secret_inputs.insert(
            "api_key".to_string(),
            cx.new(|cx| InputState::new(window, cx).masked(true)),
        );

        let view = cx.new(|_| RichPluginPanelHarness {
            mgr,
            acts: PluginManagerActions {
                option_inputs,
                secret_inputs,
                on_save_options: Some(Rc::new(|_, _, _, _, _, _| {})),
                ..Default::default()
            },
        });
        Root::new(view, window, cx)
    });

    cx.update_window(handle.into(), |root, window, cx| {
        let harness = root
            .downcast::<Root>()
            .unwrap()
            .read(cx)
            .view()
            .clone()
            .downcast::<RichPluginPanelHarness>()
            .unwrap();

        // 1. Render bi-translate (Advanced collapsed) in Light & Dark
        Theme::change(ThemeMode::Light, Some(window), cx);
        window.render_frame(cx);
        Theme::change(ThemeMode::Dark, Some(window), cx);
        window.render_frame(cx);

        // 2. Expand Advanced options + trigger inline validation error banner
        harness.update(cx, |h, _| {
            h.mgr.toggle_advanced_expanded("bi-translate");
            h.mgr.set_validation_error(Some("Invalid timeout".into()));
        });
        window.render_frame(cx);

        // 3. Switch to query-runner (HTTP vs SQLite sections) in EN locale
        harness.update(cx, |h, _| {
            h.mgr.locale = crate::prefs::Locale::En;
            h.mgr.select_plugin("query-runner");
            h.mgr.toggle_advanced_expanded("query-runner");
        });
        Theme::change(ThemeMode::Light, Some(window), cx);
        window.render_frame(cx);

        // 4. Switch to html-capsule (Segmented theme control)
        harness.update(cx, |h, _| {
            h.mgr.select_plugin("html-capsule");
        });
        window.render_frame(cx);
    })
    .unwrap();
}
