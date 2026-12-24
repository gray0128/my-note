use super::*;

fn make_entry(lang: &str, text: &str) -> BlockSyncEntry {
    let dto = BlockDto {
        id: "blk-test".to_string(),
        buffer_id: "buf-1".to_string(),
        buffer_name: Some("Inbox".to_string()),
        position: "a0".to_string(),
        lang: lang.to_string(),
        is_locked: false,
        has_unlocked_concurrent_version: false,
        public_hint: None,
        head_op_ids: vec!["op-1".to_string()],
        display_op_id: Some("op-1".to_string()),
        has_conflict: false,
        content: Some(text.to_string()),
        versions: vec![],
        updated_at_ms: 0,
    };
    BlockSyncEntry::from_dto(dto)
}

#[test]
fn wrap_fenced_code_uses_longer_fence_when_code_contains_backticks() {
    let simple = wrap_fenced_code("rust", "let x = 1;");
    assert!(simple.starts_with("```rust\n"));
    assert!(simple.ends_with("\n```"));

    let trailing_nl = wrap_fenced_code("rust", "let x = 1;\n");
    assert_eq!(trailing_nl, "```rust\nlet x = 1;\n```");

    let dirty_lang = wrap_fenced_code("ru`st\n", "let x = 1;");
    assert_eq!(dirty_lang, "```rust\nlet x = 1;\n```");

    let nested = wrap_fenced_code("markdown", "```json\n{}\n```");
    assert!(nested.starts_with("````markdown\n"));
    assert!(nested.ends_with("\n````"));

    let four = wrap_fenced_code("md", "````\nhi\n````");
    assert!(four.starts_with("`````md\n"));
    assert!(four.ends_with("\n`````"));
}

#[test]
fn supports_rich_view_mode_excludes_code_languages() {
    assert!(supports_rich_view_mode("markdown"));
    assert!(supports_rich_view_mode("md"));
    assert!(supports_rich_view_mode("mermaid"));
    assert!(supports_rich_view_mode("html"));
    assert!(!supports_rich_view_mode("rust"));
    assert!(!supports_rich_view_mode("json"));
    assert!(!supports_rich_view_mode("python"));
    assert!(!supports_rich_view_mode("text"));
}

#[test]
fn block_editor_placeholder_respects_locale() {
    assert_eq!(block_editor_placeholder(Locale::ZhCn), "点击开始记录...");
    assert_eq!(block_editor_placeholder(Locale::En), "Click to write...");
}

#[test]
fn markdown_reading_visual_units_strips_hidden_urls_and_syntax() {
    let plain = markdown_reading_visual_units("Docs");
    let with_url = markdown_reading_visual_units(
        "[Docs](https://example.com/very/long/path/that/should/not/inflate/height?a=1&b=2)",
    );
    assert!((plain - with_url).abs() < 0.01);

    let heading_plain = markdown_reading_visual_units("Hello");
    let heading_md = markdown_reading_visual_units("### **Hello**");
    assert!((heading_plain - heading_md).abs() < 0.01);
}

#[test]
fn estimate_daemon_block_height_eliminates_dead_whitespace_and_heading_inflation_in_source() {
    let empty = make_entry("markdown", "");
    let empty_unfocused =
        estimate_daemon_block_height(&empty, BlockViewMode::Source, 900.0, false, false, false, false);
    assert!(
        (48.0..=56.0).contains(&empty_unfocused),
        "empty unfocused block height should stay compact (48..=56), got {empty_unfocused}"
    );

    let url_md = make_entry(
        "markdown",
        "- [Design Doc](https://example.com/extremely/long/url/segment/one/two/three/four/five/six/seven/eight)",
    );
    let reading_h =
        estimate_daemon_block_height(&url_md, BlockViewMode::Source, 900.0, false, false, false, false);
    assert!(
        reading_h < 80.0,
        "single-line Markdown link in reading mode must not wrap from hidden URL, got {reading_h}"
    );

    let headings = make_entry("markdown", "# H1\n## H2\n### H3\n#### H4\n##### H5");
    let focused_source_h =
        estimate_daemon_block_height(&headings, BlockViewMode::Source, 900.0, false, true, true, false);
    let reading_headings_h = estimate_daemon_block_height(
        &headings,
        BlockViewMode::Source,
        900.0,
        false,
        false,
        false,
        false,
    );
    // Focused Source has +32px header bar, but must NOT add reading heading_extra on top of uniform lines.
    let expected_focused_body = 28.0 + 5.0 * 22.4 + 32.0;
    assert!(
        (focused_source_h - expected_focused_body).abs() < 1.0,
        "focused Source should not add heading_count*14 inflation: got {focused_source_h}, expected ~{expected_focused_body}"
    );
    // Reading mode accounts for TextView section gaps between stacked headings so bottom headings are not clipped.
    assert!(
        reading_headings_h >= 240.0,
        "stacked headings in reading mode need section-gap headroom, got {reading_headings_h}"
    );
}

struct PrefsBackupGuard {
    path: Option<PathBuf>,
    original: Option<Vec<u8>>,
}

impl PrefsBackupGuard {
    fn capture() -> Self {
        let path = crate::prefs::desktop_prefs_path();
        let original = path.as_ref().and_then(|p| std::fs::read(p).ok());
        Self { path, original }
    }
}

impl Drop for PrefsBackupGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.path {
            match &self.original {
                Some(bytes) => {
                    let _ = std::fs::write(p, bytes);
                }
                None => {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
}

#[gpui_kit::test]
fn daemon_workbench_ui_fixes_render_focus_menu_cycle_scroll_and_locale(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::component::Root;

    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    let dir = std::env::temp_dir().join(format!(
        "mn-ui-fixes-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&dir);

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();
    let (root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new(dir.clone(), window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let _ = root_handle;
    let view = view_slot.borrow().clone().expect("view created");

    // Populate a realistic 2-buffer workspace with empty, markdown+tasks, JSON with ```, plain text, and locked vault block.
    vcx.update(|window, cx| {
        window.resize(size(px(1080.0), px(720.0)));
        view.update(cx, |this, cx| {
            this.conn.connected_port = Some(19876);
            let conn_gen = this.sync.generation();
            let _ = this.sync.on_ws_frame(
                conn_gen,
                crate::protocol::LocalWsFrame::BuffersChanged {
                    upserted: vec![
                        crate::protocol::BufferDto {
                            id: "buf-1".to_string(),
                            name: "Inbox With A Fairly Long Notebook Name For Narrow Window Check".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(5),
                            updated_at_ms: 1,
                        },
                        crate::protocol::BufferDto {
                            id: "buf-2".to_string(),
                            name: "Scratch".to_string(),
                            position: "a1".to_string(),
                            block_count: Some(0),
                            updated_at_ms: 2,
                        },
                    ],
                    deleted_ids: vec![],
                },
            );
            let (cg, seq) = this.sync.begin_buffer_load("buf-1".to_string());
            let blocks = vec![
                BlockDto {
                    id: "blk-empty".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("Inbox".to_string()),
                    position: "a0".to_string(),
                    lang: "markdown".to_string(),
                    is_locked: false,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-1".to_string()],
                    display_op_id: Some("op-1".to_string()),
                    has_conflict: false,
                    content: Some(String::new()),
                    versions: vec![],
                    updated_at_ms: 1,
                },
                BlockDto {
                    id: "blk-md".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("Inbox".to_string()),
                    position: "a1".to_string(),
                    lang: "markdown".to_string(),
                    is_locked: false,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-2".to_string()],
                    display_op_id: Some("op-2".to_string()),
                    has_conflict: false,
                    content: Some("# Heading\n- [ ] Task one\n- [x] Task two\n[Spec](https://example.com/long/url)".to_string()),
                    versions: vec![],
                    updated_at_ms: 2,
                },
                BlockDto {
                    id: "blk-json".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("Inbox".to_string()),
                    position: "a2".to_string(),
                    lang: "json".to_string(),
                    is_locked: false,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-3".to_string()],
                    display_op_id: Some("op-3".to_string()),
                    has_conflict: false,
                    content: Some("{\"code\":\"```rust\\nfn main() {}\\n```\",\"ok\":true}".to_string()),
                    versions: vec![],
                    updated_at_ms: 3,
                },
                BlockDto {
                    id: "blk-txt".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("Inbox".to_string()),
                    position: "a3".to_string(),
                    lang: "text".to_string(),
                    is_locked: false,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-4".to_string()],
                    display_op_id: Some("op-4".to_string()),
                    has_conflict: false,
                    content: Some("Plain text line for typography parity".to_string()),
                    versions: vec![],
                    updated_at_ms: 4,
                },
                BlockDto {
                    id: "blk-locked".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("Inbox".to_string()),
                    position: "a4".to_string(),
                    lang: "markdown".to_string(),
                    is_locked: true,
                    has_unlocked_concurrent_version: false,
                    public_hint: Some("Very long public hint title that must truncate cleanly with ellipsis instead of pushing buttons off screen".to_string()),
                    head_op_ids: vec!["op-5".to_string()],
                    display_op_id: Some("op-5".to_string()),
                    has_conflict: false,
                    content: None,
                    versions: vec![],
                    updated_at_ms: 5,
                },
                BlockDto {
                    id: "blk-mermaid".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("Inbox".to_string()),
                    position: "a5".to_string(),
                    lang: "mermaid".to_string(),
                    is_locked: false,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-6".to_string()],
                    display_op_id: Some("op-6".to_string()),
                    has_conflict: false,
                    content: Some("flowchart LR\n  A --> B".to_string()),
                    versions: vec![],
                    updated_at_ms: 6,
                },
            ];
            let _ = this.sync.apply_buffer_blocks(cg, "buf-1", seq, blocks);
            this.apply_theme_pref(ThemePreference::Light, window, cx);
            cx.notify();
        });
    });
    vcx.run_until_parked();

    // Measure unfocused card & body content bounds under real `rem_size = 14px` before focusing.
    let (unfocused_empty, unfocused_md, unfocused_txt, unfocused_json_hdr, unfocused_mermaid) =
        vcx.update(|window, cx| {
            TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
            TEST_BODY_CONTENT_BOUNDS.with(|m| m.borrow_mut().clear());
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(
                window.rem_size(),
                px(14.0),
                "theme font_size=14 must set window rem_size=14px (where px_4 would wrongly be 14px)"
            );
            let grab = |id: &str| {
                let card = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get(id).copied())
                    .unwrap_or_else(|| panic!("missing unfocused card bounds for {id}"));
                let body = TEST_BODY_CONTENT_BOUNDS
                    .with(|m| m.borrow().get(id).copied())
                    .unwrap_or_else(|| panic!("missing unfocused body bounds for {id}"));
                (card, body)
            };
            let json_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-json").copied())
                .expect("missing unfocused card bounds for blk-json");
            let json_hdr_lbl = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-json:code-hdr").copied())
                .expect("missing unfocused code header label bounds for blk-json");
            assert!(
                view.read(cx).mermaid_cache().stats().entry_count >= 1,
                "unfocused lang=mermaid block must render offline Mermaid diagram instead of being shadowed by is_code"
            );
            (
                grab("blk-empty"),
                grab("blk-md"),
                grab("blk-txt"),
                (json_card, json_hdr_lbl),
                grab("blk-mermaid"),
            )
        });

    assert_eq!(
        unfocused_json_hdr.1.left() - unfocused_json_hdr.0.left(),
        px(BLOCK_BODY_PX),
        "unfocused code header label must sit at exact {BLOCK_BODY_PX}px left inset"
    );

    for (label, (card, body)) in [
        ("blk-empty", unfocused_empty),
        ("blk-md", unfocused_md),
        ("blk-txt", unfocused_txt),
        ("blk-mermaid", unfocused_mermaid),
    ] {
        let left_inset = body.left() - card.left();
        let right_inset = card.right() - body.right();
        let top_inset = body.top() - card.top();
        assert_eq!(
            left_inset,
            px(BLOCK_BODY_PX),
            "{label} unfocused left inset from card padding-box must be exact {BLOCK_BODY_PX}px, got {:?}",
            left_inset
        );
        assert_eq!(
            right_inset,
            px(BLOCK_BODY_PX),
            "{label} unfocused right inset from card padding-box must be exact {BLOCK_BODY_PX}px, got {:?}",
            right_inset
        );
        assert_eq!(
            top_inset,
            px(BLOCK_BODY_PY),
            "{label} unfocused top inset from card padding-box must be exact {BLOCK_BODY_PY}px, got {:?}",
            top_inset
        );
    }

    // Verify focusing empty block (`blk-empty`) & plain-text block (`blk-txt`) produce 0.0px horizontal shift & exact right/top inset parity.
    for (block_id, unfocused) in [("blk-empty", unfocused_empty), ("blk-txt", unfocused_txt)] {
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                assert!(this.focus_block(block_id, window, cx).is_some());
                cx.notify();
            });
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            view.update(cx, |this, cx| {
                let lid = this.local_id_for(block_id);
                let ed_state = this.blocks.editor_pool.get(lid).unwrap().read(cx);
                let caret = ed_state
                    .prepaint_caret_geometry()
                    .unwrap_or_else(|| panic!("focused {block_id} editor prepainted caret geometry"));
                let card = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get(block_id).copied())
                    .unwrap_or_else(|| panic!("{block_id} focused card bounds"));
                assert_eq!(
                    caret.cursor_bounds().left(),
                    unfocused.1.left(),
                    "focusing {block_id} must have 0.0px horizontal text shift"
                );
                assert_eq!(
                    caret.cursor_bounds().left() - card.left(),
                    px(BLOCK_BODY_PX),
                    "focused {block_id} caret left inset from card must match {BLOCK_BODY_PX}px"
                );
                assert_eq!(
                    card.right() - caret.input_bounds().right(),
                    px(BLOCK_BODY_PX),
                    "focused {block_id} right inset from card must match {BLOCK_BODY_PX}px"
                );
                assert_eq!(
                    caret.input_bounds().top() - (card.top() + px(32.0)),
                    px(BLOCK_BODY_PY),
                    "focused {block_id} top inset below 32px header must match {BLOCK_BODY_PY}px"
                );
            });
        });
    }

