//! Behavioral tests for copying a block's canonical unique ID (`entry.confirmed.id`)
//! across every desktop entry point and locating Tier 1 blocks by exact ID in Quick Capture.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::Root;
use gpui_kit::{
    AppContext as _, Entity, Modifiers, Pixels, Size, TestAppContext, VisualTestContext, px, size,
};
use mynote_desktop::actions::{CopyFocusedBlockId, ToggleReaderMode, register_default_keybindings};
use mynote_desktop::daemon_workbench::{DaemonWorkbenchView, format_short_block_id};
use mynote_desktop::prefs::{Locale, ThemePalette, ThemePreference, desktop_prefs_path};
use mynote_desktop::protocol::{BlockDto, BlockVersionDto, BufferDto, LocalWsFrame};
use mynote_desktop::theme::apply_desktop_theme;
use mynote_desktop::workbench_overlays::{CommandPaletteAction, build_command_palette_entries};
use mynote_desktop::workbench_panels::ActiveDrawer;

const ULID_STD: &str = "01JDF8Z9X4K7M2N5P8Q1R3S6T9";
const ULID_COL: &str = "01JDF8Z9X4K7M2N5P8Q1R3S6TA";
const ULID_LOCKED: &str = "01JDF8Z9X4K7M2N5P8Q1R3S6TB";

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

fn read_clipboard_text(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn clear_clipboard(vcx: &mut VisualTestContext) {
    vcx.update(|_, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new())));
}

fn make_block(id: &str, pos: &str, content: Option<&str>, is_locked: bool, hint: Option<&str>) -> BlockDto {
    BlockDto {
        id: id.to_string(),
        buffer_id: "buf-1".to_string(),
        buffer_name: Some("Notes".to_string()),
        position: pos.to_string(),
        lang: "markdown".to_string(),
        is_locked,
        has_unlocked_concurrent_version: false,
        public_hint: hint.map(ToString::to_string),
        head_op_ids: vec![format!("op-{id}")],
        display_op_id: Some(format!("op-{id}")),
        has_conflict: false,
        content: content.map(ToString::to_string),
        versions: vec![BlockVersionDto {
            op_id: format!("op-{id}"),
            hlc: "0000000000001-0000-dev1".to_string(),
            device_id: "dev1".to_string(),
            actor: "human".to_string(),
            is_display: true,
            is_locked,
            key_id: None,
            content: content.map(ToString::to_string),
            mnb1_b64: None,
            mnw1_b64: None,
        }],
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
        "mn-copy-block-id-{}",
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
                    upserted: vec![BufferDto {
                        id: "buf-1".to_string(),
                        name: "Notes".to_string(),
                        position: "a0".to_string(),
                        block_count: Some(3),
                        updated_at_ms: 1_760_000_000_000,
                    }],
                    deleted_ids: vec![],
                },
            );
            let (cg, seq) = this.sync_engine_mut().begin_buffer_load("buf-1".to_string());
            let _ = this.sync_engine_mut().apply_buffer_blocks(
                cg,
                "buf-1",
                seq,
                vec![
                    make_block(ULID_STD, "a0", Some("# Main Note\n\nBody text."), false, None),
                    make_block(ULID_COL, "a1", Some("# Collapsed Note\n\nHidden."), false, None),
                    make_block(ULID_LOCKED, "a2", None, true, Some("Prod API Key")),
                ],
            );
            cx.notify();
        });
    });
    redraw(vcx);

    (view, vcx, dir)
}

#[test]
fn format_short_block_id_truncates_ulids_and_preserves_short_ids() {
    assert_eq!(format_short_block_id(ULID_STD), "01JDF8Z9…S6T9");
    assert_eq!(format_short_block_id("12345678901234"), "12345678901234");
    assert_eq!(format_short_block_id("blk-1"), "blk-1");
}

#[test]
fn command_palette_includes_copy_block_id_with_shortcut_and_keywords() {
    for locale in [Locale::En, Locale::ZhCn] {
        let entries = build_command_palette_entries(locale, Some("markdown"), false, false, &[]);
        let entry = entries
            .iter()
            .find(|e| e.id == "cmd-copy-block-id")
            .expect("cmd-copy-block-id entry must exist");
        assert_eq!(entry.action, CommandPaletteAction::CopyFocusedBlockId);
        assert!(entry.shortcut.is_some());
        let kw = entry.search_keywords.to_lowercase();
        for needle in ["id", "ulid", "agent", "定位"] {
            assert!(kw.contains(needle), "missing keyword `{needle}` in `{kw}`");
        }
    }
}

