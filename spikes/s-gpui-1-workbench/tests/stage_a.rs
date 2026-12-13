use gpui_kit::base::Root;
use gpui_kit::component::input::Undo;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, Entity, EntityInputHandler, KeyDownEvent, Keystroke, Modifiers, TestAppContext,
    WindowHandle, px, size,
};

use s_gpui_1_workbench::corpus::{BlockId, CorpusKind};
use s_gpui_1_workbench::markdown::is_blocked_image_uri;
use s_gpui_1_workbench::mermaid::{
    MermaidTextureCache, rasterize_svg_to_render_image, render_mermaid_svg,
};
use s_gpui_1_workbench::vim::{VimCommand, VimMode, VimState};
use s_gpui_1_workbench::workbench::WorkbenchView;

fn open_workbench(
    cx: &mut TestAppContext,
    corpus: CorpusKind,
    lru_capacity: usize,
) -> (WindowHandle<Root>, Entity<WorkbenchView>) {
    cx.update(gpui_kit::init);
    let mut created_view: Option<Entity<WorkbenchView>> = None;
    let handle = cx.open_window(size(px(1120.), px(760.)), |window, cx| {
        let view = cx.new(|cx| WorkbenchView::new(corpus, lru_capacity, window, cx));
        created_view = Some(view.clone());
        Root::new(view, window, cx)
    });
    (handle, created_view.expect("workbench view created"))
}

fn synthetic_keydown(key: &str, modifiers: Modifiers) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    }
}

#[test]
fn sec06_markdown_image_uri_policy_blocks_all_external_and_svg_sources() {
    assert!(is_blocked_image_uri("https://evil.example.invalid/t.png"));
    assert!(is_blocked_image_uri("http://evil.example.invalid/t.jpg"));
    assert!(is_blocked_image_uri("//evil.example.invalid/proto-relative.webp"));
    assert!(is_blocked_image_uri("file:///etc/hosts"));
    assert!(is_blocked_image_uri("javascript:alert(1)"));
    assert!(is_blocked_image_uri("data:image/svg+xml,<svg/>"));
    assert!(is_blocked_image_uri("relative/local.png"));
    assert!(!is_blocked_image_uri("data:image/png;base64,AAAA"));
    assert!(!is_blocked_image_uri("data:image/webp;base64,AAAA"));
}

#[test]
fn vim_modal_adapter_strictly_yields_during_ime_composition() {
    let mut vim = VimState::new(true);
    assert_eq!(vim.mode, VimMode::Normal);

    // While IME is composing, no modal shortcut or operator may intercept keys.
    for key in ["h", "j", "k", "l", "i", "d", "x", "u", "escape"] {
        let cmd = vim.handle_key(key, false, false, false, false, true, 4, true, true);
        assert_eq!(
            cmd,
            VimCommand::PassThrough,
            "key `{key}` must pass through while IME is composing"
        );
    }
    assert_eq!(vim.mode, VimMode::Normal);
    assert_eq!(vim.pending_operator(), None);

    // Once composition ends, Normal -> dd -> Visual -> Insert -> Esc transitions work.
    assert_eq!(
        vim.handle_key("d", false, false, false, false, false, 0, false, false),
        VimCommand::ConsumePending
    );
    assert_eq!(
        vim.handle_key("d", false, false, false, false, false, 0, false, false),
        VimCommand::DeleteLine
    );
    assert_eq!(
        vim.handle_key("v", false, false, false, false, false, 3, false, false),
        VimCommand::EnterVisual
    );
    assert_eq!(vim.mode, VimMode::Visual { anchor: 3 });
    assert_eq!(
        vim.handle_key("escape", false, false, false, false, false, 3, false, false),
        VimCommand::ExitToNormal
    );
    assert_eq!(vim.mode, VimMode::Normal);
    assert_eq!(
        vim.handle_key("i", false, false, false, false, false, 3, false, false),
        VimCommand::EnterInsertBefore
    );
    assert_eq!(vim.mode, VimMode::Insert);
    // In Insert mode during IME composition, Escape cancels IME instead of flipping Vim mode.
    assert_eq!(
        vim.handle_key("escape", false, false, false, false, true, 3, false, false),
        VimCommand::PassThrough
    );
    assert_eq!(vim.mode, VimMode::Insert);
}