    // Focus blk-md, verify prose Editor has 0.0px horizontal shift relative to unfocused Markdown & card bounds.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let ed = this.focus_block("blk-md", window, cx);
            assert!(ed.is_some());
            cx.notify();
        });
    });
    vcx.run_until_parked();

    let (md_trigger_bounds, md_body_center) = vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        view.update(cx, |this, cx| {
            let md_lid = this.local_id_for("blk-md");
            let ed_state = this.blocks.editor_pool.get(md_lid).unwrap().read(cx);
            let ed_bounds = ed_state.input_bounds();
            assert!(
                ed_bounds.size.width > px(300.0),
                "focused editor width collapsed: {:?}",
                ed_bounds
            );
            assert!(
                ed_bounds.size.height > px(40.0),
                "focused editor height collapsed: {:?}",
                ed_bounds
            );
            // Prove prose Editor has line_number_width == 0 AND exact 16px left/right + 8px top inset parity:
            // `d-ed-host.pl(10px) + editor_paddings.left(6px) = 16px`,
            // `d-ed-host.pr(6px) + editor_paddings.right(10px) = 16px`,
            // `editor_paddings.top(8px) = 8px`.
            let caret = ed_state
                .prepaint_caret_geometry()
                .expect("focused prose editor prepainted caret geometry");
            let caret_offset_x = caret.cursor_bounds().left() - caret.input_bounds().left();
            assert_eq!(
                caret_offset_x,
                px(0.0),
                "prose editor must have zero hidden gutter gap (0px inside padded input_bounds), got {:?}",
                caret_offset_x
            );
            let md_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-md").copied())
                .expect("blk-md focused card bounds");
            assert_eq!(
                caret.cursor_bounds().left(),
                unfocused_md.1.left(),
                "focusing Markdown block must have 0.0px horizontal text shift (focused caret {:?} vs unfocused {:?})",
                caret.cursor_bounds().left(),
                unfocused_md.1.left()
            );
            assert_eq!(
                caret.cursor_bounds().left() - md_card.left(),
                px(BLOCK_BODY_PX),
                "focused Markdown caret left inset from card must match exact {BLOCK_BODY_PX}px"
            );
            assert_eq!(
                caret.input_bounds().right(),
                unfocused_md.1.right(),
                "focusing Markdown block must preserve exact right edge / wrap width"
            );
            assert_eq!(
                md_card.right() - caret.input_bounds().right(),
                px(BLOCK_BODY_PX),
                "focused Markdown right inset from card must match exact {BLOCK_BODY_PX}px"
            );
            assert_eq!(
                caret.input_bounds().top() - (md_card.top() + px(32.0)),
                px(BLOCK_BODY_PY),
                "focused Markdown top inset below 32px header must match exact {BLOCK_BODY_PY}px"
            );

            // Anchor bounds for blk-md `...` trigger must have been captured during prepaint.
            let captured = this
                .menus.overflow_anchor_bounds
                .borrow()
                .get("blk-md")
                .copied()
                .expect("blk-md overflow anchor bounds captured");
            assert!(captured.size.width > px(0.0));
            assert!(captured.size.height > px(0.0));
            (captured, ed_bounds.center())
        })
    });

    // Real pointer click on `...` opens the top-level deferred menu on a non-first block
    // (ix > 0) and MUST stay open across multiple consecutive frames (never self-dismissed
    // by VirtualList::measure_item's 0..1 layout probe).
    vcx.simulate_click(md_trigger_bounds.center(), gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    for frame in 0..3 {
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(
                view.read(cx).menus.overflow_menu_block_id.as_deref(),
                Some("blk-md"),
                "overflow menu on non-first block must stay open on frame {frame}"
            );
        });
        vcx.run_until_parked();
    }

    // Clicking `...` a second time toggles the menu closed cleanly.
    vcx.simulate_click(md_trigger_bounds.center(), gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(
            view.read(cx).menus.overflow_menu_block_id,
            None,
            "clicking `...` a second time must toggle overflow menu closed"
        );
    });

    // Scrolling the stream after opening the overflow menu dismisses it.
    vcx.simulate_click(md_trigger_bounds.center(), gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        assert_eq!(
            view.read(cx).menus.overflow_menu_block_id.as_deref(),
            Some("blk-md")
        );
        view.update(cx, |this, cx| {
            this.blocks.scroll_handle.set_offset(point(px(0.0), px(-24.0)));
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
        assert_eq!(
            view.read(cx).menus.overflow_menu_block_id,
            None,
            "scrolling the block stream must dismiss open overflow menu"
        );
        view.update(cx, |this, cx| {
            this.blocks.scroll_handle.set_offset(point(px(0.0), px(0.0)));
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();

    // Open `...` again, then click empty canvas margin -> must dismiss menu AND blur focused block.
    vcx.simulate_click(md_trigger_bounds.center(), gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        assert_eq!(
            view.read(cx).menus.overflow_menu_block_id.as_deref(),
            Some("blk-md")
        );
    });

    // Switch blk-md to Preview mode, then click empty right margin inside stage-b-stream-canvas to blur.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.blocks
                .view_modes
                .insert("blk-md".to_string(), BlockViewMode::Preview);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        TEST_BODY_CONTENT_BOUNDS.with(|m| m.borrow_mut().remove("blk-md"));
        window.refresh();
        window.draw(cx).clear(cx);
        let preview_md = TEST_BODY_CONTENT_BOUNDS
            .with(|m| m.borrow().get("blk-md").copied())
            .expect("blk-md preview body bounds");
        let preview_card = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-md").copied())
            .expect("blk-md preview card bounds");
        assert_eq!(
            preview_md.left(),
            unfocused_md.1.left(),
            "Preview mode left edge must align with unfocused & focused prose text"
        );
        assert_eq!(
            preview_md.right(),
            unfocused_md.1.right(),
            "Preview mode right edge must align with unfocused & focused prose text"
        );
        assert_eq!(
            preview_md.top() - (preview_card.top() + px(32.0)),
            px(BLOCK_BODY_PY),
            "Preview mode top inset below 32px header must match {BLOCK_BODY_PY}px"
        );
    });

    // Click empty canvas margin below the cards inside stage-b-stream-canvas -> blurs blk-md and dismisses overflow menu.
    let canvas_empty_pt = vcx.update(|window, _| {
        let vp = window.viewport_size();
        point(vp.width - px(22.0), vp.height - px(60.0))
    });
    vcx.simulate_click(canvas_empty_pt, gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        assert_eq!(view.read(cx).menus.overflow_menu_block_id, None);
        assert_eq!(view.read(cx).blocks.focused_block_id, None);
    });

    // Real pointer click on the unfocused Preview block card must re-focus it (never trapped!).
    vcx.simulate_click(md_body_center, gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        assert_eq!(
            view.read(cx).blocks.focused_block_id.as_deref(),
            Some("blk-md"),
            "clicking an unfocused Preview block must re-focus it"
        );
    });

    // Focusing another block auto-dismisses menu, and CycleViewMode must NOT trap code blocks.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.menus.overflow_menu_block_id = Some("blk-md".to_string());
            let ed_json = this.focus_block("blk-json", window, cx);
            assert!(ed_json.is_some());
            assert_eq!(this.menus.overflow_menu_block_id, None);
            assert_eq!(this.blocks.focused_block_id.as_deref(), Some("blk-json"));

            window.dispatch_action(Box::new(CycleViewMode), cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        view.update(cx, |this, cx| {
            assert_eq!(this.blocks.view_modes.get("blk-json"), None);
            let json_lid = this.local_id_for("blk-json");
            let json_caret = this
                .blocks
                .editor_pool
                .get(json_lid)
                .unwrap()
                .read(cx)
                .prepaint_caret_geometry()
                .expect("focused code editor prepainted caret geometry");
            let json_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-json").copied())
                .expect("blk-json focused card bounds");
            assert_eq!(
                json_card.right() - json_caret.input_bounds().right(),
                px(BLOCK_BODY_PX),
                "focused code block right inset from card must match {BLOCK_BODY_PX}px"
            );
            assert_eq!(
                json_caret.input_bounds().top() - (json_card.top() + px(32.0)),
                px(BLOCK_BODY_PY),
                "focused code block top inset below 32px header must match {BLOCK_BODY_PY}px"
            );

            // Even if view_modes ever held Preview for a block whose lang changes to json via BlockUpdated,
            // effective_view_mode clamps to Source and BlockUpdated evicts stale Preview mode.
            this.blocks
                .view_modes
                .insert("blk-md".to_string(), BlockViewMode::Preview);
            let mut updated_dto = this.sync.block("blk-md").unwrap().confirmed.clone();
            updated_dto.lang = "json".to_string();
            this.handle_bg_event(BgEvent::BlockUpdated { dto: updated_dto }, window, cx);
            assert_eq!(this.blocks.view_modes.get("blk-md"), None);
            assert_eq!(
                this.effective_view_mode(this.sync.block("blk-md").unwrap()),
                BlockViewMode::Source
            );

            // Restore blk-md to markdown, mount its refreshed Editor into the dispatch tree,
            // then verify OpenLanguagePicker action dismisses open overflow menu.
            let mut restored_dto = this.sync.block("blk-md").unwrap().confirmed.clone();
            restored_dto.lang = "markdown".to_string();
            this.handle_bg_event(BgEvent::BlockUpdated { dto: restored_dto }, window, cx);
            let _ = this.focus_block("blk-md", window, cx);
            this.menus.overflow_menu_block_id = Some("blk-md".to_string());
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
        window.dispatch_action(Box::new(OpenLanguagePicker), cx);
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            assert_eq!(
                this.menus.overflow_menu_block_id, None,
                "OpenLanguagePicker action must dismiss open overflow menu"
            );
            assert_eq!(
                this.overlays.active_modal,
                ActiveModal::LanguagePicker {
                    block_id: "blk-md".to_string()
                }
            );
            this.overlays.active_modal = ActiveModal::None;

            this.blocks
                .view_modes
                .insert("blk-md".to_string(), BlockViewMode::Split);
            cx.notify();
        });
        TEST_CARD_BOUNDS.with(|m| m.borrow_mut().remove("blk-md:split-div"));
        TEST_BODY_CONTENT_BOUNDS.with(|m| m.borrow_mut().remove("blk-md"));
        window.refresh();
        window.draw(cx).clear(cx);
        view.update(cx, |this, cx| {
            // Verify Split view left (Editor) & right (Preview) panes both enforce exact 16px/8px insets.
            let split_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-md").copied())
                .expect("blk-md split card bounds");
            let split_div = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-md:split-div").copied())
                .expect("blk-md split divider bounds");
            let split_preview = TEST_BODY_CONTENT_BOUNDS
                .with(|m| m.borrow().get("blk-md").copied())
                .expect("blk-md split preview pane bounds");
            let md_lid = this.local_id_for("blk-md");
            let split_caret = this
                .blocks
                .editor_pool
                .get(md_lid)
                .unwrap()
                .read(cx)
                .prepaint_caret_geometry()
                .expect("focused Split left editor prepainted caret geometry");
            assert_eq!(
                split_caret.cursor_bounds().left() - split_card.left(),
                px(BLOCK_BODY_PX),
                "Split left editor pane must have exact {BLOCK_BODY_PX}px left inset"
            );
            assert_eq!(
                split_div.left() - split_caret.input_bounds().right(),
                px(BLOCK_BODY_PX),
                "Split left editor pane must have exact {BLOCK_BODY_PX}px right inset before divider"
            );
            assert_eq!(
                split_caret.input_bounds().top() - (split_card.top() + px(32.0)),
                px(BLOCK_BODY_PY),
                "Split left editor pane must have exact {BLOCK_BODY_PY}px top inset"
            );
            assert_eq!(
                split_preview.left() - split_div.right(),
                px(BLOCK_BODY_PX),
                "Split right preview pane must have exact {BLOCK_BODY_PX}px left inset after divider"
            );
            assert_eq!(
                split_card.right() - split_preview.right(),
                px(BLOCK_BODY_PX),
                "Split right preview pane must have exact {BLOCK_BODY_PX}px right inset"
            );
            assert_eq!(
                split_preview.top() - (split_card.top() + px(32.0)),
                px(BLOCK_BODY_PY),
                "Split right preview pane must have exact {BLOCK_BODY_PY}px top inset"
            );

            this.apply_theme_pref(ThemePreference::Dark, window, cx);

            // Locale switch updates warm pooled editors' placeholders too.
            this.apply_locale_pref(Locale::En, window, cx);
            let md_lid = this.local_id_for("blk-md");
            let ph_en = this
                .blocks
                .editor_pool
                .get(md_lid)
                .unwrap()
                .read(cx)
                .presentation()
                .placeholder()
                .to_string();
            assert_eq!(ph_en, "Click to write...");

            this.apply_locale_pref(Locale::ZhCn, window, cx);
            let ph_zh = this
                .blocks
                .editor_pool
                .get(md_lid)
                .unwrap()
                .read(cx)
                .presentation()
                .placeholder()
                .to_string();
            assert_eq!(ph_zh, "点击开始记录...");

            // Open sidebar notebook menu & render it, plus narrow window check (640px).
            this.menus.sidebar_menu_buffer_id = Some("buf-1".to_string());
            cx.notify();
        });
        window.resize(size(px(640.0), px(520.0)));
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            // Canvas blur clears focused block and open menus.
            this.blur_focused_block(window, cx);
            assert_eq!(this.blocks.focused_block_id, None);
            assert_eq!(this.menus.overflow_menu_block_id, None);
            assert_eq!(this.menus.sidebar_menu_buffer_id, None);

            // Buffer switch resets scroll offset to top.
            this.blocks.scroll_handle.set_offset(point(px(0.0), px(-180.0)));
            this.switch_buffer("buf-2".to_string(), cx);
            assert_eq!(this.blocks.scroll_handle.offset().y, px(0.0));
            assert_eq!(
                this.blocks.pending_scroll_reset_buffer_id.as_deref(),
                Some("buf-2")
            );
        });
    });
    vcx.run_until_parked();

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn text_view_markdown_and_code_glyphs_align_to_exact_block_body_insets_under_14px_rem(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::base::text::{CaretAffinity, TextView, TextViewState, TextViewStyle};
    use gpui_kit::component::Root;
    use gpui_kit::{
        AppContext, Entity, IntoElement, ParentElement, Render, Styled, Window, div, px, relative, size,
    };

    struct ProbeView {
        para: Entity<TextViewState>,
        heading: Entity<TextViewState>,
        unfocused_code: Entity<TextViewState>,
        preview_code: Entity<TextViewState>,
        boxes: std::rc::Rc<std::cell::RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    }

    impl Render for ProbeView {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let pal = EditorialPalette::from_cx(cx);
            let record = |key: &'static str, boxes: std::rc::Rc<std::cell::RefCell<HashMap<&'static str, Bounds<Pixels>>>>| {
                canvas(
                    move |bounds, _, _| {
                        boxes.borrow_mut().insert(key, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
            };

            let unfocused_code_style = gpui_kit::StyleRefinement::default()
                .border_0()
                .rounded_none()
                .py(px(BLOCK_BODY_PY))
                .px(px(BLOCK_BODY_PX))
                .text_size(cx.theme().mono_font_size)
                .line_height(relative(1.5));
            let unfocused_tv_style = TextViewStyle::default()
                .with_foreground(pal.text)
                .with_muted_foreground(pal.text_muted)
                .with_code_background(pal.bg_inset)
                .with_border(gpui_kit::transparent_black())
                .with_dark(pal.is_dark)
                .with_code_block(unfocused_code_style);

            let preview_code_style = gpui_kit::StyleRefinement::default()
                .border_0()
                .rounded_none()
                .p(px(0.0))
                .text_size(cx.theme().mono_font_size)
                .line_height(relative(1.5));
            let preview_tv_style = TextViewStyle::default()
                .with_foreground(pal.text)
                .with_muted_foreground(pal.text_muted)
                .with_code_background(gpui_kit::transparent_black())
                .with_border(gpui_kit::transparent_black())
                .with_dark(pal.is_dark)
                .with_code_block(preview_code_style);

            div()
                .size_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .relative()
                        .w(px(500.0))
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .text_base()
                        .line_height(relative(1.6))
                        .child(record("para", self.boxes.clone()))
                        .child(TextView::new(&self.para).selectable(false)),
                )
                .child(
                    div()
                        .relative()
                        .w(px(500.0))
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .text_base()
                        .line_height(relative(1.6))
                        .child(record("heading", self.boxes.clone()))
                        .child(TextView::new(&self.heading).selectable(false)),
                )
                .child(
                    div()
                        .relative()
                        .w(px(500.0))
                        .child(record("unfocused_code", self.boxes.clone()))
                        .child(
                            TextView::new(&self.unfocused_code)
                                .style(unfocused_tv_style)
                                .selectable(false)
                                .code_block_actions(|_, _, _| div().into_any_element()),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w(px(500.0))
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .child(record("preview_code", self.boxes.clone()))
                        .child(
                            TextView::new(&self.preview_code)
                                .style(preview_tv_style)
                                .selectable(false)
                                .code_block_actions(|_, _, _| div().into_any_element()),
                        ),
                )
        }
    }

    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    let boxes = std::rc::Rc::new(std::cell::RefCell::new(HashMap::new()));
    let mut probe_view: Option<Entity<ProbeView>> = None;
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        let para = cx.new(|cx| TextViewState::markdown("Plain paragraph line", cx).hit_testable(true));
        let heading = cx.new(|cx| TextViewState::markdown("# Heading\nBody", cx).hit_testable(true));
        let fenced = wrap_fenced_code("json", "{\"ok\":true}");
        let unfocused_code = cx.new(|cx| TextViewState::markdown(&fenced, cx).hit_testable(true));
        let preview_code = cx.new(|cx| TextViewState::markdown(&fenced, cx).hit_testable(true));
        let pv = cx.new(|_| ProbeView {
            para,
            heading,
            unfocused_code,
            preview_code,
            boxes: boxes.clone(),
        });
        probe_view = Some(pv.clone());
        Root::new(pv, window, cx)
    });
    let pv = probe_view.unwrap();
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        window.resize(size(px(800.0), px(600.0)));
        window.refresh();
        window.draw(cx).clear(cx);
        assert_eq!(window.rem_size(), px(14.0));

        let view = pv.read(cx);
        let measured = boxes.borrow();

        let check_glyph = |key: &str, state: &Entity<TextViewState>, offset: usize| {
            let container = *measured
                .get(key)
                .unwrap_or_else(|| panic!("missing box for {key}"));
            let glyph = state
                .read(cx)
                .bounds_for_source_offset(offset, CaretAffinity::Downstream)
                .unwrap_or_else(|| panic!("missing painted glyph bounds for {key} at offset {offset}"));
            assert_eq!(
                glyph.left() - container.left(),
                px(BLOCK_BODY_PX),
                "{key} actual painted glyph left inset must be exact {BLOCK_BODY_PX}px, got {:?}",
                glyph.left() - container.left()
            );
            assert_eq!(
                glyph.top() - container.top(),
                px(BLOCK_BODY_PY),
                "{key} actual painted glyph top inset must be exact {BLOCK_BODY_PY}px, got {:?}",
                glyph.top() - container.top()
            );
        };

        check_glyph("para", &view.para, 0);
        // "# Heading" -> 'H' is at byte offset 2.
        check_glyph("heading", &view.heading, 2);
        // "```json\n{\"ok\":true}\n```" -> '{' is at byte offset 8.
        check_glyph("unfocused_code", &view.unfocused_code, 8);
        check_glyph("preview_code", &view.preview_code, 8);
    });
}