#[gpui_kit::test]
fn copy_block_id_works_from_header_overflow_collapsed_locked_reader_history_and_shortcut(
    cx: &mut TestAppContext,
) {
    let _prefs_guard = PrefsFileGuard::capture();
    let (view, vcx, dir) = setup_workbench(cx, size(px(1280.0), px(900.0)));

    // 1. Focus standard block & click header Copy Block ID button.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.focus_block(ULID_STD, window, cx);
        });
    });
    redraw(vcx);
    clear_clipboard(vcx);
    click_selector(vcx, &format!("blk-copy-id:{ULID_STD}"));
    assert_eq!(read_clipboard_text(vcx).as_deref(), Some(ULID_STD));

    // 2. Overflow menu -> Copy Block ID.
    clear_clipboard(vcx);
    click_selector(vcx, &format!("blk-more:{ULID_STD}"));
    click_selector(vcx, "ov-menu-copy-id");
    assert_eq!(read_clipboard_text(vcx).as_deref(), Some(ULID_STD));

    // 3. Collapsed card Copy Block ID (must NOT expand the card).
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.toggle_block_collapsed(ULID_COL, window, cx);
        });
    });
    redraw(vcx);
    clear_clipboard(vcx);
    click_selector(vcx, &format!("blk-copy-id-col:{ULID_COL}"));
    assert_eq!(read_clipboard_text(vcx).as_deref(), Some(ULID_COL));
    assert!(
        vcx.debug_bounds(leak_sel(&format!("collapsed-card:{ULID_COL}")))
            .is_some(),
        "clicking copy-id on collapsed card must not expand it"
    );

    // 4. Sealed locked Tier 2 card Copy Block ID (works while Vault is locked).
    clear_clipboard(vcx);
    click_selector(vcx, &format!("blk-locked-copy-id:{ULID_LOCKED}"));
    assert_eq!(read_clipboard_text(vcx).as_deref(), Some(ULID_LOCKED));

    // 5. Shortcut `CopyFocusedBlockId` (`Mod+Alt+C`) copies focused block ID in stream mode.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.focus_block(ULID_STD, window, cx);
        });
    });
    redraw(vcx);
    clear_clipboard(vcx);
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(CopyFocusedBlockId), cx);
    });
    redraw(vcx);
    assert_eq!(read_clipboard_text(vcx).as_deref(), Some(ULID_STD));

    // 6. Focus Reader actions menu -> Copy Block ID (stays in Focus Reader).
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleReaderMode), cx);
    });
    redraw(vcx);
    clear_clipboard(vcx);
    click_selector(vcx, "reader-actions-btn");
    click_selector(vcx, "reader-act-copy-id");
    assert_eq!(read_clipboard_text(vcx).as_deref(), Some(ULID_STD));
    vcx.update(|_, cx| {
        assert_eq!(view.read(cx).reader_block_id(), Some(ULID_STD));
    });

    // 7. History drawer header -> Copy Block ID.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.open_drawer(ActiveDrawer::History, cx);
        });
    });
    redraw(vcx);
    clear_clipboard(vcx);
    click_selector(vcx, "hist-copy-id");
    assert_eq!(read_clipboard_text(vcx).as_deref(), Some(ULID_STD));

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn quick_capture_exact_ulid_lookup_excludes_locked_blocks(cx: &mut TestAppContext) {
    let _prefs_guard = PrefsFileGuard::capture();
    let (view, vcx, dir) = setup_workbench(cx, size(px(1280.0), px(900.0)));

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.open_quick_capture_from_shell(false, window, cx);
        });
    });
    redraw(vcx);

    vcx.simulate_keystrokes(&ULID_STD.to_ascii_lowercase());
    redraw(vcx);
    assert!(
        vcx.debug_bounds(leak_sel(&format!("qc-hit-row:{ULID_STD}")))
            .is_some(),
        "Quick Capture must match Tier 1 block by exact lowercase ULID"
    );

    click_selector(vcx, "qc-modal-clear");
    vcx.simulate_keystrokes(&ULID_LOCKED.to_ascii_lowercase());
    redraw(vcx);
    assert!(
        vcx.debug_bounds(leak_sel(&format!("qc-hit-row:{ULID_LOCKED}")))
            .is_none(),
        "Quick Capture must never leak locked Tier 2 block by ULID"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