#[test]
fn offline_mermaid_renders_svg_and_raster_pixels_without_network() {
    for src in [
        "flowchart LR\n  A[Start] --> B{Decision}\n  B -->|Yes| C[Done]",
        "sequenceDiagram\n  Alice->>Bob: Sealed MNB1\n  Bob-->>Alice: Ack",
        "stateDiagram-v2\n  [*] --> Locked\n  Locked --> Unlocked",
    ] {
        let svg = render_mermaid_svg(src).expect("oxmaid renders valid mermaid");
        assert!(svg.contains("<svg"), "expected svg tag in output");
        let rendered = rasterize_svg_to_render_image(&svg, 800).expect("resvg rasterizes svg");
        assert!(rendered.width_px >= 16 && rendered.height_px >= 16);
        let bytes = rendered.image.as_bytes(0).expect("frame 0 bytes");
        assert_eq!(bytes.len(), (rendered.width_px * rendered.height_px * 4) as usize);
        // Verify rendered diagram is not a uniform solid fill (actual strokes/shapes painted).
        let first_px = &bytes[0..4];
        assert!(
            bytes.chunks_exact(4).any(|px| px != first_px),
            "expected non-uniform pixels for rendered mermaid diagram"
        );
    }
}

#[gpui_kit::test]
fn thousand_blocks_virtual_list_caps_live_editors_and_preserves_dirty_undo_and_selection(
    cx: &mut TestAppContext,
) {
    let (handle, view) = open_workbench(cx, CorpusKind::ThousandShort, 4);
    let mut original_text = String::new();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        // Initial load must NEVER instantiate 1,000 EditorState entities.
        assert_eq!(view.read(cx).blocks().len(), 1000);
        assert_eq!(view.read(cx).active_editor_count(), 1);

        // Edit block 1 via real window text input, establish a selection and an undoable edit.
        let blk1_editor = view
            .read(cx)
            .live_editor(BlockId(1))
            .expect("block 1 editor materialized");
        original_text = blk1_editor.read(cx).value().to_string();
        blk1_editor.update(cx, |state, cx| {
            state.set_selected_range(0..0, cx);
        });
        window.input("中文修改标记 ", cx);
        blk1_editor.update(cx, |state, cx| {
            state.set_selected_range(0..6, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();

    // Next GPUI turn: InputEvent::Change effects have flushed into WorkbenchView.
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(view.read(cx).blocks()[0].dirty);
        assert!(view.read(cx).blocks()[0].text.starts_with("中文修改标记 "));

        // Focus 10 other clean blocks far away (scrolls block 1 out of viewport & exceeds LRU=4).
        for id in [200u64, 400, 600, 750, 820, 900, 950, 980, 999, 1000] {
            view.update(cx, |this, cx| {
                this.focus_block(BlockId(id), false, window, cx);
            });
            window.render_frame(cx);
        }

        // Clean LRU pool stays bounded (4 clean slots + 1 pinned dirty block 1 => <= 5).
        let active = view.read(cx).active_editor_count();
        assert!(
            active <= 5,
            "expected bounded two-tier EditorState pool (<= 5), got {active}"
        );
        // Dirty block 1 MUST remain resident with its selection and undo stack intact.
        assert!(view.read(cx).has_live_editor(BlockId(1)));
        assert!(!view.read(cx).has_live_editor(BlockId(200)));

        // Return to block 1: VirtualList applies deferred scroll on frame 1 and mounts
        // block 1's Editor into the action dispatch tree on frame 2.
        view.update(cx, |this, cx| {
            this.focus_block(BlockId(1), false, window, cx);
        });
        window.render_frame(cx);
        window.render_frame(cx);
        let restored_editor = view.read(cx).live_editor(BlockId(1)).unwrap();
        assert_eq!(restored_editor.read(cx).selected_range(), 0..6);
        window.dispatch_action(Box::new(Undo), cx);
    })
    .unwrap();

    // After the GPUI turn completes, the dispatched Undo action has executed.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let restored_editor = view.read(cx).live_editor(BlockId(1)).unwrap();
        assert_eq!(restored_editor.read(cx).value().as_ref(), original_text);
    })
    .unwrap();
}

