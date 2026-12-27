//! Behavioral UX & layout tests for Desktop Focus Mode (`FocusReader`).
//!
//! Verifies that:
//! 1. Entering Focus Mode hides non-essential workbench chrome (global toolbar widgets,
//!    left notebook sidebar, right auxiliary drawers, bottom status bar, and secondary reader
//!    toolbar) while retaining strictly「目录」(TOC) and「文章信息」(article metadata/title/frontmatter + body).
//! 2. Exiting Focus Mode (`Esc`, `Mod+Shift+R`, `reader-exit-btn`, `E` / `Mod+E`, buffer switch)
//!    and summoning auxiliary functions on demand (`reader-actions-btn` -> `reader-actions-popover`,
//!    `Mod+K` Command Palette, `Mod+F` article-scoped FindBar, History drawer) work cleanly
//!    and restore keyboard focus without getting trapped.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::Root;
use gpui_kit::{
    AppContext as _, Entity, Modifiers, Pixels, Size, TestAppContext, VisualTestContext, px, size,
};
use mynote_desktop::actions::{
    CycleViewMode, DismissTopOverlay, FocusNextBlock, FocusPrevBlock, ToggleCommandPalette, ToggleFindBar,
    ToggleReaderMode, register_default_keybindings,
};
use mynote_desktop::daemon_workbench::DaemonWorkbenchView;
use mynote_desktop::prefs::{ThemePalette, ThemePreference, desktop_prefs_path};
use mynote_desktop::protocol::{BlockDto, BufferDto, LocalWsFrame};
use mynote_desktop::theme::apply_desktop_theme;
use mynote_desktop::workbench_overlays::ActiveModal;
use mynote_desktop::workbench_panels::ActiveDrawer;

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

fn click_selector(vcx: &mut VisualTestContext, selector: &'static str) {
    let bounds = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected debug selector `{selector}` to be rendered"));
    vcx.simulate_click(bounds.center(), Modifiers::default());
    redraw(vcx);
}

fn setup_focus_workbench(
    cx: &mut TestAppContext,
    win_size: Size<Pixels>,
) -> (Entity<DaemonWorkbenchView>, &mut VisualTestContext, PathBuf) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        register_default_keybindings(cx);
        apply_desktop_theme(ThemePreference::Light, ThemePalette::EditorialWarm, None, cx);
    });

    let dir = std::env::temp_dir().join(format!(
        "mn-focus-mode-ux-{}",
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
                            name: "Reading Room".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(2),
                            updated_at_ms: 1_760_000_000_000,
                        },
                        BufferDto {
                            id: "buf-2".to_string(),
                            name: "Archive".to_string(),
                            position: "a1".to_string(),
                            block_count: Some(0),
                            updated_at_ms: 1_760_000_000_000,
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
                    BlockDto {
                        id: "blk-article".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("Reading Room".to_string()),
                        position: "a0".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".to_string()],
                        display_op_id: Some("op-1".to_string()),
                        has_conflict: false,
                        content: Some(
                            "---\ntitle: Calm Focus Manifesto\nauthor: Editorial Team\n---\n\n\
                             ## Section One\n\nAlpha target prose inside section one.\n\n\
                             ## Section Two\n\nBeta prose inside section two.\n\n\
                             ## Section Three\n\nGamma prose inside section three."
                                .to_string(),
                        ),
                        versions: vec![],
                        updated_at_ms: 1_760_000_000_000,
                    },
                    BlockDto {
                        id: "blk-h1".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("Reading Room".to_string()),
                        position: "a1".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-2".to_string()],
                        display_op_id: Some("op-2".to_string()),
                        has_conflict: false,
                        content: Some(
                            "# Leading H1 Article\n\nAlpha prose in another block.\n\n## Details\n\nMore details."
                                .to_string(),
                        ),
                        versions: vec![],
                        updated_at_ms: 1_760_000_060_000,
                    },
                ],
            );
            // Open Clipboard right drawer in normal workbench mode first to verify Focus Mode auto-hides it.
            this.open_drawer(ActiveDrawer::Clipboard, cx);
        });
    });
    redraw(vcx);
    (view, vcx, dir)
}