#[gpui_kit::test]
fn focused_dirty_no_bounce_and_caret_autoscroll_and_sync_grace(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::component::Root;

    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    let dir = std::env::temp_dir().join(format!("mynote-desktop-caret-scroll-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();
    let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view created");

    // Seed 14 multi-line blocks (~1400px total) so the bottom block genuinely overflows the viewport.
    let blocks: Vec<BlockDto> = (0..14)
        .map(|i| BlockDto {
            id: format!("blk-{i}"),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Main".to_string()),
            lang: "markdown".to_string(),
            content: Some(format!("Line {i}-1\nLine {i}-2\nLine {i}-3")),
            position: format!("a{i:02}"),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec![format!("op-{i}")],
            display_op_id: Some(format!("op-{i}")),
            has_conflict: false,
            versions: vec![],
            updated_at_ms: 0,
        })
        .collect();

    vcx.update(|window, cx| {
        window.resize(size(px(1000.0), px(460.0)));
        view.update(cx, |this, cx| {
            this.conn.connected_port = Some(19876);
            let conn_gen = this.sync.generation();
            let _ = this.sync.on_ws_frame(
                conn_gen,
                crate::protocol::LocalWsFrame::BuffersChanged {
                    upserted: vec![crate::protocol::BufferDto {
                        id: "buf-1".to_string(),
                        name: "Main".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(blocks.len()),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, seq) = this.sync.begin_buffer_load("buf-1".to_string());
            this.handle_bg_event(
                BgEvent::BufferBlocksOk {
                    conn_gen: cg,
                    buffer_id: "buf-1".to_string(),
                    req_seq: seq,
                    blocks,
                },
                window,
                cx,
            );

            // 1) Focused block height MUST NOT jump by 22px when becoming dirty ("未保存").
            let entry_clean = this.sync.block("blk-13").unwrap().clone();
            let h_clean = estimate_daemon_block_height(
                &entry_clean,
                BlockViewMode::Source,
                800.0,
                false,
                true,
                true,
                false,
            );
            let mut entry_dirty = entry_clean;
            entry_dirty.draft_text.push('x');
            let h_dirty = estimate_daemon_block_height(
                &entry_dirty,
                BlockViewMode::Source,
                800.0,
                false,
                true,
                true,
                false,
            );
            assert!(
                (h_clean - h_dirty).abs() < 0.01,
                "focused header inline status must not bounce card height: clean={h_clean}, dirty={h_dirty}"
            );

            // 2) Entering `pending_offline` from `synced` during normal save starts 6s grace
            // (so topbar shows syncing instead of flashing amber Offline).
            this.handle_bg_event(
                BgEvent::WsFrame {
                    conn_gen: this.sync.generation(),
                    frame: crate::protocol::LocalWsFrame::SyncStatus {
                        state: "pending_offline".to_string(),
                        last_seq: 10,
                        pending_ops: Some(1),
                        latest_client_version: None,
                        min_client_version: None,
                        update_available: None,
                        upgrade_required: None,
                    },
                },
                window,
                cx,
            );
            assert!(
                this.conn
                    .pending_offline_since
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(6)),
                "normal post-save pending_offline must enter transient grace window"
            );

            // 3) Focus bottom block blk-13, scroll to bottom, then append 8 new lines and place
            // caret at end -> outer virtual list must auto-scroll so caret stays inside viewport.
            let _ = this.focus_block("blk-13", window, cx).unwrap();
            this.blocks
                .scroll_handle
                .scroll_to_item(13, ScrollStrategy::Bottom);
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();

    let scroll_before = vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let before = view.read(cx).blocks.scroll_handle.offset().y;
        view.update(cx, |this, cx| {
            let lid = this.local_id_for("blk-13");
            let ed = this.blocks.editor_pool.get(lid).unwrap().clone();
            let grown = "Line 13-1\nLine 13-2\nLine 13-3\nNew4\nNew5\nNew6\nNew7\nNew8\nNew9\nNew10\nNew11";
            ed.update(cx, |st, cx| {
                st.set_value(grown, window, cx);
                st.set_cursor_position(gpui_kit::component::input::Position::new(10, 5), window, cx);
            });
            this.on_editor_text_changed("blk-13", grown.to_string());
            cx.notify();
        });
        before
    });
    vcx.run_until_parked();

    // Render frames so prepaint captures grown caret & deferred callback adjusts outer scroll.
    for _ in 0..3 {
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();
    }

    vcx.update(|_, cx| {
        let this = view.read(cx);
        let scroll_after = this.blocks.scroll_handle.offset().y;
        let stream_bounds = *this.blocks.stream_canvas_bounds.borrow();
        let lid = this.blocks.id_map.get("blk-13").copied().unwrap();
        let caret = this
            .blocks.editor_pool
            .get(lid)
            .unwrap()
            .read(cx)
            .prepaint_caret_geometry()
            .map(|g| g.cursor_bounds());
        assert!(
            scroll_after < scroll_before - px(40.0),
            "outer virtual list must auto-scroll down as bottom block grows: before={scroll_before:?}, after={scroll_after:?}, blocks={}, stream={stream_bounds:?}, caret={caret:?}, pending={}",
            this.sync.ordered_blocks().len(),
            this.blocks.pending_scroll_caret_into_view,
        );
        let stream_bounds = stream_bounds.expect("stream bounds captured");
        let caret = caret.expect("caret geometry painted");
        assert!(
            caret.bottom() <= stream_bounds.bottom(),
            "caret bottom ({:?}) must stay inside stream viewport bottom ({:?})",
            caret.bottom(),
            stream_bounds.bottom()
        );
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn alert_banner_manual_close_and_5s_auto_dismiss_and_clip_cleanup_events(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::component::Root;

    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    let dir = std::env::temp_dir().join(format!(
        "mn-alert-cleanup-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&dir);

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();
    let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view created");

    // 1) Inject CLIP_SECRET_BLOCKED with details.pattern -> localized message (no "收到系统告警"),
    //    Warn severity, and 5s auto-dismiss TTL.
    vcx.update(|window, cx| {
        window.resize(size(px(1080.0), px(720.0)));
        view.update(cx, |this, cx| {
            this.conn.connected_port = Some(19876);
            let conn_gen = this.sync.generation();
            this.handle_bg_event(
                BgEvent::WsFrame {
                    conn_gen,
                    frame: crate::protocol::LocalWsFrame::Alert {
                        code: "CLIP_SECRET_BLOCKED".to_string(),
                        message: None,
                        details: Some(serde_json::json!({ "pattern": "openai_api_key" })),
                    },
                },
                window,
                cx,
            );
            let banner = this
                .conn
                .alert_banner
                .as_ref()
                .expect("warn alert banner must appear");
            assert_eq!(banner.code, "CLIP_SECRET_BLOCKED");
            assert!(
                banner.message.contains("openai_api_key"),
                "expected pattern in localized message, got: {}",
                banner.message
            );
            assert!(
                !banner.message.contains("收到系统告警"),
                "must not fall back to generic system alert text: {}",
                banner.message
            );
            assert_eq!(banner.severity, AlertBannerSeverity::Warn);
            assert_eq!(
                banner.auto_dismiss_after,
                Some(Duration::from_secs(ALERT_BANNER_AUTO_DISMISS_SECS))
            );
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();

    // 2) Real click on the probed alert-banner-dismiss button clears the banner immediately.
    let dismiss_bounds = TEST_CARD_BOUNDS
        .with(|m| m.borrow().get("alert-banner-dismiss").copied())
        .expect("alert-banner-dismiss bounds must be painted");
    vcx.simulate_click(dismiss_bounds.center(), gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert!(
            view.read(cx).conn.alert_banner.is_none(),
            "clicking dismiss button must close alert banner"
        );
    });

    // 3) Re-inject CLIP_SECRET_BLOCKED and verify 5s auto-dismiss boundary in drain_bg_events.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let conn_gen = this.sync.generation();
            this.handle_bg_event(
                BgEvent::WsFrame {
                    conn_gen,
                    frame: crate::protocol::LocalWsFrame::Alert {
                        code: "CLIP_SECRET_BLOCKED".to_string(),
                        message: None,
                        details: Some(serde_json::json!({ "pattern": "openai_api_key" })),
                    },
                },
                window,
                cx,
            );
            this.conn.alert_banner.as_mut().unwrap().shown_at = Instant::now() - Duration::from_secs(4);
            let _ = this.drain_bg_events(window, cx);
            assert!(
                this.conn.alert_banner.is_some(),
                "warn banner must stay visible at 4s (< 5s)"
            );

            this.conn.alert_banner.as_mut().unwrap().shown_at = Instant::now() - Duration::from_secs(5);
            let drained = this.drain_bg_events(window, cx);
            assert!(drained >= 1, "expired banner must bump drain count");
            assert!(
                this.conn.alert_banner.is_none(),
                "warn banner must auto-dismiss at >= 5s"
            );
        });
    });

    // 4) DEVICE_REVOKED is Error severity, does NOT auto-dismiss after 30s, but closes via click.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let conn_gen = this.sync.generation();
            this.handle_bg_event(
                BgEvent::WsFrame {
                    conn_gen,
                    frame: crate::protocol::LocalWsFrame::Alert {
                        code: "DEVICE_REVOKED".to_string(),
                        message: None,
                        details: None,
                    },
                },
                window,
                cx,
            );
            let banner = this.conn.alert_banner.as_ref().expect("error banner shown");
            assert_eq!(banner.severity, AlertBannerSeverity::Error);
            assert_eq!(banner.auto_dismiss_after, None);
            this.conn.alert_banner.as_mut().unwrap().shown_at = Instant::now() - Duration::from_secs(30);
            let _ = this.drain_bg_events(window, cx);
            assert!(
                this.conn.alert_banner.is_some(),
                "error banner must not auto-dismiss"
            );
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();
    let err_dismiss_bounds = TEST_CARD_BOUNDS
        .with(|m| m.borrow().get("alert-banner-dismiss").copied())
        .expect("error alert dismiss bounds captured");
    vcx.simulate_click(err_dismiss_bounds.center(), gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert!(view.read(cx).conn.alert_banner.is_none());
    });

    // 5) CLIENT_UPGRADE_REQUIRED and SHRED_PENDING_CONFIRM update dedicated state without
    //    creating duplicate generic alert_banner entries.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let conn_gen = this.sync.generation();
            this.handle_bg_event(
                BgEvent::WsFrame {
                    conn_gen,
                    frame: crate::protocol::LocalWsFrame::Alert {
                        code: "CLIENT_UPGRADE_REQUIRED".to_string(),
                        message: None,
                        details: Some(serde_json::json!({ "min_version": "9.9.9" })),
                    },
                },
                window,
                cx,
            );
            assert!(this.sync.upgrade_required());
            assert!(this.conn.alert_banner.is_none());

            this.handle_bg_event(
                BgEvent::WsFrame {
                    conn_gen,
                    frame: crate::protocol::LocalWsFrame::Alert {
                        code: "SHRED_PENDING_CONFIRM".to_string(),
                        message: None,
                        details: Some(serde_json::json!({ "pending_confirm_count": 2 })),
                    },
                },
                window,
                cx,
            );
            assert_eq!(this.sync.trash_pending_confirm(), 2);
            assert!(this.conn.alert_banner.is_none());

            // 6) Clipboard cleanup BgEvent state transitions: preview -> error -> local clear.
            this.drawers.clipboard_drawer.cleanup_open = true;
            this.drawers.clipboard_drawer.cleanup_busy = true;
            this.drawers
                .clipboard_drawer
                .items
                .push(crate::protocol::ClipItemDto {
                    clip_id: "clip-1".to_string(),
                    clip_kid: "k1".to_string(),
                    device_id: "d1".to_string(),
                    kind: "text".to_string(),
                    mime: "text/plain".to_string(),
                    source_mode: "manual".to_string(),
                    created_at_ms: 1,
                    expires_at_ms: 99999,
                    text_preview: Some("hello".to_string()),
                    has_blob: false,
                    blob_bytes: None,
                    blob_sha256: None,
                    width: None,
                    height: None,
                    thumb_mime: None,
                    thumb_data_url: None,
                    cached_locally: true,
                });
            this.drawers.clipboard_drawer.total_count = 1;
            this.drawers.clipboard_drawer.lightbox_clip_id = Some("clip-1".to_string());

            this.handle_bg_event(
                BgEvent::ClipPrunePreviewOk {
                    resp: crate::protocol::ClipPruneResponse {
                        dry_run: true,
                        scope: "local".to_string(),
                        matched_count: 3,
                        deleted_count: 0,
                        freed_bytes: 2048,
                        local: None,
                        cloud: None,
                        cloud_quota: None,
                    },
                },
                window,
                cx,
            );
            assert!(!this.drawers.clipboard_drawer.cleanup_busy);
            assert!(
                this.drawers
                    .clipboard_drawer
                    .cleanup_preview_text
                    .as_deref()
                    .is_some_and(|p| p.contains('3'))
            );

            this.drawers.clipboard_drawer.cleanup_busy = true;
            this.handle_bg_event(
                BgEvent::ClipCleanupErr {
                    message: "清理失败：test error".to_string(),
                },
                window,
                cx,
            );
            assert!(!this.drawers.clipboard_drawer.cleanup_busy);
            assert_eq!(
                this.drawers.clipboard_drawer.cleanup_error.as_deref(),
                Some("清理失败：test error")
            );

            this.drawers.clipboard_drawer.cleanup_busy = true;
            this.handle_bg_event(
                BgEvent::ClipCleanupDone {
                    deleted_count: 1,
                    freed_bytes: 512,
                    cloud_quota: None,
                    cleared_local: true,
                },
                window,
                cx,
            );
            assert!(!this.drawers.clipboard_drawer.cleanup_busy);
            assert!(this.drawers.clipboard_drawer.cleanup_error.is_none());
            assert!(this.drawers.clipboard_drawer.cleanup_preview_text.is_none());
            assert!(this.drawers.clipboard_drawer.items.is_empty());
            assert_eq!(this.drawers.clipboard_drawer.total_count, 0);
            assert!(this.drawers.clipboard_drawer.lightbox_clip_id.is_none());
        });
    });

    // 7) ClipboardPanelActions callbacks toggle cleanup and update scope/rule while clearing stale preview/error.
    vcx.update(|window, cx| {
        let actions = view.update(cx, |this, cx| {
            this.drawers.clipboard_drawer.cleanup_open = false;
            this.drawers.clipboard_drawer.cleanup_preview_text = Some("stale preview".to_string());
            this.drawers.clipboard_drawer.cleanup_error = Some("stale error".to_string());
            this.build_clipboard_panel_actions(cx)
        });

        (actions.on_toggle_cleanup.as_ref().unwrap())(window, cx);
        view.update(cx, |this, _| {
            assert!(this.drawers.clipboard_drawer.cleanup_open);
            assert!(this.drawers.clipboard_drawer.cleanup_preview_text.is_none());
            assert!(this.drawers.clipboard_drawer.cleanup_error.is_none());
            this.drawers.clipboard_drawer.cleanup_preview_text = Some("stale preview".to_string());
            this.drawers.clipboard_drawer.cleanup_error = Some("stale error".to_string());
        });

        (actions.on_select_cleanup_scope.as_ref().unwrap())(
            crate::protocol::ClipDeleteScope::Cloud,
            window,
            cx,
        );
        view.update(cx, |this, _| {
            assert_eq!(
                this.drawers.clipboard_drawer.cleanup_scope,
                crate::protocol::ClipDeleteScope::Cloud
            );
            assert!(this.drawers.clipboard_drawer.cleanup_preview_text.is_none());
            assert!(this.drawers.clipboard_drawer.cleanup_error.is_none());
            this.drawers.clipboard_drawer.cleanup_preview_text = Some("stale preview".to_string());
            this.drawers.clipboard_drawer.cleanup_error = Some("stale error".to_string());
        });

        (actions.on_select_cleanup_rule.as_ref().unwrap())(
            crate::workbench_panels::ClipCleanupRule::ImagesOnly,
            window,
            cx,
        );
        view.update(cx, |this, _| {
            assert_eq!(
                this.drawers.clipboard_drawer.cleanup_rule,
                crate::workbench_panels::ClipCleanupRule::ImagesOnly
            );
            assert!(this.drawers.clipboard_drawer.cleanup_preview_text.is_none());
            assert!(this.drawers.clipboard_drawer.cleanup_error.is_none());
        });
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn estimate_daemon_block_height_accounts_for_nested_list_spacing_and_fences() {
    let plain_lines = (0..12)
        .map(|i| format!("Plain item {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let nested_list = (0..12)
        .map(|i| {
            let indent = if i % 3 == 0 {
                ""
            } else if i % 3 == 1 {
                "  "
            } else {
                "    "
            };
            format!("{indent}- Nested item {i} with token `/Volumes/fanxiang/github/agent-hub`")
        })
        .collect::<Vec<_>>()
        .join("\n");

    let plain_entry = make_entry("markdown", &plain_lines);
    let list_entry = make_entry("markdown", &nested_list);

    let plain_h = estimate_daemon_block_height(
        &plain_entry,
        BlockViewMode::Source,
        760.0,
        false,
        false,
        false,
        false,
    );
    let list_h = estimate_daemon_block_height(
        &list_entry,
        BlockViewMode::Source,
        760.0,
        false,
        false,
        false,
        false,
    );
    assert!(
        list_h > plain_h + 25.0,
        "nested list with item gaps and narrower indented width must estimate taller than plain lines: list_h={list_h}, plain_h={plain_h}"
    );

    let with_mermaid = make_entry(
        "markdown",
        "Intro paragraph\n\n```mermaid\nflowchart TD\n  A --> B\n  B --> C\n```\n\nOutro",
    );
    let mermaid_md_h = estimate_daemon_block_height(
        &with_mermaid,
        BlockViewMode::Preview,
        760.0,
        false,
        false,
        false,
        false,
    );
    assert!(
        mermaid_md_h > 250.0,
        "embedded mermaid fence in Markdown must include diagram headroom, got {mermaid_md_h}"
    );
}

#[gpui_kit::test]
fn preview_and_reading_mode_cards_never_clip_wrapped_lists_async_markdown_or_mermaid(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::component::Root;

    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    let dir = std::env::temp_dir().join(format!(
        "mn-preview-noclip-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&dir);

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();
    let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view created");

    let nested_list_md = concat!(
        "- 条 run 正常 done (LayerFS 调研)。needs_approval 运行 = 0。\n",
        "- 唯一未确认原生交互：pi@macmini `/Volumes/fanxiang/github/agent-hub` 「是否批准执行 ael lock」，创建于 2026-12-12 16:32 CST，`open_interaction_count=1`。判断为陈旧残留 (`agent-hub` / `ahub-assistant` 的 ael lock 早已按授权完成并随 v1.0.0 上线)，只需在 Web UI 点掉 ack，不单独打扰。\n",
        "  - nodes: macmini、mbp 均 online 且 slots 全空闲；list_nodes 输出被截断，omarchy 在线状态本次未能直接确认 (不据此下离线结论)。\n",
        "  - 噪音控制：今日 9:00 与 `weekly-advance-briefing` 同刻，本条不再重复出声，待办与待确认事项随周简报呈现。\n",
        "  - 提醒：今日 10:00 有 `pms-flow-info-diag-history-followup` 轻量确认。\n",
        "- 2026-12-14 16:16 已按时触发 `pms_flow_info` 诊断履历跟进 (一次性提醒)。现查结论：`agent-hub` runs 与 `memctl` 均无该需求的任何交付物/线程记录 (`list_threads q=pms` 为空、近 20 条 runs 无相关)，说明这条线完全在用户自己的渠道里推进，我这边无从核实「文档是否已发出」。已在提醒里把 3 个易反复改点 (字段范围 / 展示与接口位置 / 兼容与迁移) 列成待确认项，并把「起一版骨架 (字段清单 + 出入参 diff + 迁移方案 + 验收点)」作为可选下一步等用户点头，未擅自开工。\n",
        "  - 2026-12-14 10:00 收口 (本职 | `pms_flow_info` 诊断履历需求，给刘鹤磊)：用户答复该需求已完成，待发布上线，文档待确认发出时机。\n",
        "    - 补充子项 A：`check_architecture_boundaries_and_sync_status` 长标识符折行验证。\n",
        "    - 补充子项 B：`crates/mynote-desktop/src/daemon_workbench.rs` 路径与多级缩进。\n",
        "    - 补充子项 C：末尾收尾列表项，必须完整显示在卡片底部，不允许被截断。"
    );

    let rich_md = concat!(
        "# 架构与发布检查\n\n",
        "> 引用说明：确保长列表、表格、引用块与围栏代码块均按真实高度展开。\n\n",
        "| 模块 | 状态 | 备注 |\n",
        "| --- | --- | --- |\n",
        "| `mynote-desktop` | 已上线 | 实测 `TextView` 真实布局高度回写 |\n",
        "| `mynote-store` | 已锁定 | 零 Tier 2 明文落盘 |\n\n",
        "```rust\n",
        "fn verify_preview_no_clip(card_h: f32, flow_h: f32) -> bool {\n",
        "    card_h >= flow_h\n",
        "}\n",
        "```\n\n",
        "1. 第一步验证读取模式\n",
        "2. 第二步验证 Preview / Split 模式\n",
        "3. 第三步验证窄屏折行自愈"
    );

    let mut long_async_md = String::from("# Async Large Markdown (>4 KiB)\n\n");
    for i in 0..75 {
        long_async_md.push_str(&format!(
            "- 第 {i:02} 条异步长列表记录：验证超过 MAX_SYNC_FULL_REPLACE_BYTES (4096B) 后的后台解析与高度自愈 `long_identifier_{i:02}_alpha_beta_gamma`\n"
        ));
    }
    assert!(
        long_async_md.len() > 4096,
        "async markdown fixture must exceed 4 KiB sync threshold"
    );

    let tall_mermaid = concat!(
        "flowchart TD\n",
        "  N1[Start] --> N2[Parse Markdown]\n",
        "  N2 --> N3[Render Mermaid]\n",
        "  N3 --> N4[Measure Prepaint]\n",
        "  N4 --> N5[Queue Height]\n",
        "  N5 --> N6[Flush Next Frame]\n",
        "  N6 --> N7[Verify No Clip]\n",
        "  N7 --> N8[Done]"
    );

    let blocks = vec![
        BlockDto {
            id: "blk-nested-list".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Inbox".to_string()),
            position: "a0".to_string(),
            lang: "markdown".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-1".to_string()],
            display_op_id: Some("op-1".to_string()),
            has_conflict: false,
            content: Some(nested_list_md.to_string()),
            versions: vec![],
            updated_at_ms: 1,
        },
        BlockDto {
            id: "blk-rich-md".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Inbox".to_string()),
            position: "a1".to_string(),
            lang: "markdown".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-2".to_string()],
            display_op_id: Some("op-2".to_string()),
            has_conflict: false,
            content: Some(rich_md.to_string()),
            versions: vec![],
            updated_at_ms: 2,
        },
        BlockDto {
            id: "blk-long-async".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Inbox".to_string()),
            position: "a2".to_string(),
            lang: "markdown".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-3".to_string()],
            display_op_id: Some("op-3".to_string()),
            has_conflict: false,
            content: Some(long_async_md),
            versions: vec![],
            updated_at_ms: 3,
        },
        BlockDto {
            id: "blk-tall-mermaid".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Inbox".to_string()),
            position: "a3".to_string(),
            lang: "mermaid".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-4".to_string()],
            display_op_id: Some("op-4".to_string()),
            has_conflict: false,
            content: Some(tall_mermaid.to_string()),
            versions: vec![],
            updated_at_ms: 4,
        },
    ];

    vcx.simulate_resize(size(px(1080.0), px(720.0)));
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.conn.connected_port = Some(19876);
            let conn_gen = this.sync.generation();
            let _ = this.sync.on_ws_frame(
                conn_gen,
                crate::protocol::LocalWsFrame::BuffersChanged {
                    upserted: vec![crate::protocol::BufferDto {
                        id: "buf-1".to_string(),
                        name: "Inbox".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(blocks.len()),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, seq) = this.sync.begin_buffer_load("buf-1".to_string());
            let _ = this.sync.apply_buffer_blocks(cg, "buf-1", seq, blocks);
            this.apply_theme_pref(ThemePreference::Light, window, cx);
            cx.notify();
        });
    });

    let settle = |vcx: &mut gpui_kit::VisualTestContext, rounds: usize| {
        for _ in 0..rounds {
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.simulate_next_frame(cx);
                TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                TEST_FLOW_BOUNDS.with(|m| m.borrow_mut().clear());
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.simulate_next_frame(cx);
            TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
            TEST_FLOW_BOUNDS.with(|m| m.borrow_mut().clear());
            window.refresh();
            window.draw(cx).clear(cx);
        });
    };

    // 1) Unfocused reading mode at top: nested list + rich markdown must never clip.
    settle(vcx, 4);
    let (wide_nested_card_h, wide_rich_card_h) = vcx.update(|_, cx| {
        let nested_card = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-nested-list").copied())
            .expect("blk-nested-list card bounds");
        let nested_flow = TEST_FLOW_BOUNDS
            .with(|m| m.borrow().get("blk-nested-list").copied())
            .expect("blk-nested-list flow bounds");
        assert!(
            nested_card.size.height >= nested_flow.size.height - px(0.5),
            "blk-nested-list reading mode must not clip: card={:?}, flow={:?}",
            nested_card.size,
            nested_flow.size
        );
        assert!(
            nested_card.size.height <= nested_flow.size.height + px(2.5),
            "blk-nested-list should not leave dead whitespace: card={:?}, flow={:?}",
            nested_card.size,
            nested_flow.size
        );

        let rich_card = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-rich-md").copied())
            .expect("blk-rich-md card bounds");
        let rich_flow = TEST_FLOW_BOUNDS
            .with(|m| m.borrow().get("blk-rich-md").copied())
            .expect("blk-rich-md flow bounds");
        assert!(
            rich_card.size.height >= rich_flow.size.height - px(0.5),
            "blk-rich-md reading mode must not clip: card={:?}, flow={:?}",
            rich_card.size,
            rich_flow.size
        );
        assert!(
            rich_card.size.height <= rich_flow.size.height + px(2.5),
            "blk-rich-md reading mode should fit tightly without dead whitespace: card={:?}, flow={:?}",
            rich_card.size,
            rich_flow.size
        );
        assert!(
            view.read(cx).measure.pending_measured_updates.borrow().is_empty(),
            "settled frame must leave pending_measured_updates empty"
        );
        (nested_card.size.height, rich_card.size.height)
    });

    // Fixed-point stability check across 3 extra frames (0.0px drift, no oscillation).
    for frame in 0..3 {
        vcx.update(|window, cx| {
            assert_eq!(
                window.simulate_next_frame(cx),
                0,
                "settled frame {frame} must not schedule additional next_frame callbacks"
            );
            TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
            window.refresh();
            window.draw(cx).clear(cx);
            let nested_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-nested-list").copied())
                .expect("blk-nested-list card bounds on stability check");
            let rich_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-rich-md").copied())
                .expect("blk-rich-md card bounds on stability check");
            assert_eq!(
                nested_card.size.height, wide_nested_card_h,
                "blk-nested-list height drifted on stability frame {frame}"
            );
            assert_eq!(
                rich_card.size.height, wide_rich_card_h,
                "blk-rich-md height drifted on stability frame {frame}"
            );
            assert!(view.read(cx).measure.pending_measured_updates.borrow().is_empty());
        });
    }

    // 2) Scroll to > 4 KiB async Markdown block and verify full height after background parse.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.blocks.scroll_handle.scroll_to_item(2, ScrollStrategy::Top);
            cx.notify();
        });
    });
    settle(vcx, 6);
    vcx.update(|_, _| {
        let card = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-long-async").copied())
            .expect("blk-long-async card bounds");
        let flow = TEST_FLOW_BOUNDS
            .with(|m| m.borrow().get("blk-long-async").copied())
            .expect("blk-long-async flow bounds");
        assert!(
            flow.size.height > px(500.0),
            "async >4KiB Markdown must have finished parsing into full height, got {:?}",
            flow.size
        );
        assert!(
            card.size.height >= flow.size.height - px(0.5),
            "blk-long-async must not clip: card={:?}, flow={:?}",
            card.size,
            flow.size
        );
    });

    // 3) Scroll to tall Mermaid block and verify diagram fits cleanly even when > 220px.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.blocks.scroll_handle.scroll_to_item(3, ScrollStrategy::Top);
            cx.notify();
        });
    });
    settle(vcx, 4);
    vcx.update(|_, _| {
        let card = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-tall-mermaid").copied())
            .expect("blk-tall-mermaid card bounds");
        let flow = TEST_FLOW_BOUNDS
            .with(|m| m.borrow().get("blk-tall-mermaid").copied())
            .expect("blk-tall-mermaid flow bounds");
        assert!(
            card.size.height > px(260.0),
            "blk-tall-mermaid must expand beyond initial 220px diagram estimate, got {:?}",
            card.size
        );
        assert!(
            card.size.height >= flow.size.height - px(0.5),
            "blk-tall-mermaid must not clip: card={:?}, flow={:?}",
            card.size,
            flow.size
        );
        assert!(
            card.size.height <= flow.size.height + px(2.5),
            "blk-tall-mermaid should fit tightly: card={:?}, flow={:?}",
            card.size,
            flow.size
        );
    });

    // 4) Return to top and test explicit BlockViewMode::Preview (unfocused + focused).
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.blocks.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
            this.blocks
                .view_modes
                .insert("blk-nested-list".to_string(), BlockViewMode::Preview);
            let _ = this.focus_block("blk-nested-list", window, cx);
            cx.notify();
        });
    });
    settle(vcx, 4);
    vcx.update(|_, _| {
        let card = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-nested-list").copied())
            .expect("blk-nested-list focused preview card bounds");
        let flow = TEST_FLOW_BOUNDS
            .with(|m| m.borrow().get("blk-nested-list").copied())
            .expect("blk-nested-list focused preview flow bounds");
        assert!(
            card.size.height >= flow.size.height - px(0.5),
            "focused Preview mode must not clip: card={:?}, flow={:?}",
            card.size,
            flow.size
        );
    });

    // 5) Test focused BlockViewMode::Split (preview pane inside split must not clip).
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.blocks
                .view_modes
                .insert("blk-nested-list".to_string(), BlockViewMode::Split);
            cx.notify();
        });
    });
    settle(vcx, 4);
    vcx.update(|_, _| {
        let card = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-nested-list").copied())
            .expect("blk-nested-list split card bounds");
        let split_prev_flow = TEST_FLOW_BOUNDS
            .with(|m| m.borrow().get("blk-nested-list:split-preview").copied())
            .expect("blk-nested-list split preview flow bounds");
        let min_required = split_prev_flow.size.height + px(2.0 * BLOCK_BODY_PY + 32.0);
        assert!(
            card.size.height >= min_required - px(0.5),
            "focused Split preview pane must not clip: card={:?}, split_prev_flow={:?}, required={:?}",
            card.size,
            split_prev_flow.size,
            min_required
        );
    });

    // 6) Resize to narrow viewport (620x720) in unfocused Preview mode -> wraps more lines & re-measures cleanly.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.blur_focused_block(window, cx);
            this.blocks
                .view_modes
                .insert("blk-nested-list".to_string(), BlockViewMode::Preview);
            cx.notify();
        });
    });
    vcx.simulate_resize(size(px(620.0), px(720.0)));
    settle(vcx, 4);
    vcx.update(|_, _| {
        let narrow_card = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-nested-list").copied())
            .expect("blk-nested-list narrow card bounds");
        let narrow_flow = TEST_FLOW_BOUNDS
            .with(|m| m.borrow().get("blk-nested-list").copied())
            .expect("blk-nested-list narrow flow bounds");
        assert!(
            narrow_card.size.height > wide_nested_card_h,
            "narrow viewport must expand wrapped nested list height: wide={wide_nested_card_h:?}, narrow={:?}",
            narrow_card.size.height
        );
        assert!(
            narrow_card.size.height >= narrow_flow.size.height - px(0.5),
            "narrow Preview mode must not clip: card={:?}, flow={:?}",
            narrow_card.size,
            narrow_flow.size
        );
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn focused_source_block_height_converges_without_runaway_growth_and_shrinks_on_delete(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::component::Root;

    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    let dir = std::env::temp_dir().join(format!("mynote-desktop-focused-height-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();
    let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view created");

    let ten_lines = (1..=10)
        .map(|i| format!("Line {i}: focused block stability check"))
        .collect::<Vec<_>>()
        .join("\n");
    let rust_code = "fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}";

    let blocks = vec![
        BlockDto {
            id: "blk-md-grow".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Main".to_string()),
            position: "a0".to_string(),
            lang: "markdown".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-1".to_string()],
            display_op_id: Some("op-1".to_string()),
            has_conflict: false,
            content: Some(ten_lines),
            versions: vec![],
            updated_at_ms: 1,
        },
        BlockDto {
            id: "blk-rs-grow".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Main".to_string()),
            position: "a1".to_string(),
            lang: "rust".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-2".to_string()],
            display_op_id: Some("op-2".to_string()),
            has_conflict: false,
            content: Some(rust_code.to_string()),
            versions: vec![],
            updated_at_ms: 2,
        },
    ];

    vcx.simulate_resize(size(px(1040.0), px(720.0)));
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.conn.connected_port = Some(19876);
            let conn_gen = this.sync.generation();
            let _ = this.sync.on_ws_frame(
                conn_gen,
                crate::protocol::LocalWsFrame::BuffersChanged {
                    upserted: vec![crate::protocol::BufferDto {
                        id: "buf-1".to_string(),
                        name: "Main".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(blocks.len()),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, seq) = this.sync.begin_buffer_load("buf-1".to_string());
            let _ = this.sync.apply_buffer_blocks(cg, "buf-1", seq, blocks);
            this.apply_theme_pref(ThemePreference::Light, window, cx);
            let _ = this.focus_block("blk-md-grow", window, cx);
            cx.notify();
        });
    });

    let settle = |vcx: &mut gpui_kit::VisualTestContext, rounds: usize| {
        for _ in 0..rounds {
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.simulate_next_frame(cx);
                TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    };

    settle(vcx, 4);
    let h_ten = vcx.update(|_, cx| {
        assert!(
            view.read(cx).measure.pending_measured_updates.borrow().is_empty(),
            "focused markdown block must settle pending_measured_updates"
        );
        TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-md-grow").copied())
            .expect("blk-md-grow card bounds")
            .size
            .height
    });

    // 10 extra frames without any user input must have 0 height drift and 0 scheduled frames.
    for frame in 0..10 {
        vcx.update(|window, cx| {
            assert_eq!(
                window.simulate_next_frame(cx),
                0,
                "focused block frame {frame} must not schedule runaway next_frame callbacks"
            );
            TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
            window.refresh();
            window.draw(cx).clear(cx);
            let cur_h = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-md-grow").copied())
                .expect("blk-md-grow card bounds on stability frame")
                .size
                .height;
            assert!(
                (cur_h - h_ten).abs() < px(0.5),
                "focused markdown block height drifted on frame {frame}: h0={h_ten:?}, cur={cur_h:?}"
            );
        });
    }

    // Deleting 8 lines while focused must shrink the card height promptly instead of sticking at old viewport height.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let lid = this.local_id_for("blk-md-grow");
            let ed = this.blocks.editor_pool.get(lid).unwrap().clone();
            let two_lines = "Line 1: kept\nLine 2: kept";
            ed.update(cx, |st, cx| {
                st.set_value(two_lines, window, cx);
            });
            this.on_editor_text_changed("blk-md-grow", two_lines.to_string());
            cx.notify();
        });
    });
    settle(vcx, 4);
    let h_two = vcx.update(|_, cx| {
        assert!(view.read(cx).measure.pending_measured_updates.borrow().is_empty());
        TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-md-grow").copied())
            .expect("blk-md-grow shrunk bounds")
            .size
            .height
    });
    assert!(
        h_two < h_ten - px(120.0),
        "deleting 8 lines in focused block must shrink card height: h_ten={h_ten:?}, h_two={h_two:?}"
    );

    // Even when the card was allocated a taller height (e.g., overestimated or fractional DPI),
    // focused measurement must reflect intrinsic editor lines and shrink back rather than ratcheting.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            let entry = this.sync.block("blk-md-grow").unwrap().clone();
            let key =
                this.card_layout_key(&entry, BlockViewMode::Source, false, true, true, false, false, cx);
            this.measure.measured_card_heights.borrow_mut().insert(
                "blk-md-grow".to_string(),
                MeasuredCardHeight {
                    key,
                    height_px: 420.0,
                },
            );
            cx.notify();
        });
    });
    settle(vcx, 4);
    let h_after_overalloc = vcx.update(|_, cx| {
        assert!(view.read(cx).measure.pending_measured_updates.borrow().is_empty());
        TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-md-grow").copied())
            .expect("blk-md-grow after overalloc")
            .size
            .height
    });
    assert!(
        (h_after_overalloc - h_two).abs() <= px(1.0),
        "focused block must converge back to intrinsic height instead of latching onto viewport height: expected ~{h_two:?}, got {h_after_overalloc:?}"
    );

    // Also check focused Rust code block converges with 0 runaway frames.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.focus_block("blk-rs-grow", window, cx);
            cx.notify();
        });
    });
    settle(vcx, 4);
    let h_rs = vcx.update(|_, _| {
        TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("blk-rs-grow").copied())
            .expect("blk-rs-grow card bounds")
            .size
            .height
    });
    for frame in 0..5 {
        vcx.update(|window, cx| {
            assert_eq!(
                window.simulate_next_frame(cx),
                0,
                "focused code block frame {frame} must not schedule runaway next_frame callbacks"
            );
            TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
            window.refresh();
            window.draw(cx).clear(cx);
            let cur_h = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-rs-grow").copied())
                .expect("blk-rs-grow bounds")
                .size
                .height;
            assert!(
                (cur_h - h_rs).abs() < px(0.5),
                "focused code block height drifted on frame {frame}: h0={h_rs:?}, cur={cur_h:?}"
            );
        });
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn topbar_sync_status_changes_never_shift_search_pill_or_controls(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::component::Root;

    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });
    let dir = std::env::temp_dir().join(format!(
        "mynote_topbar_shift_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::create_dir_all(&dir);

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();

    let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view created");

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.conn.connected_port = Some(19876);
            let conn_gen = this.sync.generation();
            let boot = crate::protocol::BootstrapResponse {
                buffers: vec![crate::protocol::BufferDto {
                    id: "buf-1".to_string(),
                    name: "Main".to_string(),
                    position: "a0".to_string(),
                    updated_at_ms: 1,
                    block_count: Some(1),
                }],
                initial_buffer_id: Some("buf-1".to_string()),
                blocks: vec![BlockDto {
                    id: "blk-tb-1".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("Main".to_string()),
                    position: "a0".to_string(),
                    lang: "markdown".to_string(),
                    is_locked: false,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-1".to_string()],
                    display_op_id: Some("op-1".to_string()),
                    has_conflict: false,
                    content: Some("Topbar shift regression fixture".to_string()),
                    versions: vec![],
                    updated_at_ms: 1,
                }],
                sync_status: crate::protocol::SyncStatusDto::default(),
                vault_header: None,
                recovery_pk_b64: None,
                blocked_tier2_ops: Vec::new(),
                trash_count: 0,
                device_id: "dev-1".to_string(),
                daemon_version: None,
                device_revoked_at_ms: None,
                latest_client_version: None,
                min_client_version: None,
                update_available: false,
                upgrade_required: false,
            };
            let _ = this.sync.apply_bootstrap(conn_gen, boot);
            this.apply_theme_pref(ThemePreference::Light, window, cx);
            cx.notify();
        });
    });

    let cases: &[(&str, &str, usize, bool, Option<&str>)] = &[
        ("synced", "synced", 0, false, None),
        ("syncing", "syncing", 1, false, None),
        ("pending_offline(12)", "pending_offline", 12, false, None),
        ("conflict", "conflict", 0, false, None),
        ("unconfigured", "unconfigured", 0, false, None),
        ("update_available", "synced", 0, true, Some("0.8.0")),
    ];

    for &(vw, vh) in &[(1040.0_f32, 720.0_f32), (1280.0_f32, 800.0_f32)] {
        vcx.simulate_resize(size(px(vw), px(vh)));
        for &locale in &[Locale::En, Locale::ZhCn] {
            vcx.update(|window, cx| {
                view.update(cx, |this, cx| {
                    this.apply_locale_pref(locale, window, cx);
                });
            });

            let mut baseline_cmd: Option<Bounds<Pixels>> = None;
            let mut baseline_new: Option<Bounds<Pixels>> = None;

            for &(label, sync_state, pending_ops, update_available, latest) in cases {
                vcx.update(|window, cx| {
                    view.update(cx, |this, cx| {
                        let conn_gen = this.sync.generation();
                        let _ = this.sync.on_ws_frame(
                            conn_gen,
                            crate::protocol::LocalWsFrame::SyncStatus {
                                state: sync_state.to_string(),
                                last_seq: 42,
                                pending_ops: Some(pending_ops),
                                latest_client_version: latest.map(ToOwned::to_owned),
                                min_client_version: None,
                                update_available: Some(update_available),
                                upgrade_required: Some(false),
                            },
                        );
                        this.conn.pending_offline_since = None;
                        cx.notify();
                    });
                    TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                    window.refresh();
                    window.draw(cx).clear(cx);
                });

                let (cmd_bounds, new_bounds) = TEST_CARD_BOUNDS.with(|m| {
                    let map = m.borrow();
                    (map.get("tb-cmd-pill").copied(), map.get("tb-new-block").copied())
                });
                let cmd_bounds = cmd_bounds.unwrap_or_else(|| {
                    panic!("missing tb-cmd-pill bounds for {label} ({locale:?} {vw}x{vh})")
                });
                let new_bounds = new_bounds.unwrap_or_else(|| {
                    panic!("missing tb-new-block bounds for {label} ({locale:?} {vw}x{vh})")
                });

                match (baseline_cmd, baseline_new) {
                    (None, None) => {
                        baseline_cmd = Some(cmd_bounds);
                        baseline_new = Some(new_bounds);
                    }
                    (Some(base_cmd), Some(base_new)) => {
                        assert!(
                            (f32::from(cmd_bounds.origin.x) - f32::from(base_cmd.origin.x)).abs() < 0.1
                                && (f32::from(cmd_bounds.size.width) - f32::from(base_cmd.size.width)).abs()
                                    < 0.1,
                            "tb-cmd-pill shifted on state {label} ({locale:?} {vw}x{vh}): base={base_cmd:?}, cur={cmd_bounds:?}"
                        );
                        assert!(
                            (f32::from(new_bounds.origin.x) - f32::from(base_new.origin.x)).abs() < 0.1
                                && (f32::from(new_bounds.size.width) - f32::from(base_new.size.width)).abs()
                                    < 0.1,
                            "tb-new-block shifted on state {label} ({locale:?} {vw}x{vh}): base={base_new:?}, cur={new_bounds:?}"
                        );
                    }
                    _ => unreachable!(),
                }
            }
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn english_locale_drawers_and_helpers_render_without_cjk_or_errors(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::component::Root;
    fn contains_cjk(s: &str) -> bool {
        s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
    }

    // 1. Verify English i18n catalog & platform helpers contain zero CJK characters.
    let s = crate::i18n::t(Locale::En);
    assert!(!contains_cjk(s.clip_drawer_title));
    assert!(!contains_cjk(s.clip_lightbox_copy));
    assert!(!contains_cjk(s.plugins_panel_title));
    assert!(!contains_cjk(s.trash_panel_title));
    assert!(!contains_cjk(s.devices_panel_title));
    assert!(!contains_cjk(s.history_panel_title));
    assert!(!contains_cjk(
        crate::platform_shell::HotkeyPreset::Disabled.macos_label_for(Locale::En)
    ));
    assert!(!contains_cjk(
        &crate::vault_biometric::BiometricAuthError::NotEnrolled.localized_message(Locale::En)
    ));
    assert!(!contains_cjk(
        crate::vault_biometric::BiometricAvailability::default().unlock_label_for(Locale::En)
    ));
    if let crate::platform_shell::LifecycleDecision::QuitBlocked { message, .. } =
        crate::platform_shell::evaluate_window_close_localized(
            true,
            crate::sync_engine::ExitGuard::PendingInFlight { count: 2 },
            Locale::En,
        )
    {
        assert!(!contains_cjk(&message));
    } else {
        panic!("expected QuitBlocked");
    }

    // 2. Render Clipboard, History, Trash, Devices, Plugins drawers + Lightbox under Locale::En.
    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });
    let dir = std::env::temp_dir().join(format!(
        "mynote_en_drawers_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::create_dir_all(&dir);

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();
    let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view created");

    vcx.simulate_resize(size(px(1200.0), px(800.0)));
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.apply_locale_pref(Locale::En, window, cx);
            this.drawers.clipboard_drawer.items = vec![crate::protocol::ClipItemDto {
                clip_id: "c1".into(),
                clip_kid: "kid-1".into(),
                device_id: "dev-1".into(),
                kind: "text".into(),
                mime: "text/plain;charset=utf-8".into(),
                source_mode: "auto".into(),
                created_at_ms: 1_700_000_000_000,
                expires_at_ms: 1_700_100_000_000,
                text_preview: Some("hello english clipboard".into()),
                has_blob: false,
                blob_bytes: Some(23),
                blob_sha256: None,
                width: None,
                height: None,
                thumb_mime: None,
                thumb_data_url: None,
                cached_locally: true,
            }];
            this.drawers.clipboard_drawer.total_count = 1;
            this.drawers.clipboard_drawer.lightbox_clip_id = Some("c1".into());
            this.drawers.clipboard_drawer.lightbox_loading = true;
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });

    for drawer in [
        ActiveDrawer::Clipboard,
        ActiveDrawer::History,
        ActiveDrawer::Trash,
        ActiveDrawer::DevicesAndSpace,
    ] {
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.drawers.clipboard_drawer.lightbox_clip_id = None;
                this.drawers.active_drawer = drawer;
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.drawers.active_drawer = ActiveDrawer::None;
            this.overlays.active_modal = ActiveModal::PluginsManager;
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn classify_clipboard_and_paths_handles_images_companion_text_and_plain_text() {
    use crate::piclist::PasteboardImageProbe;

    let png = b"\x89PNG\r\n\x1a\npayload".to_vec();
    let img_clip = ClipboardItem::new_image(&gpui_kit::Image {
        format: ImageFormat::Png,
        bytes: png.clone(),
        id: 1,
    });
    assert_eq!(
        classify_clipboard_for_piclist(Some(&img_clip), PasteboardImageProbe::None),
        Some(PastedImagePayload::RasterBytes {
            mime: "image/png",
            filename: "clipboard.png",
            bytes: png,
        })
    );

    let svg_clip = ClipboardItem::new_image(&gpui_kit::Image {
        format: ImageFormat::Svg,
        bytes: b"<svg/>".to_vec(),
        id: 2,
    });
    assert_eq!(
        classify_clipboard_for_piclist(Some(&svg_clip), PasteboardImageProbe::None),
        Some(PastedImagePayload::SvgBlocked)
    );

    let finder_img = ClipboardItem {
        entries: vec![
            ClipboardEntry::ExternalPaths(ExternalPaths(
                [PathBuf::from("/tmp/screenshot 2026.png")].into_iter().collect(),
            )),
            ClipboardEntry::String(gpui_kit::ClipboardString::new("screenshot 2026.png".to_string())),
        ],
    };
    assert_eq!(
        classify_clipboard_for_piclist(Some(&finder_img), PasteboardImageProbe::None),
        Some(PastedImagePayload::RasterFiles(vec![PathBuf::from(
            "/tmp/screenshot 2026.png"
        )]))
    );

    let finder_non_image = ClipboardItem {
        entries: vec![
            ClipboardEntry::ExternalPaths(ExternalPaths(
                [PathBuf::from("/tmp/notes.rs")].into_iter().collect(),
            )),
            ClipboardEntry::String(gpui_kit::ClipboardString::new("notes.rs".to_string())),
        ],
    };
    assert_eq!(
        classify_clipboard_for_piclist(Some(&finder_non_image), PasteboardImageProbe::None),
        None
    );

    // macOS browser Copy Image puts URL text + public.png / public.tiff on generalPasteboard.
    let browser_url = ClipboardItem::new_string("https://cdn.example.com/a/b.png".to_string());
    assert_eq!(
        classify_clipboard_for_piclist(Some(&browser_url), PasteboardImageProbe::RasterExplicit),
        Some(PastedImagePayload::SystemClipboardImage)
    );

    // Multiline copied prose/table must NOT trigger image upload even if app attaches TIFF.
    let table_prose = ClipboardItem::new_string("col1\tcol2\nrow1\trow2".to_string());
    assert_eq!(
        classify_clipboard_for_piclist(Some(&table_prose), PasteboardImageProbe::TiffOnly),
        None
    );

    let plain = ClipboardItem::new_string("plain text".to_string());
    assert_eq!(
        classify_clipboard_for_piclist(Some(&plain), PasteboardImageProbe::None),
        None
    );
}

#[gpui_kit::test]
fn piclist_paste_and_drop_upload_feedback_and_editor_roundtrip(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::component::Root;

    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    let dir = std::env::temp_dir().join(format!(
        "mynote-desktop-piclist-paste-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::create_dir_all(&dir);

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();
    let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view created");

    let blocks = vec![
        BlockDto {
            id: "blk-md".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Main".to_string()),
            position: "a0".to_string(),
            lang: "markdown".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-1".to_string()],
            display_op_id: Some("op-1".to_string()),
            has_conflict: false,
            content: Some("Hello ".to_string()),
            versions: vec![],
            updated_at_ms: 1,
        },
        BlockDto {
            id: "blk-txt".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Main".to_string()),
            position: "a1".to_string(),
            lang: "text".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-2".to_string()],
            display_op_id: Some("op-2".to_string()),
            has_conflict: false,
            content: Some("plain block".to_string()),
            versions: vec![],
            updated_at_ms: 2,
        },
        BlockDto {
            id: "blk-locked".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Main".to_string()),
            position: "a2".to_string(),
            lang: "markdown".to_string(),
            is_locked: true,
            has_unlocked_concurrent_version: false,
            public_hint: Some("secret".to_string()),
            head_op_ids: vec!["op-3".to_string()],
            display_op_id: Some("op-3".to_string()),
            has_conflict: false,
            content: None,
            versions: vec![],
            updated_at_ms: 3,
        },
    ];

    vcx.simulate_resize(size(px(1080.0), px(760.0)));
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.conn.connected_port = Some(19876);
            let conn_gen = this.sync.generation();
            let _ = this.sync.on_ws_frame(
                conn_gen,
                crate::protocol::LocalWsFrame::BuffersChanged {
                    upserted: vec![crate::protocol::BufferDto {
                        id: "buf-1".to_string(),
                        name: "Main".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(blocks.len()),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = this.sync.begin_buffer_load("buf-1".to_string());
            let fx = this
                .sync
                .apply_buffer_blocks(cg, "buf-1", req_seq, blocks)
                .unwrap();
            this.apply_sync_effects(fx, window, cx);
            this.bridge
                .piclist
                .apply_config(crate::protocol::PiclistConfigViewDto {
                    installed: true,
                    endpoint: "http://127.0.0.1:36677/upload".to_string(),
                    auto_upload_paste: true,
                    trusted_image_hosts: vec!["127.0.0.1:36677".to_string()],
                    picbed: String::new(),
                    config_name: String::new(),
                    server_key_configured: false,
                });
            let ed = this.focus_block("blk-md", window, cx).expect("focus md");
            ed.update(cx, |st, cx| {
                st.set_cursor_position(Position::new(0, 6), window, cx);
            });
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });

    // 1. Pasting PNG image via Paste action inserts placeholder and completes on upload outcome.
    let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
    vcx.update(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_image(&gpui_kit::Image {
            format: ImageFormat::Png,
            bytes: png_bytes.clone(),
            id: 101,
        }));
        window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let placeholder = vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let text = this.sync.block("blk-md").unwrap().draft_text.clone();
            let start = text.find("![Uploading piclist-").expect("placeholder inserted");
            let ph = text[start..].to_string();
            this.apply_piclist_upload_outcome(
                "blk-md",
                &ph,
                Ok(crate::protocol::PiclistUploadResponse {
                    url: "https://cdn.example.com/2026/shot.png".to_string(),
                    mime: "image/png".to_string(),
                    byte_size: png_bytes.len(),
                    host: "cdn.example.com".to_string(),
                }),
                window,
                cx,
            );
            let replaced = this.sync.block("blk-md").unwrap().draft_text.clone();
            assert_eq!(replaced, "Hello ![image](https://cdn.example.com/2026/shot.png)");
            assert!(
                this.bridge
                    .piclist
                    .config()
                    .trusted_image_hosts
                    .contains(&"cdn.example.com".to_string())
            );
            ph
        })
    });
    assert!(placeholder.starts_with("![Uploading piclist-"));

    // 2. Plain text paste still lands in Editor normally.
    vcx.update(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(" ok".to_string()));
        window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.update(|_, cx| {
        let text = view.read(cx).sync.block("blk-md").unwrap().draft_text.clone();
        assert!(
            text.contains(" ok") && text.contains("https://cdn.example.com/2026/shot.png"),
            "plain text paste must pass through: {text}"
        );
    });

    // 3. Pasting SVG emits actionable SEC-09 toast instead of silent no-op.
    vcx.update(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_image(&gpui_kit::Image {
            format: ImageFormat::Svg,
            bytes: b"<svg/>".to_vec(),
            id: 102,
        }));
        window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
    });
    vcx.update(|_, cx| {
        let note = view.read(cx).conn.status_note.to_string();
        assert!(note.contains("SVG"), "expected SVG toast, got: {note}");
    });

    // 4. Pasting PNG into a `text` block emits actionable Markdown-only toast.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.focus_block("blk-txt", window, cx);
        });
        window.refresh();
        window.draw(cx).clear(cx);
        cx.write_to_clipboard(ClipboardItem::new_image(&gpui_kit::Image {
            format: ImageFormat::Png,
            bytes: png_bytes.clone(),
            id: 103,
        }));
        window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
    });
    vcx.update(|_, cx| {
        let note = view.read(cx).conn.status_note.to_string();
        assert!(
            note.contains("Markdown"),
            "expected Markdown toast on text block, got: {note}"
        );
        assert_eq!(
            view.read(cx).sync.block("blk-txt").unwrap().draft_text,
            "plain block"
        );
    });

    // 5. Dropping PNG onto unlocked Markdown block inserts placeholder; locked block rejects with toast.
    let drop_png = dir.join("dropped.png");
    std::fs::write(&drop_png, &png_bytes).unwrap();
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            assert!(this.handle_block_external_paths_drop(
                "blk-locked",
                &ExternalPaths([drop_png.clone()].into_iter().collect()),
                window,
                cx,
            ));
            assert!(
                this.conn.status_note.contains("保险库") || this.conn.status_note.contains("Vault"),
                "expected Vault guard toast, got: {}",
                this.conn.status_note
            );

            assert!(this.handle_block_external_paths_drop(
                "blk-md",
                &ExternalPaths([drop_png.clone()].into_iter().collect()),
                window,
                cx,
            ));
            let md_text = this.sync.block("blk-md").unwrap().draft_text.clone();
            assert!(
                md_text.contains("![Uploading piclist-"),
                "drop should insert placeholder: {md_text}"
            );
        });
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
async fn block_overflow_menu_plugins_submenu_opens_filters_and_dismisses(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::component::Root;

    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    let dir = std::env::temp_dir().join(format!(
        "mn-gpui-plugins-sub-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();
    let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view created");

    let report: crate::protocol::PluginDiscoveryReportDto = serde_json::from_value(serde_json::json!({
        "plugins_dir": "/tmp/plugins",
        "plugins": [
            {
                "id": "piclist",
                "name": "PicList Image Auto-Uploader",
                "version": "0.1.0",
                "runtime": "exec",
                "tier2_capable": false,
                "slots": ["transform", "command", "inspector"],
                "contributes": {
                    "transforms": [{ "id": "localize-images", "title": "Localize", "languages": ["markdown", "md"] }],
                    "commands": [
                        { "id": "localize-images", "title": "Localize", "languages": ["markdown", "md"] },
                        { "id": "check-health", "title": "Check Health", "languages": [] }
                    ],
                    "inspectors": [{ "id": "inspect-images", "title": "Inspect", "languages": ["markdown", "md"] }]
                }
            },
            {
                "id": "calc",
                "name": "Scratchpad Calculator",
                "version": "0.1.0",
                "runtime": "wasm",
                "tier2_capable": true,
                "slots": ["command", "inspector"],
                "contributes": {
                    "commands": [
                        { "id": "eval-replace", "title": "Eval Replace", "languages": ["markdown"] },
                        { "id": "eval-table", "title": "Eval Table", "languages": ["markdown"] }
                    ],
                    "inspectors": [{ "id": "eval-gutter", "title": "Eval Gutter", "languages": ["markdown"] }]
                }
            }
        ],
        "errors": []
    }))
    .unwrap();

    let block = BlockDto {
        id: "blk-md".to_string(),
        buffer_id: "buf-1".to_string(),
        buffer_name: Some("Main".to_string()),
        position: "a0".to_string(),
        lang: "markdown".to_string(),
        is_locked: false,
        has_unlocked_concurrent_version: false,
        public_hint: None,
        head_op_ids: vec!["op-1".to_string()],
        display_op_id: Some("op-1".to_string()),
        has_conflict: false,
        content: Some("Hello".to_string()),
        versions: vec![],
        updated_at_ms: 1,
    };

    vcx.simulate_resize(size(px(1080.0), px(760.0)));
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.conn.connected_port = Some(19876);
            this.drawers.plugin_manager.apply_discovery_report(&report);
            let (conn_gen, _) = this.sync.on_daemon_reconnected();
            let _ = this.sync.on_ws_frame(
                conn_gen,
                crate::protocol::LocalWsFrame::BuffersChanged {
                    upserted: vec![crate::protocol::BufferDto {
                        id: "buf-1".to_string(),
                        name: "Main".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(1),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = this.sync.begin_buffer_load("buf-1".to_string());
            let fx = this
                .sync
                .apply_buffer_blocks(cg, "buf-1", req_seq, vec![block])
                .unwrap();
            this.apply_sync_effects(fx, window, cx);
            let _ = this.focus_block("blk-md", window, cx);
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();

    // Click `...` button to open block overflow menu
    let trigger_pt = vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        view.read(cx)
            .menus
            .overflow_anchor_bounds
            .borrow()
            .get("blk-md")
            .copied()
            .expect("blk-md overflow anchor bounds")
            .center()
    });
    vcx.simulate_click(trigger_pt, gpui_kit::Modifiers::default());
    vcx.run_until_parked();

    // Draw primary menu to populate `overflow_plugins_trigger_bounds`, then click `Plugins` row
    let plugins_row_pt = vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        assert_eq!(
            view.read(cx).menus.overflow_menu_block_id.as_deref(),
            Some("blk-md")
        );
        assert!(!view.read(cx).menus.overflow_plugins_submenu_open);
        view.read(cx)
            .menus
            .overflow_plugins_trigger_bounds
            .borrow()
            .expect("plugins trigger bounds captured")
            .center()
    });
    vcx.simulate_click(plugins_row_pt, gpui_kit::Modifiers::default());
    vcx.run_until_parked();

    // Secondary submenu is now open and captures bounds
    let sub_bounds = vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let r = view.read(cx);
        assert!(
            r.menus.overflow_plugins_submenu_open,
            "submenu must open on click"
        );
        r.menus
            .overflow_plugins_submenu_bounds
            .borrow()
            .expect("submenu bounds captured")
    });
    assert!(sub_bounds.size.width > px(250.0));

    // Clicking inside the submenu filter input does NOT dismiss either menu and accepts real input
    vcx.simulate_click(
        point(sub_bounds.center().x, sub_bounds.top() + px(14.0)),
        gpui_kit::Modifiers::default(),
    );
    vcx.run_until_parked();
    vcx.simulate_input("心跳");
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let r = view.read(cx);
        assert_eq!(r.menus.overflow_menu_block_id.as_deref(), Some("blk-md"));
        assert!(r.menus.overflow_plugins_submenu_open);
        assert_eq!(r.menus.overflow_plugin_filter_query, "心跳");
    });

    // First Escape closes the submenu (and clears filter), second Escape closes the primary menu
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let r = view.read(cx);
        assert!(!r.menus.overflow_plugins_submenu_open);
        assert_eq!(r.menus.overflow_menu_block_id.as_deref(), Some("blk-md"));
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).menus.overflow_menu_block_id, None);
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
async fn block_overflow_plugins_submenu_hover_shows_wrapped_full_description_tooltip(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::component::Root;

    let _prefs_guard = PrefsBackupGuard::capture();
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        crate::actions::register_default_keybindings(cx);
        crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
    });

    let dir = std::env::temp_dir().join(format!(
        "mn-gpui-plugins-sub-hover-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot_init = view_slot.clone();
    let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view created");

    let report: crate::protocol::PluginDiscoveryReportDto = serde_json::from_value(serde_json::json!({
        "plugins_dir": "/tmp/plugins",
        "plugins": [
            {
                "id": "query-runner",
                "name": "Query Runner",
                "version": "0.1.0",
                "runtime": "wasm",
                "tier2_capable": false,
                "slots": ["command"],
                "contributes": {
                    "commands": [
                        { "id": "run-http", "title": "Run HTTP", "languages": ["markdown"] }
                    ]
                }
            },
            {
                "id": "calc",
                "name": "Scratchpad Calculator",
                "version": "0.1.0",
                "runtime": "wasm",
                "tier2_capable": true,
                "slots": ["command"],
                "contributes": {
                    "commands": [
                        { "id": "eval-replace", "title": "Eval Replace", "languages": ["markdown"] }
                    ]
                }
            }
        ],
        "errors": []
    }))
    .unwrap();

    let unlocked_block = BlockDto {
        id: "blk-md".to_string(),
        buffer_id: "buf-1".to_string(),
        buffer_name: Some("Main".to_string()),
        position: "a0".to_string(),
        lang: "markdown".to_string(),
        is_locked: false,
        has_unlocked_concurrent_version: false,
        public_hint: None,
        head_op_ids: vec!["op-1".to_string()],
        display_op_id: Some("op-1".to_string()),
        has_conflict: false,
        content: Some("Hello".to_string()),
        versions: vec![],
        updated_at_ms: 1,
    };

    vcx.simulate_resize(size(px(1080.0), px(760.0)));
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.conn.connected_port = Some(19876);
            this.drawers.plugin_manager.apply_discovery_report(&report);
            let (conn_gen, _) = this.sync.on_daemon_reconnected();
            let _ = this.sync.on_ws_frame(
                conn_gen,
                crate::protocol::LocalWsFrame::BuffersChanged {
                    upserted: vec![crate::protocol::BufferDto {
                        id: "buf-1".to_string(),
                        name: "Main".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(1),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = this.sync.begin_buffer_load("buf-1".to_string());
            let fx = this
                .sync
                .apply_buffer_blocks(cg, "buf-1", req_seq, vec![unlocked_block])
                .unwrap();
            this.apply_sync_effects(fx, window, cx);
            let _ = this.focus_block("blk-md", window, cx);
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();

    // Open overflow menu and Plugins submenu on unlocked block
    let trigger_pt = vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        view.read(cx)
            .menus
            .overflow_anchor_bounds
            .borrow()
            .get("blk-md")
            .copied()
            .expect("blk-md overflow anchor bounds")
            .center()
    });
    vcx.simulate_click(trigger_pt, gpui_kit::Modifiers::default());
    vcx.run_until_parked();

    let plugins_row_pt = vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        view.read(cx)
            .menus
            .overflow_plugins_trigger_bounds
            .borrow()
            .expect("plugins trigger bounds captured")
            .center()
    });
    vcx.simulate_click(plugins_row_pt, gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let row_pt = vcx
        .debug_bounds("ov-plug-act:query-runner:command:run-http")
        .expect("query-runner command row bounds")
        .center();
    assert!(
        vcx.debug_bounds("cmd-desc-tooltip").is_none(),
        "tooltip must not be visible before hovering"
    );

    // Hover over the command row: should wait for COMMAND_TOOLTIP_SHOW_DELAY
    vcx.simulate_mouse_move(row_pt, None, gpui_kit::Modifiers::default());
    vcx.executor().advance_clock(Duration::from_millis(100));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        vcx.debug_bounds("cmd-desc-tooltip").is_none(),
        "tooltip must wait for show delay before appearing"
    );

    vcx.executor().advance_clock(Duration::from_millis(150));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let tip_bounds = vcx
        .debug_bounds("cmd-desc-tooltip")
        .expect("hovering plugin command row should display full description tooltip");
    assert!(
        tip_bounds.size.width <= px(crate::workbench_overlays::COMMAND_TOOLTIP_MAX_WIDTH),
        "tooltip width should be clamped to max width, got {:?}",
        tip_bounds.size
    );
    assert!(
        tip_bounds.size.height > px(36.0),
        "tooltip should wrap title + full description across multiple lines, got {:?}",
        tip_bounds.size
    );

    // Moving pointer away hides the tooltip
    vcx.simulate_mouse_move(point(px(4.0), px(4.0)), None, gpui_kit::Modifiers::default());
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        vcx.debug_bounds("cmd-desc-tooltip").is_none(),
        "tooltip must hide after moving pointer away"
    );

    // Hovering a second plugin row in the same submenu also shows its tooltip
    let second_row_pt = vcx
        .debug_bounds("ov-plug-act:calc:command:eval-replace")
        .expect("second plugin row bounds")
        .center();
    vcx.simulate_mouse_move(second_row_pt, None, gpui_kit::Modifiers::default());
    vcx.executor()
        .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(30));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        vcx.debug_bounds("cmd-desc-tooltip").is_some(),
        "hovering second plugin command row should display tooltip"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