#[gpui_kit::test]
fn cross_block_arrow_navigation_moves_focus_at_block_boundaries(cx: &mut TestAppContext) {
    let (handle, view) = open_workbench(cx, CorpusKind::ThousandShort, 8);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).focused_block_id(), Some(BlockId(1)));

        // Move caret to end of block 1, then press Down -> focuses block 2 at offset 0.
        let ed1 = view.read(cx).live_editor(BlockId(1)).unwrap();
        ed1.update(cx, |state, cx| {
            let len = state.value().len();
            state.set_selected_range(len..len, cx);
        });
        let consumed = view.update(cx, |this, cx| {
            this.handle_key_event(&synthetic_keydown("down", Modifiers::default()), window, cx)
        });
        assert!(consumed);
        window.render_frame(cx);
        assert_eq!(view.read(cx).focused_block_id(), Some(BlockId(2)));
        let ed2 = view.read(cx).live_editor(BlockId(2)).unwrap();
        assert_eq!(ed2.read(cx).cursor(), 0);

        // Press Up at start of block 2 -> returns focus to end of block 1.
        let consumed_up = view.update(cx, |this, cx| {
            this.handle_key_event(&synthetic_keydown("up", Modifiers::default()), window, cx)
        });
        assert!(consumed_up);
        window.render_frame(cx);
        assert_eq!(view.read(cx).focused_block_id(), Some(BlockId(1)));
        assert_eq!(ed1.read(cx).cursor(), ed1.read(cx).value().len());
    })
    .unwrap();
}

#[gpui_kit::test]
fn mixed_corpus_blocks_external_images_renders_offline_mermaid_and_evicts_textures(
    cx: &mut TestAppContext,
) {
    let (handle, view) = open_workbench(cx, CorpusKind::MixedWrap, 8);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        // Block 1 (Split) contains 3 blocked external/SVG images; blocks 2 & 3 render offline Mermaid.
        let blocked = view.read(cx).security_audit().blocked_external_images();
        assert!(
            blocked >= 3,
            "expected >= 3 blocked external images in MixedWrap preview, got {blocked}"
        );

        let stats = view.read(cx).mermaid_cache().stats();
        assert!(
            stats.entry_count >= 1 && stats.total_pixel_bytes > 0,
            "expected at least 1 rasterized Mermaid texture cached, got {stats:?}"
        );

        // Simulate vault lock: evicting textures clears cache and drops GPU images.
        let dropped = view.update(cx, |this, cx| this.evict_mermaid_textures(window, cx));
        assert_eq!(dropped, stats.entry_count);
        let after = view.read(cx).mermaid_cache().stats();
        assert_eq!(after.entry_count, 0);
        assert_eq!(after.total_pixel_bytes, 0);
        assert!(after.evictions >= dropped as u64);
    })
    .unwrap();

    // Direct cache smoke check outside view as well.
    let cache = MermaidTextureCache::new();
    let res = cache.render_or_cached("flowchart TD\nA-->B", 640);
    assert!(res.is_ok());
    assert_eq!(cache.stats().entry_count, 1);
}

