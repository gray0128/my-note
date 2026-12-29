//! Behavioral tests for one-click Collapse All / Expand All Blocks in `mynote-desktop`:
//! titlebar smart toggle, partial-collapse semantics, sealed Vault block exclusion,
//! scroll reset on collapse, empty/sealed-only notebooks, per-notebook isolation,
//! keyboard shortcuts, Focus Reader / modal guards, Command Palette, Find auto-expand,
//! and adjacent block focus navigation.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::Root;
use gpui_kit::{
    AppContext as _, Entity, Modifiers, Pixels, Size, TestAppContext, VisualTestContext, px, size,
};
use mynote_desktop::actions::{
    CollapseAllBlocks, DismissTopOverlay, ExpandAllBlocks, FindNextMatch, FocusNextBlock,
    ToggleCommandPalette, ToggleFindBar, ToggleReaderMode, ToggleShortcutsDialog,
    register_default_keybindings,
};
use mynote_desktop::daemon_workbench::DaemonWorkbenchView;
use mynote_desktop::prefs::{Locale, ThemePalette, ThemePreference, desktop_prefs_path};
use mynote_desktop::protocol::{BlockDto, BufferDto, LocalWsFrame};
use mynote_desktop::theme::apply_desktop_theme;
use mynote_desktop::workbench_overlays::{ActiveModal, CommandPaletteAction, build_command_palette_entries};

const BLK_1: &str = "01JDF8Z9X4K7M2N5P8Q1R3S001";
const BLK_2: &str = "01JDF8Z9X4K7M2N5P8Q1R3S002";
const BLK_3: &str = "01JDF8Z9X4K7M2N5P8Q1R3S003";
const BLK_LOCKED: &str = "01JDF8Z9X4K7M2N5P8Q1R3SLOK";
const BLK_B2_1: &str = "01JDF8Z9X4K7M2N5P8Q1R3SB21";
const BLK_B2_2: &str = "01JDF8Z9X4K7M2N5P8Q1R3SB22";

struct PrefsFileGuard {
    path: Option<PathBuf>,
    original: Option<Vec<u8>>,
}

impl PrefsFileGuard {
    fn capture() -> Self {
        let path = desktop_prefs_path();
        let original = path.as_ref().and_then(|p| std::fs::read(p).ok());
        Self { path, original }
    }
}

impl Drop for PrefsFileGuard {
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

fn redraw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let _ = window.draw(cx);
    });
}

fn leak_sel(sel: &str) -> &'static str {
    Box::leak(sel.to_string().into_boxed_str())
}

fn click_selector(vcx: &mut VisualTestContext, selector: &str) {
    let bounds = vcx
        .debug_bounds(leak_sel(selector))
        .unwrap_or_else(|| panic!("expected debug selector `{selector}` to be rendered"));
    vcx.simulate_click(bounds.center(), Modifiers::default());
    redraw(vcx);
}

fn make_block(
    id: &str,
    buffer_id: &str,
    buffer_name: &str,
    pos: &str,
    content: Option<&str>,
    is_locked: bool,
    hint: Option<&str>,
) -> BlockDto {
    BlockDto {
        id: id.to_string(),
        buffer_id: buffer_id.to_string(),
        buffer_name: Some(buffer_name.to_string()),
        position: pos.to_string(),
        lang: "markdown".to_string(),
        is_locked,
        has_unlocked_concurrent_version: false,
        public_hint: hint.map(ToString::to_string),
        head_op_ids: vec![format!("op-{id}")],
        display_op_id: Some(format!("op-{id}")),
        has_conflict: false,
        content: content.map(ToString::to_string),
        versions: vec![],
        updated_at_ms: 1_760_000_000_000,
    }
}