async fn quick_excerpt_workbench_delivers_success_warning_and_vault_refusal_feedback(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::platform_shell::{HudTone, ShellCommand};
    use crate::protocol::{BufferDto, LocalWsFrame};
    use std::cell::RefCell;

    let dir = std::env::temp_dir().join(format!(
        "mynote-qe-wb-feedback-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create tmp dir");

    cx.update(|cx| {
        gpui_kit::init(cx);
    });

    let (shell_tx, mut shell_rx) = tokio::sync::mpsc::unbounded_channel::<ShellCommand>();
    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        crate::theme::apply_editorial_theme(crate::prefs::ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| {
            let mut v = DaemonWorkbenchView::new(data_dir, window, cx);
            v.prefs.locale = Locale::ZhCn;
            v.set_shell_command_sender(shell_tx);
            v
        });
        *slot_init.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");

    // 1. Fresh onboarding refuses quick excerpt with Error feedback.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.conn.fresh_onboarding = true;
            this.apply_shell_command_from_bus(ShellCommand::QuickExcerpt("hello".to_string()), window, cx);
            this.conn.fresh_onboarding = false;
        });
    });
    match shell_rx.try_recv().expect("fresh_onboarding must emit HUD") {
        ShellCommand::ShowFloatingHud { tone, message } => {
            assert_eq!(tone, HudTone::Error);
            assert!(
                message.contains("初始化"),
                "expected init error feedback, got: {message}"
            );
        }
        other => panic!("unexpected shell command: {other:?}"),
    }

    // 2. Locked Vault block refusal emits Error feedback.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let (cg, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![BufferDto {
                        id: "buf-1".to_string(),
                        name: "notes".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(1),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-1".to_string());
            let _ = sync.apply_buffer_blocks(
                cg,
                "buf-1",
                req_seq,
                vec![BlockDto {
                    id: "blk-locked".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("notes".to_string()),
                    position: "a0".to_string(),
                    lang: "markdown".to_string(),
                    is_locked: true,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-1".to_string()],
                    display_op_id: Some("op-1".to_string()),
                    has_conflict: false,
                    content: None,
                    versions: vec![],
                    updated_at_ms: 1,
                }],
            );
            this.blocks.focused_block_id = Some("blk-locked".to_string());
            this.add_selection_to_default_buffer(window, cx);
            assert!(
                this.conn.status_note.contains("保险库"),
                "expected status_note vault refusal, got: {}",
                this.conn.status_note
            );
        });
    });
    match shell_rx.try_recv().expect("vault refusal must emit HUD") {
        ShellCommand::ShowFloatingHud { tone, message } => {
            assert_eq!(tone, HudTone::Error);
            assert!(
                message.contains("保险库"),
                "expected vault refusal HUD, got: {message}"
            );
        }
        other => panic!("unexpected shell command: {other:?}"),
    }

    // 3. Async BgEvent::QuickExcerptFinished delivers both Success and Error feedback.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.handle_bg_event(
                BgEvent::QuickExcerptFinished {
                    tone: HudTone::Success,
                    message: "已摘录至「inbox」（rust）".to_string(),
                    from_background: true,
                },
                window,
                cx,
            );
            this.handle_bg_event(
                BgEvent::QuickExcerptFinished {
                    tone: HudTone::Error,
                    message: "一键摘录失败：本地后台服务未连接".to_string(),
                    from_background: true,
                },
                window,
                cx,
            );
        });
    });
    match shell_rx.try_recv().expect("success event must emit HUD") {
        ShellCommand::ShowFloatingHud { tone, message } => {
            assert_eq!(tone, HudTone::Success);
            assert!(
                message.contains("inbox") && message.contains("rust"),
                "unexpected success HUD: {message}"
            );
        }
        other => panic!("unexpected shell command: {other:?}"),
    }
    match shell_rx.try_recv().expect("error event must emit HUD") {
        ShellCommand::ShowFloatingHud { tone, message } => {
            assert_eq!(tone, HudTone::Error);
            assert!(
                message.contains("一键摘录失败"),
                "unexpected error HUD: {message}"
            );
        }
        other => panic!("unexpected shell command: {other:?}"),
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn new_block_menu_resets_across_modals_and_continues_tier2_after_unlock(cx: &mut gpui_kit::TestAppContext) {
    use crate::protocol::{BlockDto, BufferDto, LocalWsFrame, VaultHeaderDto};
    use std::cell::RefCell;

    let dir = std::env::temp_dir().join(format!("mynote-gpui-nb-menu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create tmp dir");

    cx.update(|cx| {
        gpui_kit::init(cx);
    });

    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        crate::theme::apply_editorial_theme(crate::prefs::ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        *slot_init.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            // Cross-modal reset: drawer, vault panel, command palette, blur all clear new_block_menu_open
            this.menus.new_block_menu_open = true;
            this.open_drawer(ActiveDrawer::Clipboard, cx);
            assert!(
                !this.menus.new_block_menu_open,
                "open_drawer must close new_block_menu"
            );

            this.menus.new_block_menu_open = true;
            this.open_vault_panel(window, cx);
            assert!(
                !this.menus.new_block_menu_open,
                "open_vault_panel must close new_block_menu"
            );
            this.close_vault_panel(window, cx);

            this.menus.new_block_menu_open = true;
            this.open_command_palette(window, cx);
            assert!(
                !this.menus.new_block_menu_open,
                "open_command_palette must close new_block_menu"
            );
            this.overlays.active_modal = ActiveModal::None;

            this.menus.new_block_menu_open = true;
            this.blur_focused_block(window, cx);
            assert!(
                !this.menus.new_block_menu_open,
                "blur_focused_block must close new_block_menu"
            );

            // Cancelling locked Vault dialog clears pending_vault_action_after_unlock
            this.menus.pending_vault_action_after_unlock = Some(PendingVaultAction::CreateNew {
                after_id: Some("blk-1".to_string()),
            });
            this.open_vault_panel(window, cx);
            this.close_vault_panel(window, cx);
            assert!(
                this.menus.pending_vault_action_after_unlock.is_none(),
                "closing locked vault dialog must clear pending Vault action"
            );

            // Unlocking with a pending CreateNew intent opens VaultBlockHint modal with after_id
            let sync = this.sync_engine_mut();
            let (cg, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![BufferDto {
                        id: "buf-1".to_string(),
                        name: "notes".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(1),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-1".to_string());
            let _ = sync.apply_buffer_blocks(
                cg,
                "buf-1",
                req_seq,
                vec![BlockDto {
                    id: "blk-1".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("notes".to_string()),
                    position: "a0".to_string(),
                    lang: "markdown".to_string(),
                    is_locked: false,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-1".to_string()],
                    display_op_id: Some("op-1".to_string()),
                    has_conflict: false,
                    content: Some("hello".to_string()),
                    versions: vec![],
                    updated_at_ms: 1,
                }],
            );
            let recovery_pk = [7u8; 32];
            let req = this
                .vault
                .build_init_vault_header("test-passphrase-123", &recovery_pk)
                .expect("build header");
            this.vault.update_vault_header(VaultHeaderDto {
                header_gen: req.header_gen,
                blob_b64: req.blob_b64,
                updated_at_ms: 1,
            });
            this.menus.pending_vault_action_after_unlock = Some(PendingVaultAction::CreateNew {
                after_id: Some("blk-1".to_string()),
            });
            this.unlock_vault_with_passphrase("test-passphrase-123", window, cx)
                .expect("unlock vault");
            assert!(
                this.menus.pending_vault_action_after_unlock.is_none(),
                "pending Vault action must be consumed on unlock"
            );
            assert_eq!(
                this.overlays.active_modal,
                ActiveModal::VaultBlockHint {
                    mode: VaultBlockHintMode::CreateNew {
                        after_id: Some("blk-1".to_string()),
                    }
                },
                "unlocking with CreateNew intent must open VaultBlockHint modal"
            );
            this.inputs
                .vault_hint_input
                .update(cx, |st, cx| st.set_value("Prod AWS Key", window, cx));
            this.submit_vault_block_hint_modal(window, cx);
            assert_eq!(this.overlays.active_modal, ActiveModal::None);
            assert!(this.inputs.vault_hint_input.read(cx).value().is_empty());
            assert!(
                this.blocks.pending_focus_block_id.is_some(),
                "new Tier 2 block should be queued for focus after submitting VaultBlockHint modal"
            );
        });
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn vault_block_hint_modal_flows_and_lock_scrub(cx: &mut gpui_kit::TestAppContext) {
    use crate::protocol::{BlockDto, BufferDto, LocalWsFrame, VaultHeaderDto};
    use std::cell::RefCell;

    let dir = std::env::temp_dir().join(format!("mynote-gpui-vhint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create tmp dir");

    cx.update(gpui_kit::init);
    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        crate::theme::apply_editorial_theme(crate::prefs::ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        *slot_init.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let (cg, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![BufferDto {
                        id: "buf-1".to_string(),
                        name: "notes".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(2),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-1".to_string());
            let _ = sync.apply_buffer_blocks(
                cg,
                "buf-1",
                req_seq,
                vec![
                    BlockDto {
                        id: "blk-t1".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("notes".to_string()),
                        position: "a0".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".to_string()],
                        display_op_id: Some("op-1".to_string()),
                        has_conflict: false,
                        content: Some("plain".to_string()),
                        versions: vec![],
                        updated_at_ms: 1,
                    },
                    BlockDto {
                        id: "blk-v".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("notes".to_string()),
                        position: "a1".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: true,
                        has_unlocked_concurrent_version: false,
                        public_hint: Some("Old Label".to_string()),
                        head_op_ids: vec!["op-2".to_string()],
                        display_op_id: Some("op-2".to_string()),
                        has_conflict: false,
                        content: None,
                        versions: vec![],
                        updated_at_ms: 2,
                    },
                ],
            );
            let recovery_pk = [9u8; 32];
            let req = this
                .vault
                .build_init_vault_header("test-passphrase-123", &recovery_pk)
                .expect("build header");
            this.vault.update_vault_header(VaultHeaderDto {
                header_gen: req.header_gen,
                blob_b64: req.blob_b64,
                updated_at_ms: 1,
            });

            // Locking while vault is locked queues LockExisting and opens modal after unlock
            this.lock_block_by_id("blk-t1", window, cx);
            assert_eq!(
                this.menus.pending_vault_action_after_unlock,
                Some(PendingVaultAction::LockExisting {
                    block_id: "blk-t1".to_string(),
                })
            );
            assert_eq!(this.overlays.active_modal, ActiveModal::VaultDialog);
            this.unlock_vault_with_passphrase("test-passphrase-123", window, cx)
                .expect("unlock vault");
            assert_eq!(
                this.overlays.active_modal,
                ActiveModal::VaultBlockHint {
                    mode: VaultBlockHintMode::LockExisting {
                        block_id: "blk-t1".to_string(),
                    }
                }
            );
            this.inputs
                .vault_hint_input
                .update(cx, |st, cx| st.set_value("DB Password", window, cx));
            this.submit_vault_block_hint_modal(window, cx);
            assert_eq!(this.overlays.active_modal, ActiveModal::None);
            assert!(this.inputs.vault_hint_input.read(cx).value().is_empty());

            // Creating new Vault block when unlocked allows blank hint
            this.begin_new_vault_block(None, window, cx);
            assert_eq!(
                this.overlays.active_modal,
                ActiveModal::VaultBlockHint {
                    mode: VaultBlockHintMode::CreateNew { after_id: None }
                }
            );
            this.blocks.pending_focus_block_id = None;
            this.submit_vault_block_hint_modal(window, cx);
            assert_eq!(this.overlays.active_modal, ActiveModal::None);
            assert!(this.blocks.pending_focus_block_id.is_some());

            // Editing existing Vault hint pre-fills, updates, and clearing sets Some("")
            this.open_edit_vault_hint_modal("blk-v", window, cx);
            assert_eq!(this.inputs.vault_hint_input.read(cx).value(), "Old Label");
            this.inputs
                .vault_hint_input
                .update(cx, |st, cx| st.set_value("New Label", window, cx));
            this.submit_vault_block_hint_modal(window, cx);
            assert_eq!(
                this.sync.block("blk-v").unwrap().effective_public_hint(),
                Some("New Label")
            );
            this.open_edit_vault_hint_modal("blk-v", window, cx);
            assert_eq!(this.inputs.vault_hint_input.read(cx).value(), "New Label");
            this.inputs
                .vault_hint_input
                .update(cx, |st, cx| st.set_value("   ", window, cx));
            this.submit_vault_block_hint_modal(window, cx);
            assert_eq!(
                this.sync.block("blk-v").unwrap().pending_public_hint.as_deref(),
                Some("")
            );
            assert_eq!(this.sync.block("blk-v").unwrap().effective_public_hint(), None);

            // Atomic lock closes VaultBlockHint, scrubs canary from input, and clears pending action
            let canary = "CANARY_HINT_987654";
            this.open_vault_block_hint_modal(
                VaultBlockHintMode::CreateNew { after_id: None },
                canary,
                window,
                cx,
            );
            this.menus.pending_vault_action_after_unlock =
                Some(PendingVaultAction::CreateNew { after_id: None });
            assert!(this.contains_canary_in_reachable_state(canary, cx));
            let _ = this.hide_or_lock_atomic(window, cx);
            assert_eq!(this.overlays.active_modal, ActiveModal::None);
            assert!(this.menus.pending_vault_action_after_unlock.is_none());
            assert!(!this.contains_canary_in_reachable_state(canary, cx));
        });
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn overflow_menu_plugins_item_matches_sibling_item_geometry(cx: &mut gpui_kit::TestAppContext) {
    use crate::protocol::{BlockDto, BufferDto, LocalWsFrame, PluginSummaryDto};
    use crate::workbench_panels::PluginCatalogItem;
    use std::cell::RefCell;

    let dir = std::env::temp_dir().join(format!("mynote-gpui-ov-plug-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create tmp dir");

    cx.update(gpui_kit::init);
    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        crate::theme::apply_editorial_theme(crate::prefs::ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        *slot_init.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");

    vcx.simulate_resize(size(px(1080.0), px(760.0)));
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let (cg, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![BufferDto {
                        id: "buf-1".to_string(),
                        name: "notes".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(1),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-1".to_string());
            let _ = sync.apply_buffer_blocks(
                cg,
                "buf-1",
                req_seq,
                vec![BlockDto {
                    id: "blk-1".to_string(),
                    buffer_id: "buf-1".to_string(),
                    buffer_name: Some("notes".to_string()),
                    position: "a0".to_string(),
                    lang: "markdown".to_string(),
                    is_locked: false,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-1".to_string()],
                    display_op_id: Some("op-1".to_string()),
                    has_conflict: false,
                    content: Some("hello".to_string()),
                    versions: vec![],
                    updated_at_ms: 1,
                }],
            );
            this.drawers.plugin_manager.catalog.push(PluginCatalogItem {
                summary: PluginSummaryDto {
                    id: "calc-pad".to_string(),
                    name: "Calc Pad".to_string(),
                    version: "1.0.0".to_string(),
                    description: Some("Inline calculator".to_string()),
                    runtime: "wasm".to_string(),
                    tier2_capable: true,
                    slots: vec![PluginSlot::Command],
                    contributes: mynote_core::plugin::PluginContributes::default(),
                    options: vec![],
                    configured_secrets: vec![],
                    scopes: vec![],
                    plugin_dir: None,
                    wasm_size_bytes: None,
                    memory_limit_bytes: None,
                    status: "loaded".to_string(),
                },
                options: vec![],
                option_values: std::collections::BTreeMap::new(),
                effective_values: std::collections::BTreeMap::new(),
                configured_secrets: vec![],
                actions: vec![],
                scenarios: vec![],
            });
            this.blocks.focused_block_id = Some("blk-1".to_string());
            this.menus.overflow_anchor_bounds.borrow_mut().insert(
                "blk-1".to_string(),
                Bounds {
                    origin: point(px(640.0), px(120.0)),
                    size: size(px(24.0), px(24.0)),
                },
            );
            this.menus.overflow_menu_block_id = Some("blk-1".to_string());
            let _ = window;
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let hist_bounds = vcx
        .debug_bounds("ov-menu-hist")
        .expect("ov-menu-hist bounds must be present");
    let plugins_bounds = vcx
        .debug_bounds("ov-menu-plugins")
        .expect("ov-menu-plugins bounds must be present");
    assert!(
        (hist_bounds.size.height - plugins_bounds.size.height).abs() <= px(0.5),
        "plugins row height ({:?}) must match sibling menu row height ({:?})",
        plugins_bounds.size.height,
        hist_bounds.size.height
    );
    assert!(
        (hist_bounds.origin.x - plugins_bounds.origin.x).abs() <= px(0.5),
        "plugins row x ({:?}) must align with sibling menu row x ({:?})",
        plugins_bounds.origin.x,
        hist_bounds.origin.x
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn line_number_mode_updates_focused_and_unfocused_code_and_preserves_markdown_parity(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::protocol::{BlockDto, BufferDto, LocalWsFrame};
    use std::cell::RefCell;

    let dir = std::env::temp_dir().join(format!("mynote-gpui-ln-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create tmp dir");

    cx.update(gpui_kit::init);
    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        crate::theme::apply_editorial_theme(crate::prefs::ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        *slot_init.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");
    vcx.simulate_resize(size(px(1080.0), px(760.0)));

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.prefs.line_numbers = LineNumberMode::CodeOnly;
            let sync = this.sync_engine_mut();
            let (cg, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![BufferDto {
                        id: "buf-1".into(),
                        name: "notes".into(),
                        position: "a0".into(),
                        block_count: Some(2),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-1".into());
            let _ = sync.apply_buffer_blocks(
                cg,
                "buf-1",
                req_seq,
                vec![
                    BlockDto {
                        id: "blk-json".into(),
                        buffer_id: "buf-1".into(),
                        buffer_name: Some("notes".into()),
                        position: "a0".into(),
                        lang: "json".into(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".into()],
                        display_op_id: Some("op-1".into()),
                        has_conflict: false,
                        content: Some("{\n  \"a\": 1,\n  \"b\": 2\n}".into()),
                        versions: vec![],
                        updated_at_ms: 1,
                    },
                    BlockDto {
                        id: "blk-md".into(),
                        buffer_id: "buf-1".into(),
                        buffer_name: Some("notes".into()),
                        position: "a1".into(),
                        lang: "markdown".into(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-2".into()],
                        display_op_id: Some("op-2".into()),
                        has_conflict: false,
                        content: Some("hello world".into()),
                        versions: vec![],
                        updated_at_ms: 2,
                    },
                ],
            );
            let _ = window;
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });

    // Default CodeOnly: unfocused JSON shows line-number gutter.
    assert!(vcx.debug_bounds("code-ln-gutter:blk-json").is_some());

    // Focus Markdown: gutter stays on Side::Right so caret offset x == 0 (0px horizontal shift).
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            assert!(this.focus_block("blk-md", window, cx).is_some());
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.update(|window, cx| {
        let md_lid = view.read(cx).blocks.id_map["blk-md"];
        let ed = view.read(cx).blocks.editor_pool.get(md_lid).unwrap().read(cx);
        let caret = ed.prepaint_caret_geometry().expect("caret");
        assert_eq!(
            caret.cursor_bounds().left() - caret.input_bounds().left(),
            px(0.0)
        );
        let _ = window;
    });

    // Switch to All: Markdown editor moves gutter to left with line numbers enabled.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.apply_line_numbers_pref(LineNumberMode::All, window, cx);
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.update(|_, cx| {
        let md_lid = view.read(cx).blocks.id_map["blk-md"];
        let ed = view.read(cx).blocks.editor_pool.get(md_lid).unwrap().read(cx);
        let caret = ed.prepaint_caret_geometry().expect("caret");
        assert!(caret.cursor_bounds().left() > caret.input_bounds().left());
    });

    // Switch to Off: blur Markdown and verify unfocused JSON gutter disappears.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.apply_line_numbers_pref(LineNumberMode::Off, window, cx);
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(vcx.debug_bounds("code-ln-gutter:blk-json").is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn source_folding_works_for_json_and_markdown_persists_across_eviction_and_scrubs_tier2(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::protocol::{BlockDto, BufferDto, LocalWsFrame};
    use std::cell::RefCell;

    let dir = std::env::temp_dir().join(format!("mynote-gpui-fold-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create tmp dir");

    cx.update(gpui_kit::init);
    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        crate::theme::apply_editorial_theme(crate::prefs::ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        *slot_init.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");
    vcx.simulate_resize(size(px(1080.0), px(760.0)));

    let json_text = "{\n  \"outer\": {\n    \"a\": 1,\n    \"b\": 2\n  },\n  \"c\": 3\n}";
    let md_text = "# Heading 1\nline a\nline b\n## Sub 1\nsub line\n# Heading 2\nend\n";

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let (cg, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![BufferDto {
                        id: "buf-1".into(),
                        name: "notes".into(),
                        position: "a0".into(),
                        block_count: Some(2),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-1".into());
            let _ = sync.apply_buffer_blocks(
                cg,
                "buf-1",
                req_seq,
                vec![
                    BlockDto {
                        id: "blk-json".into(),
                        buffer_id: "buf-1".into(),
                        buffer_name: Some("notes".into()),
                        position: "a0".into(),
                        lang: "json".into(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".into()],
                        display_op_id: Some("op-1".into()),
                        has_conflict: false,
                        content: Some(json_text.into()),
                        versions: vec![],
                        updated_at_ms: 1,
                    },
                    BlockDto {
                        id: "blk-md".into(),
                        buffer_id: "buf-1".into(),
                        buffer_name: Some("notes".into()),
                        position: "a1".into(),
                        lang: "markdown".into(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-2".into()],
                        display_op_id: Some("op-2".into()),
                        has_conflict: false,
                        content: Some(md_text.into()),
                        versions: vec![],
                        updated_at_ms: 2,
                    },
                ],
            );
            assert!(this.focus_block("blk-json", window, cx).is_some());
        });
    });

    // Wait for tree-sitter parse to populate fold candidates.
    for _ in 0..8 {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    let (rows_before, rows_after, saved_folds) = vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let lid = this.blocks.id_map["blk-json"];
            let ed = this.blocks.editor_pool.get(lid).unwrap().clone();
            assert!(!ed.read(cx).fold_candidates().is_empty(), "json fold candidates");
            let before = ed.read(cx).display_map().display_row_count();
            this.fold_all_in_block("blk-json", cx);
            let after = ed.read(cx).display_map().display_row_count();
            let saved = this
                .blocks
                .folded_source_lines
                .get("blk-json")
                .cloned()
                .unwrap_or_default();
            // Simulate blur + editor pool eviction, then refocus to verify restore via set_initial_folded_lines.
            this.blur_focused_block(window, cx);
            this.blocks.editor_pool.remove_and_scrub(lid, window, cx);
            assert!(this.focus_block("blk-json", window, cx).is_some());
            (before, after, saved)
        })
    });
    assert!(
        rows_after < rows_before,
        "fold_all must reduce visible rows ({rows_after} < {rows_before})"
    );
    assert!(!saved_folds.is_empty(), "folded start lines must be recorded");

    for _ in 0..8 {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    vcx.update(|_, cx| {
        let lid = view.read(cx).blocks.id_map["blk-json"];
        let ed = view.read(cx).blocks.editor_pool.get(lid).unwrap().read(cx);
        let restored: Vec<usize> = ed
            .display_map()
            .folded_ranges()
            .iter()
            .map(|r| r.start_line)
            .collect();
        assert!(!restored.is_empty(), "folds must restore after editor eviction");
    });

    // Markdown source + preview folding via fold_block_at_level.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            assert!(this.focus_block("blk-md", window, cx).is_some());
        });
    });
    for _ in 0..8 {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.fold_block_at_level("blk-md", 1, cx);
            assert!(this.blocks.collapsed_md_sections.contains_key("blk-md"));
            assert!(this.blocks.folded_source_lines.contains_key("blk-md"));
        });
    });

    // Vault lock scrubs fold/collapse metadata for locked blocks.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let cg = sync.generation();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BlocksChanged {
                    upserted: vec![BlockDto {
                        id: "blk-v".into(),
                        buffer_id: "buf-1".into(),
                        buffer_name: Some("notes".into()),
                        position: "a2".into(),
                        lang: "markdown".into(),
                        is_locked: true,
                        has_unlocked_concurrent_version: false,
                        public_hint: Some("Secret".into()),
                        head_op_ids: vec!["op-v".into()],
                        display_op_id: Some("op-v".into()),
                        has_conflict: false,
                        content: None,
                        versions: vec![],
                        updated_at_ms: 3,
                    }],
                    deleted_ids: vec![],
                },
            );
            this.blocks.collapsed_blocks.insert("blk-v".into());
            this.blocks.folded_source_lines.insert("blk-v".into(), vec![0]);
            this.blocks
                .collapsed_md_sections
                .insert("blk-v".into(), BTreeSet::from([0]));
            let _ = this.hide_or_lock_atomic(window, cx);
            assert!(!this.blocks.collapsed_blocks.contains("blk-v"));
            assert!(!this.blocks.folded_source_lines.contains_key("blk-v"));
            assert!(!this.blocks.collapsed_md_sections.contains_key("blk-v"));
        });
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn markdown_preview_section_folding_and_task_checkbox_byte_offsets(cx: &mut gpui_kit::TestAppContext) {
    use crate::protocol::{BlockDto, BufferDto, LocalWsFrame};
    use std::cell::RefCell;

    let dir = std::env::temp_dir().join(format!("mynote-gpui-mdsec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create tmp dir");

    cx.update(gpui_kit::init);
    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        crate::theme::apply_editorial_theme(crate::prefs::ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        *slot_init.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");
    vcx.simulate_resize(size(px(1080.0), px(760.0)));

    let md = "# Section A\n\n## Sub A1\n- [ ] Task A\n\n# Section B\n- [ ] Task B\n";
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let (cg, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![BufferDto {
                        id: "buf-1".into(),
                        name: "notes".into(),
                        position: "a0".into(),
                        block_count: Some(1),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-1".into());
            let _ = sync.apply_buffer_blocks(
                cg,
                "buf-1",
                req_seq,
                vec![BlockDto {
                    id: "blk-md".into(),
                    buffer_id: "buf-1".into(),
                    buffer_name: Some("notes".into()),
                    position: "a0".into(),
                    lang: "markdown".into(),
                    is_locked: false,
                    has_unlocked_concurrent_version: false,
                    public_hint: None,
                    head_op_ids: vec!["op-1".into()],
                    display_op_id: Some("op-1".into()),
                    has_conflict: false,
                    content: Some(md.into()),
                    versions: vec![],
                    updated_at_ms: 1,
                }],
            );
            let _ = window;
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(vcx.debug_bounds("md-sec-toggle:blk-md:0").is_some());
    assert!(vcx.debug_bounds("md-sec-toggle:blk-md:2").is_some());
    assert!(vcx.debug_bounds("md-sec-toggle:blk-md:5").is_some());

    // Collapse `# Section A`: hides `## Sub A1`, keeps `# Section B` visible.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.toggle_markdown_section_collapsed("blk-md", 0, cx);
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(vcx.debug_bounds("md-sec-toggle:blk-md:0").is_some());
    assert!(vcx.debug_bounds("md-sec-toggle:blk-md:2").is_none());
    assert!(vcx.debug_bounds("md-sec-toggle:blk-md:5").is_some());

    // Byte offset for `# Section B` task checkbox targets ONLY Task B.
    let parsed = parse_markdown_sections(md);
    let sec_b = &parsed.sections[2];
    let rel = sec_b.body_markdown.find("[ ]").expect("task B marker");
    let abs = sec_b.body_byte_start + rel;
    let mut updated = String::new();
    updated.push_str(&md[..abs]);
    updated.push_str("[x]");
    updated.push_str(&md[abs + 3..]);
    assert!(updated.contains("- [ ] Task A"));
    assert!(updated.contains("- [x] Task B"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn whole_block_collapse_and_expand_and_find_auto_expand(cx: &mut gpui_kit::TestAppContext) {
    use crate::protocol::{BlockDto, BufferDto, LocalWsFrame};
    use std::cell::RefCell;

    let dir = std::env::temp_dir().join(format!("mynote-gpui-col-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create tmp dir");

    cx.update(gpui_kit::init);
    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        crate::theme::apply_editorial_theme(crate::prefs::ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        *slot_init.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");
    vcx.simulate_resize(size(px(1080.0), px(760.0)));

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let (cg, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![BufferDto {
                        id: "buf-1".into(),
                        name: "notes".into(),
                        position: "a0".into(),
                        block_count: Some(2),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-1".into());
            let _ = sync.apply_buffer_blocks(
                cg,
                "buf-1",
                req_seq,
                vec![
                    BlockDto {
                        id: "blk-long".into(),
                        buffer_id: "buf-1".into(),
                        buffer_name: Some("notes".into()),
                        position: "a0".into(),
                        lang: "markdown".into(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".into()],
                        display_op_id: Some("op-1".into()),
                        has_conflict: false,
                        content: Some("# Long Note\nline 1\nNEEDLE_TOKEN\nline 3\nline 4\n".into()),
                        versions: vec![],
                        updated_at_ms: 1,
                    },
                    BlockDto {
                        id: "blk-sealed".into(),
                        buffer_id: "buf-1".into(),
                        buffer_name: Some("notes".into()),
                        position: "a1".into(),
                        lang: "markdown".into(),
                        is_locked: true,
                        has_unlocked_concurrent_version: false,
                        public_hint: Some("Private".into()),
                        head_op_ids: vec!["op-2".into()],
                        display_op_id: Some("op-2".into()),
                        has_conflict: false,
                        content: None,
                        versions: vec![],
                        updated_at_ms: 2,
                    },
                ],
            );
            this.set_block_collapsed("blk-long", true, window, cx);
            this.set_block_collapsed("blk-sealed", true, window, cx);
            assert!(this.blocks.collapsed_blocks.contains("blk-long"));
            assert!(!this.blocks.collapsed_blocks.contains("blk-sealed"));
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });

    assert!(vcx.debug_bounds("collapsed-card:blk-long").is_some());
    vcx.update(|_, cx| {
        let entry = view.read(cx).sync.block("blk-long").unwrap().clone();
        let (_, h) = view.read(cx).resolve_card_height(
            &entry,
            BlockViewMode::Source,
            800.0,
            false,
            false,
            false,
            false,
            false,
            cx,
        );
        assert_eq!(h, COLLAPSED_BLOCK_CARD_HEIGHT);
    });

    // Jumping to a Find match inside a collapsed block auto-expands it.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.overlays.find_bar.open = true;
            this.overlays.find_bar.query = "NEEDLE_TOKEN".into();
            this.recompute_find_matches();
            this.jump_find_match(true, window, cx);
            assert!(!this.blocks.collapsed_blocks.contains("blk-long"));
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(vcx.debug_bounds("collapsed-card:blk-long").is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn frontmatter_metadata_preview_defaults_toggle_offsets_reader_and_lock_scrub(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::protocol::{BlockDto, BufferDto, LocalWsFrame};
    use std::cell::RefCell;

    let routine_md = concat!(
        "---\n",
        "schema: ahub-routine/v1\n",
        "name: remind-notify-shaogang-backend-p1-1\n",
        "enabled: true\n",
        "cron: \"0 9 21 12 *\"\n",
        "timezone: Asia/Shanghai\n",
        "policy: read_only\n",
        "delivery_mode: thread\n",
        "target_channel_id: 15798299992152498187\n",
        "silent_if_noop: false\n",
        "respect_quiet_hours: false\n",
        "missed_policy: catch_up_once\n",
        "---\n",
        "提醒用户今天早上通知同事：\n",
        "- [ ] 同步清单状态\n",
    );
    let short_md = concat!(
        "---\n",
        "title: Quick Note\n",
        "date: 2026-12-24\n",
        "---\n",
        "Short body text\n",
    );
    let fm_only_md = concat!("---\n", "a: 1\nb: 2\nc: 3\nd: 4\ne: 5\n", "---\n",);

    let dir = std::env::temp_dir().join(format!("mynote-gpui-fm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create tmp dir");

    cx.update(gpui_kit::init);
    let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = view_slot.clone();
    let data_dir = dir.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        crate::theme::apply_editorial_theme(crate::prefs::ThemePreference::Light, Some(window), cx);
        let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
        *slot_init.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().expect("view");
    vcx.simulate_resize(size(px(1080.0), px(760.0)));

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let sync = this.sync_engine_mut();
            let (cg, _) = sync.on_daemon_reconnected();
            let _ = sync.on_ws_frame(
                cg,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![BufferDto {
                        id: "buf-fm".into(),
                        name: "routines".into(),
                        position: "a0".into(),
                        block_count: Some(3),
                        updated_at_ms: 1,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, req_seq) = sync.begin_buffer_load("buf-fm".into());
            let _ = sync.apply_buffer_blocks(
                cg,
                "buf-fm",
                req_seq,
                vec![
                    BlockDto {
                        id: "blk-routine".into(),
                        buffer_id: "buf-fm".into(),
                        buffer_name: Some("routines".into()),
                        position: "a0".into(),
                        lang: "markdown".into(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".into()],
                        display_op_id: Some("op-1".into()),
                        has_conflict: false,
                        content: Some(routine_md.into()),
                        versions: vec![],
                        updated_at_ms: 1,
                    },
                    BlockDto {
                        id: "blk-short".into(),
                        buffer_id: "buf-fm".into(),
                        buffer_name: Some("routines".into()),
                        position: "a1".into(),
                        lang: "markdown".into(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-2".into()],
                        display_op_id: Some("op-2".into()),
                        has_conflict: false,
                        content: Some(short_md.into()),
                        versions: vec![],
                        updated_at_ms: 2,
                    },
                    BlockDto {
                        id: "blk-fm-only".into(),
                        buffer_id: "buf-fm".into(),
                        buffer_name: Some("routines".into()),
                        position: "a2".into(),
                        lang: "markdown".into(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-3".into()],
                        display_op_id: Some("op-3".into()),
                        has_conflict: false,
                        content: Some(fm_only_md.into()),
                        versions: vec![],
                        updated_at_ms: 3,
                    },
                ],
            );
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });

    assert!(vcx.debug_bounds("md-fm-toggle:blk-routine").is_some());
    assert!(vcx.debug_bounds("md-fm-toggle:blk-short").is_some());
    assert!(vcx.debug_bounds("md-fm-toggle:blk-fm-only").is_some());

    // Default expansion rules: >4 fields with body starts collapsed; <=4 or fm-only starts expanded.
    let (h_collapsed, h_expanded, fp_collapsed, fp_expanded) = vcx.update(|window, cx| {
        let (h_col, fp_col) = {
            let v = view.read(cx);
            let routine = v.sync.block("blk-routine").unwrap().clone();
            let short = v.sync.block("blk-short").unwrap().clone();
            let fm_only = v.sync.block("blk-fm-only").unwrap().clone();
            let r_fm = crate::frontmatter::parse_leading_frontmatter(&routine.draft_text).unwrap();
            let s_fm = crate::frontmatter::parse_leading_frontmatter(&short.draft_text).unwrap();
            let o_fm = crate::frontmatter::parse_leading_frontmatter(&fm_only.draft_text).unwrap();
            assert!(!v.is_frontmatter_expanded("blk-routine", &r_fm, true));
            assert!(v.is_frontmatter_expanded("blk-short", &s_fm, true));
            assert!(v.is_frontmatter_expanded("blk-fm-only", &o_fm, false));
            let (k_col, h_col) = v.resolve_card_height(
                &routine,
                BlockViewMode::Source,
                900.0,
                false,
                false,
                false,
                false,
                false,
                cx,
            );
            (h_col, k_col.fold_fp)
        };

        view.update(cx, |this, cx| {
            this.toggle_frontmatter_expanded("blk-routine", false, cx);
        });
        window.refresh();
        window.draw(cx).clear(cx);

        let v = view.read(cx);
        let routine = v.sync.block("blk-routine").unwrap().clone();
        let (k_exp, h_exp) = v.resolve_card_height(
            &routine,
            BlockViewMode::Source,
            900.0,
            false,
            false,
            false,
            false,
            false,
            cx,
        );
        (h_col, h_exp, fp_col, k_exp.fold_fp)
    });
    assert!(
        h_expanded > h_collapsed + 100.0,
        "expected expanded card height ({h_expanded}) >> collapsed ({h_collapsed})"
    );
    assert_ne!(fp_collapsed, fp_expanded, "fold_fp must invalidate height cache");

    // Task checkbox byte offset after frontmatter targets exact `[ ]` bytes.
    let parsed = parse_markdown_sections(routine_md);
    let (pre_start, pre_md) = parsed.preamble.expect("preamble after frontmatter");
    assert!(!pre_md.contains("---"));
    let rel = pre_md.find("[ ]").expect("checkbox marker in preamble");
    let abs = pre_start + rel;
    assert_eq!(&routine_md[abs..abs + 3], "[ ]");
    assert!(routine_md[abs..].starts_with("[ ] 同步清单状态"));

    // Focus Reader renders frontmatter panel toggle cleanly even without ATX headings.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.open_reader_for_block("blk-routine", window, cx);
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(vcx.debug_bounds("reader-fm-toggle").is_some());

    // Vault lock scrub clears frontmatter expansion override map for locked blocks.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.blocks
                .frontmatter_expanded_overrides
                .insert("blk-routine".into(), true);
            this.clear_fold_state_for_block("blk-routine");
            assert!(
                !this
                    .blocks
                    .frontmatter_expanded_overrides
                    .contains_key("blk-routine")
            );
            this.close_reader_mode();
            let _ = window;
            cx.notify();
        });
    });

    let _ = std::fs::remove_dir_all(&dir);
}