#[gpui_kit::test]
fn real_ime_preedit_reports_candidate_bounds_and_blocks_vim_and_dirty_commit(
    cx: &mut TestAppContext,
) {
    let (handle, view) = open_workbench(cx, CorpusKind::Empty, 4);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |this, cx| this.set_vim_enabled(true, cx));
        let editor = view.read(cx).live_editor(BlockId(1)).unwrap();

        // Enter Insert mode in Vim, then start a real IME pinyin composition.
        assert!(view.update(cx, |this, cx| {
            this.handle_key_event(&synthetic_keydown("i", Modifiers::default()), window, cx)
        }));
        assert_eq!(view.read(cx).vim_state().mode, VimMode::Insert);

        editor.update(cx, |state, cx| {
            state.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
        });
        window.render_frame(cx);

        // 1. IME composition is active and does NOT prematurely mark the block dirty.
        assert!(editor.read(cx).is_composing());
        assert!(
            !view.read(cx).blocks()[0].dirty,
            "intermediate IME preedit must not mark block dirty for save"
        );

        // 2. IME candidate popup anchor geometry (`bounds_for_range`) resolves with valid size.
        let mut ime_bounds = None;
        editor.update(cx, |state, cx| {
            let elem_bounds = state.row_bounds(0).unwrap_or_default();
            ime_bounds = state.bounds_for_range(0..5, elem_bounds, window, cx);
        });
        let rect = ime_bounds.expect("IME candidate anchor bounds must be available");
        assert!(
            rect.size.height > px(0.),
            "expected positive candidate anchor height, got {rect:?}"
        );

        // 3. Escape/Down while composing must NOT be intercepted by Vim or block navigation.
        let intercepted_esc = view.update(cx, |this, cx| {
            this.handle_key_event(
                &synthetic_keydown("escape", Modifiers::default()),
                window,
                cx,
            )
        });
        assert!(!intercepted_esc);
        assert_eq!(view.read(cx).vim_state().mode, VimMode::Insert);

        // 4. Commit final Chinese text -> ends composition and emits InputEvent::Change.
        editor.update(cx, |state, cx| {
            state.replace_text_in_range(None, "你好世界", window, cx);
        });
        window.render_frame(cx);
        assert!(!editor.read(cx).is_composing());
    })
    .unwrap();

    // Next GPUI turn: committed IME text has flushed into WorkbenchView snapshot.
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(view.read(cx).blocks()[0].dirty);
        assert_eq!(view.read(cx).blocks()[0].text, "你好世界");

        // 5. After commit, Vim Esc -> Normal -> dd deletes line and syncs snapshot.
        assert!(view.update(cx, |this, cx| {
            this.handle_key_event(
                &synthetic_keydown("escape", Modifiers::default()),
                window,
                cx,
            )
        }));
        assert_eq!(view.read(cx).vim_state().mode, VimMode::Normal);
        assert!(view.update(cx, |this, cx| {
            this.handle_key_event(&synthetic_keydown("d", Modifiers::default()), window, cx)
        }));
        assert!(view.update(cx, |this, cx| {
            this.handle_key_event(&synthetic_keydown("d", Modifiers::default()), window, cx)
        }));
        window.render_frame(cx);
        assert_eq!(view.read(cx).blocks()[0].text, "");
        assert_eq!(view.read(cx).vim_state().yank_register, "你好世界");
    })
    .unwrap();
}

#[gpui_kit::test]
fn one_mib_long_block_mounts_edits_and_undoes_without_stalling(cx: &mut TestAppContext) {
    let t_open = std::time::Instant::now();
    let (handle, view) = open_workbench(cx, CorpusKind::OneMibLong, 4);

    let mut initial_len = 0usize;
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let open_ms = t_open.elapsed().as_secs_f64() * 1000.0;
        let blk_len = view.read(cx).blocks()[0].text.len();
        assert!(blk_len >= 1024 * 1024, "expected >= 1 MiB block, got {blk_len}");
        initial_len = blk_len;

        let mut per_key_ms = Vec::new();
        for ch in ["P", "R", "O", "B", "E", ":"] {
            let t_key = std::time::Instant::now();
            window.input(ch, cx);
            per_key_ms.push(t_key.elapsed().as_secs_f64() * 1000.0);
        }
        per_key_ms.sort_by(f64::total_cmp);
        let p50 = per_key_ms[per_key_ms.len() / 2];
        let max = *per_key_ms.last().unwrap();
        eprintln!(
            "[stage-a-probe] 1 MiB block ({blk_len} B): open+first_frame={open_ms:.2} ms, single-key+2frames p50={p50:.2} ms max={max:.2} ms (n={})",
            per_key_ms.len()
        );
    })
    .unwrap();

    cx.update_window(handle.into(), |_, window, cx| {
        let ed = view.read(cx).live_editor(BlockId(1)).unwrap();
        assert_eq!(ed.read(cx).value().len(), initial_len + "PROBE:".len());
        assert!(view.read(cx).blocks()[0].dirty);
        window.dispatch_action(Box::new(Undo), cx);
    })
    .unwrap();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let ed = view.read(cx).live_editor(BlockId(1)).unwrap();
        assert_eq!(ed.read(cx).value().len(), initial_len);
    })
    .unwrap();
}