fn setup_workbench(
    cx: &mut TestAppContext,
    win_size: Size<Pixels>,
) -> (Entity<DaemonWorkbenchView>, &mut VisualTestContext, PathBuf) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        register_default_keybindings(cx);
        apply_desktop_theme(ThemePreference::Light, ThemePalette::EditorialWarm, None, cx);
    });

    let dir = std::env::temp_dir().join(format!(
        "mn-collapse-all-blocks-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&dir);

    let slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> = Rc::new(RefCell::new(None));
    let slot_init = slot.clone();
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        let v = cx.new(|cx| DaemonWorkbenchView::new(dir.clone(), window, cx));
        *slot_init.borrow_mut() = Some(v.clone());
        Root::new(v, window, cx)
    });
    let view = slot.borrow().clone().expect("view created");

    vcx.simulate_resize(win_size);
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            let conn_gen = this.sync_engine().generation();
            let _ = this.sync_engine_mut().on_ws_frame(
                conn_gen,
                LocalWsFrame::BuffersChanged {
                    upserted: vec![
                        BufferDto {
                            id: "buf-1".to_string(),
                            name: "Notes".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(4),
                            updated_at_ms: 1_760_000_000_000,
                        },
                        BufferDto {
                            id: "buf-2".to_string(),
                            name: "Archive".to_string(),
                            position: "a1".to_string(),
                            block_count: Some(2),
                            updated_at_ms: 1_760_000_000_001,
                        },
                    ],
                    deleted_ids: vec![],
                },
            );
            let (cg, seq) = this.sync_engine_mut().begin_buffer_load("buf-1".to_string());
            let _ = this.sync_engine_mut().apply_buffer_blocks(
                cg,
                "buf-1",
                seq,
                vec![
                    make_block(
                        BLK_1,
                        "buf-1",
                        "Notes",
                        "a0",
                        Some("# Block One\n\nLine 1\nLine 2\nLine 3\nLine 4\n"),
                        false,
                        None,
                    ),
                    make_block(
                        BLK_2,
                        "buf-1",
                        "Notes",
                        "a1",
                        Some("# Block Two\n\nNEEDLE_FIND_ME\nLine 2\nLine 3\n"),
                        false,
                        None,
                    ),
                    make_block(
                        BLK_3,
                        "buf-1",
                        "Notes",
                        "a2",
                        Some("# Block Three\n\nTrailing block body\nLine 2\n"),
                        false,
                        None,
                    ),
                    make_block(
                        BLK_LOCKED,
                        "buf-1",
                        "Notes",
                        "a3",
                        None,
                        true,
                        Some("Private Vault"),
                    ),
                ],
            );
            cx.notify();
        });
    });
    redraw(vcx);

    (view, vcx, dir)
}

#[test]
fn command_palette_includes_collapse_all_and_expand_all_entries() {
    for locale in [Locale::En, Locale::ZhCn] {
        let entries = build_command_palette_entries(locale, Some("markdown"), false, false, &[]);

        let col = entries
            .iter()
            .find(|e| e.id == "cmd-collapse-all-blocks")
            .expect("cmd-collapse-all-blocks entry must exist");
        assert_eq!(col.action, CommandPaletteAction::CollapseAllBlocks);
        assert!(col.shortcut.is_some());
        assert!(col.search_keywords.to_lowercase().contains("collapse"));
        assert!(col.search_keywords.contains("收起"));

        let exp = entries
            .iter()
            .find(|e| e.id == "cmd-expand-all-blocks")
            .expect("cmd-expand-all-blocks entry must exist");
        assert_eq!(exp.action, CommandPaletteAction::ExpandAllBlocks);
        assert!(exp.shortcut.is_some());
        assert!(exp.search_keywords.to_lowercase().contains("expand"));
        assert!(exp.search_keywords.contains("展开"));
    }
}