#[gpui_kit::test]
fn focus_mode_retains_only_toc_and_article_info_and_supports_clean_on_demand_actions(
    cx: &mut TestAppContext,
) {
    let _prefs = PrefsFileGuard::capture();
    let (view, vcx, dir) = setup_focus_workbench(cx, size(px(1220.0), px(800.0)));

    // Pre-condition in normal workbench mode: global toolbar, left sidebar, bottom status bar, and right drawer exist.
    assert!(vcx.debug_bounds("tb-cmd-pill").is_some());
    assert!(vcx.debug_bounds("tb-new-block").is_some());
    assert!(vcx.debug_bounds("tb-sync-pill").is_some());
    assert!(vcx.debug_bounds("tb-clip-toggle").is_some());
    assert!(vcx.debug_bounds("workbench-status-bar").is_some());
    assert!(vcx.debug_bounds("workbench-right-drawer").is_some());
    assert!(vcx.debug_bounds("focus-reader-root").is_none());

    // 1. Enter Focus Mode on `blk-article` (frontmatter title + 3 sections).
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.open_reader_for_block("blk-article", window, cx);
        });
    });
    redraw(vcx);

    // Non-essential chrome MUST be hidden by default in Focus Mode:
    for hidden_chrome in [
        "editorial-sidebar",
        "tb-cmd-pill",
        "tb-new-block",
        "tb-sync-pill",
        "tb-clip-toggle",
        "toggle-appearance-popover",
        "workbench-status-bar",
        "workbench-right-drawer",
        "reader-actions-popover",
    ] {
        assert!(
            vcx.debug_bounds(hidden_chrome).is_none(),
            "expected `{hidden_chrome}` to be hidden in default Focus Mode"
        );
    }

    // Retained default surfaces: seamless Focus TitleBar, TOC rail ("目录"), and Article Info ("文章信息").
    assert!(vcx.debug_bounds("focus-title-bar").is_some());
    assert!(vcx.debug_bounds("focus-reader-root").is_some());
    assert!(vcx.debug_bounds("reader-toc-rail").is_some());
    assert!(vcx.debug_bounds("reader-toc-toggle").is_some());
    assert!(vcx.debug_bounds("reader-article-header").is_some());
    assert!(
        vcx.debug_bounds("reader-article-title").is_some(),
        "frontmatter primary title without leading H1 must render standalone article title"
    );
    assert!(vcx.debug_bounds("reader-article-meta").is_some());
    assert!(vcx.debug_bounds("reader-fm-toggle").is_some());
    assert!(vcx.debug_bounds("reader-seg-0").is_some());
    assert!(vcx.debug_bounds("reader-actions-btn").is_some());
    assert!(vcx.debug_bounds("reader-exit-btn").is_some());

    // 2. Step to `blk-h1` via FocusNextBlock: leading `# H1` in body must NOT duplicate `reader-article-title`.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(FocusNextBlock), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).reader_block_id(), Some("blk-h1"));
    });
    assert!(vcx.debug_bounds("reader-article-header").is_some());
    assert!(vcx.debug_bounds("reader-article-meta").is_some());
    assert!(
        vcx.debug_bounds("reader-article-title").is_none(),
        "leading ATX H1 article must not render duplicate standalone title"
    );

    // Step back to `blk-article` via FocusPrevBlock.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(FocusPrevBlock), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).reader_block_id(), Some("blk-article"));
    });

    // 3. On-demand auxiliary actions menu (`reader-actions-btn` -> `reader-actions-popover`) & layered Esc.
    click_selector(vcx, "reader-actions-btn");
    assert!(vcx.debug_bounds("reader-actions-popover").is_some());
    vcx.update(|_, cx| {
        assert!(view.read(cx).reader_actions_menu_open());
    });

    // First Esc closes actions popover while staying in Focus Mode.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    redraw(vcx);
    assert!(vcx.debug_bounds("reader-actions-popover").is_none());
    vcx.update(|_, cx| {
        assert!(!view.read(cx).reader_actions_menu_open());
        assert_eq!(view.read(cx).reader_block_id(), Some("blk-article"));
    });

    // 4. SummonHistory drawer on demand via `reader-actions-btn` -> `reader-act-history`, then Esc back to pure Focus Mode.
    click_selector(vcx, "reader-actions-btn");
    click_selector(vcx, "reader-act-history");
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_drawer(), ActiveDrawer::History);
        assert_eq!(view.read(cx).reader_block_id(), Some("blk-article"));
    });
    assert!(vcx.debug_bounds("workbench-right-drawer").is_some());

    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    redraw(vcx);
    assert!(vcx.debug_bounds("workbench-right-drawer").is_none());
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).active_drawer(), ActiveDrawer::None);
        assert_eq!(view.read(cx).reader_block_id(), Some("blk-article"));
    });

    // 5. Summon Command Palette (`Mod+K`) on demand, press Esc, and verify Focus Mode keyboard (`]` / `o`) still works!
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleCommandPalette), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(*view.read(cx).active_modal(), ActiveModal::CommandPalette);
    });
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(*view.read(cx).active_modal(), ActiveModal::None);
        assert_eq!(view.read(cx).reader_block_id(), Some("blk-article"));
    });

    // Focus was restored to `focus_handle`, so `]` steps TOC section from 0 -> 1-> 2!
    let sec_before = vcx.update(|_, cx| view.read(cx).reader_active_section());
    vcx.simulate_keystrokes("]");
    redraw(vcx);
    vcx.update(|_, cx| {
        assert!(
            view.read(cx).reader_active_section() > sec_before,
            "keyboard TOC navigation `]` must work immediately after closing Command Palette"
        );
    });

    // 6. Summon FindBar (`Mod+F`) on demand in Focus Mode -> Esc closes FindBar while staying in Focus Mode.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleFindBar), cx);
    });
    redraw(vcx);
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(DismissTopOverlay), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).reader_block_id(), Some("blk-article"));
    });

    // 7. Exit via `reader-exit-btn` restores normal workbench chrome; re-enter and exit via `e` and `CycleViewMode`.
    click_selector(vcx, "reader-exit-btn");
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).reader_block_id(), None);
    });
    assert!(vcx.debug_bounds("tb-cmd-pill").is_some());
    assert!(vcx.debug_bounds("workbench-status-bar").is_some());
    assert!(vcx.debug_bounds("editorial-sidebar").is_some());

    // Re-enter via `ToggleReaderMode` and press `e` to exit directly into editing.
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleReaderMode), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert!(view.read(cx).reader_block_id().is_some());
    });
    vcx.simulate_keystrokes("e");
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).reader_block_id(), None);
    });

    // Re-enter and exit via `CycleViewMode` (`Mod+E`), plus verify `switch_buffer` clears Focus Mode cleanly.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.open_reader_for_block("blk-article", window, cx)
        });
    });
    redraw(vcx);
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(CycleViewMode), cx);
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).reader_block_id(), None);
    });

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.open_reader_for_block("blk-article", window, cx);
            this.switch_buffer("buf-2".to_string(), cx);
        });
    });
    redraw(vcx);
    vcx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader_block_id(),
            None,
            "switching buffers must cleanly close Focus Mode without leaving stale block_id"
        );
    });
    assert!(vcx.debug_bounds("editorial-sidebar").is_some());

    let _ = std::fs::remove_dir_all(&dir);
}