#[gpui_kit::test]
fn titlebar_collapse_all_toggle_excludes_sealed_blurs_focus_resets_scroll_and_toggles_back(
    cx: &mut TestAppContext,
) {
    let _prefs_guard = PrefsFileGuard::capture();
    let (view, vcx, dir) = setup_workbench(cx, size(px(1280.0), px(800.0)));

    // Focus block 1 and simulate a scrolled-down offset.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.focus_block(BLK_1, window, cx);
            this.set_stream_scroll_offset_y(-240.0);
            assert_eq!(this.active_collapse_summary(), (0, 3));
            assert_eq!(this.focused_block_id(), Some(BLK_1));
        });
    });
    redraw(vcx);

    // 1. Click tb-collapse-all -> collapses all 3 standard blocks, blurs focus, resets scroll, skips sealed block.
    click_selector(vcx, "tb-collapse-all");
    vcx.update(|_, cx| {
        let this = view.read(cx);
        assert_eq!(this.active_collapse_summary(), (3, 3));
        assert_eq!(this.focused_block_id(), None);
        assert!(
            this.stream_scroll_offset_y().abs() < 0.5,
            "expected scroll offset reset to 0 on collapse all, got {}",
            this.stream_scroll_offset_y()
        );
    });
    for bid in [BLK_1, BLK_2, BLK_3] {
        assert!(
            vcx.debug_bounds(leak_sel(&format!("collapsed-card:{bid}")))
                .is_some(),
            "expected `{bid}` to render as collapsed-card"
        );
    }
    assert!(
        vcx.debug_bounds(leak_sel(&format!("collapsed-card:{BLK_LOCKED}")))
            .is_none(),
        "sealed locked Vault block must never collapse"
    );

    // 2. Click tb-collapse-all again -> expands all 3 standard blocks.
    click_selector(vcx, "tb-collapse-all");
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (0, 3));
    });
    for bid in [BLK_1, BLK_2, BLK_3] {
        assert!(
            vcx.debug_bounds(leak_sel(&format!("collapsed-card:{bid}")))
                .is_none(),
            "expected `{bid}` to be expanded"
        );
    }

    // 3. Partial collapse: collapse 1 block -> smart toggle collapses remaining 2, next click expands all 3.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.toggle_block_collapsed(BLK_2, window, cx);
            assert_eq!(this.active_collapse_summary(), (1, 3));
        });
    });
    redraw(vcx);

    click_selector(vcx, "tb-collapse-all");
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (3, 3));
    });
    click_selector(vcx, "tb-collapse-all");
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (0, 3));
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn empty_and_sealed_only_notebooks_are_safe_noops(cx: &mut TestAppContext) {
    let _prefs_guard = PrefsFileGuard::capture();
    let (view, vcx, dir) = setup_workbench(cx, size(px(1280.0), px(800.0)));

    // Empty notebook.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let (cg, seq) = this.sync_engine_mut().begin_buffer_load("buf-1".to_string());
            let _ = this
                .sync_engine_mut()
                .apply_buffer_blocks(cg, "buf-1", seq, vec![]);
            assert_eq!(this.active_collapse_summary(), (0, 0));
            assert_eq!(this.collapse_all_blocks(window, cx), 0);
            assert_eq!(this.expand_all_blocks(window, cx), 0);
            assert_eq!(this.toggle_collapse_all_blocks(window, cx), 0);
            cx.notify();
        });
    });
    redraw(vcx);
    click_selector(vcx, "tb-collapse-all");
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (0, 0));
    });

    // Sealed-only notebook.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let (cg, seq) = this.sync_engine_mut().begin_buffer_load("buf-1".to_string());
            let _ = this.sync_engine_mut().apply_buffer_blocks(
                cg,
                "buf-1",
                seq,
                vec![make_block(
                    BLK_LOCKED,
                    "buf-1",
                    "Notes",
                    "a0",
                    None,
                    true,
                    Some("Only Secret"),
                )],
            );
            assert_eq!(this.active_collapse_summary(), (0, 0));
            assert_eq!(this.collapse_all_blocks(window, cx), 0);
            assert_eq!(this.expand_all_blocks(window, cx), 0);
            assert_eq!(this.toggle_collapse_all_blocks(window, cx), 0);
            cx.notify();
        });
    });
    redraw(vcx);
    click_selector(vcx, "tb-collapse-all");
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (0, 0));
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn collapse_and_expand_all_are_isolated_per_notebook(cx: &mut TestAppContext) {
    let _prefs_guard = PrefsFileGuard::capture();
    let (view, vcx, dir) = setup_workbench(cx, size(px(1280.0), px(800.0)));

    // Collapse all in buf-1.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            assert_eq!(this.collapse_all_blocks(window, cx), 3);
            assert_eq!(this.active_collapse_summary(), (3, 3));
        });
    });
    redraw(vcx);

    // Switch to buf-2 and load blocks.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.switch_buffer("buf-2".to_string(), cx);
            let (cg, seq) = this.sync_engine_mut().begin_buffer_load("buf-2".to_string());
            let _ = this.sync_engine_mut().apply_buffer_blocks(
                cg,
                "buf-2",
                seq,
                vec![
                    make_block(BLK_B2_1, "buf-2", "Archive", "a0", Some("Archive 1"), false, None),
                    make_block(BLK_B2_2, "buf-2", "Archive", "a1", Some("Archive 2"), false, None),
                ],
            );
            assert_eq!(this.active_collapse_summary(), (0, 2));
            cx.notify();
        });
    });
    redraw(vcx);

    // Collapse then expand all in buf-2.
    click_selector(vcx, "tb-collapse-all");
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (2, 2));
    });
    click_selector(vcx, "tb-collapse-all");
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (0, 2));
    });

    // Switch back to buf-1 -> buf-1 blocks must remain collapsed.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.switch_buffer("buf-1".to_string(), cx);
            let (cg, seq) = this.sync_engine_mut().begin_buffer_load("buf-1".to_string());
            let _ = this.sync_engine_mut().apply_buffer_blocks(
                cg,
                "buf-1",
                seq,
                vec![
                    make_block(BLK_1, "buf-1", "Notes", "a0", Some("# Block One"), false, None),
                    make_block(BLK_2, "buf-1", "Notes", "a1", Some("# Block Two"), false, None),
                    make_block(BLK_3, "buf-1", "Notes", "a2", Some("# Block Three"), false, None),
                    make_block(
                        BLK_LOCKED,
                        "buf-1",
                        "Notes",
                        "a3",
                        None,
                        true,
                        Some("Private Vault"),
                    ),
                ],
            );
            assert_eq!(this.active_collapse_summary(), (3, 3));
            cx.notify();
        });
    });
    redraw(vcx);
    for bid in [BLK_1, BLK_2, BLK_3] {
        assert!(
            vcx.debug_bounds(leak_sel(&format!("collapsed-card:{bid}")))
                .is_some(),
            "buf-1 block `{bid}` must remain collapsed after expanding buf-2"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn shortcuts_guards_command_palette_find_and_adjacent_focus_work_together(cx: &mut TestAppContext) {
    let _prefs_guard = PrefsFileGuard::capture();
    let (view, vcx, dir) = setup_workbench(cx, size(px(1280.0), px(800.0)));

    // 1. Direct keyboard actions collapse & expand when idle.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(CollapseAllBlocks), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (3, 3));
    });
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ExpandAllBlocks), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (0, 3));
    });

    // 2. Ignored while Shortcuts modal is open.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleShortcutsDialog), cx);
    });
    redraw(vcx);
    vcx.update(|window, cx| {
        assert_eq!(*view.read(cx).active_modal(), ActiveModal::Shortcuts);
        window.dispatch_action(Box::new(CollapseAllBlocks), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (0, 3));
    });
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    redraw(vcx);

    // 3. Focus Reader hides tb-collapse-all and ignores CollapseAllBlocks action.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.focus_block(BLK_1, window, cx);
        });
    });
    redraw(vcx);
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleReaderMode), cx);
    });
    redraw(vcx);
    assert!(
        vcx.debug_bounds("tb-collapse-all").is_none(),
        "tb-collapse-all must be hidden in Focus Reader mode"
    );
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(CollapseAllBlocks), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).reader_block_id(), Some(BLK_1));
        assert_eq!(view.read(cx).active_collapse_summary(), (0, 3));
    });

    // 4. Executing cmd-collapse-all-blocks from Command Palette while in Focus Reader closes reader and collapses all.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleCommandPalette), cx);
    });
    redraw(vcx);
    vcx.simulate_keystrokes("collapse all");
    redraw(vcx);
    click_selector(vcx, "cmd-row:cmd-collapse-all-blocks");
    vcx.update(|_, cx| {
        let this = view.read(cx);
        assert_eq!(this.reader_block_id(), None);
        assert_eq!(this.active_collapse_summary(), (3, 3));
    });

    // 5. Find match inside a collapsed block auto-expands it.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleFindBar), cx);
    });
    redraw(vcx);
    vcx.simulate_keystrokes("NEEDLE_FIND_ME");
    redraw(vcx);
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(FindNextMatch), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_collapse_summary(), (2, 3));
    });
    assert!(
        vcx.debug_bounds(leak_sel(&format!("collapsed-card:{BLK_2}")))
            .is_none(),
        "Find jump must auto-expand the matched block"
    );

    // 6. Collapse all again, then FocusNextBlock from None expands and focuses block 0 (BLK_1).
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(CollapseAllBlocks), cx);
    });
    redraw(vcx);
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(FocusNextBlock), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).focused_block_id(), Some(BLK_1));
        assert_eq!(view.read(cx).active_collapse_summary(), (2, 3));
    });

    let _ = std::fs::remove_dir_all(&dir);
}
