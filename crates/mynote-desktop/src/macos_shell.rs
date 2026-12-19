//! macOS native shell integration: Carbon `RegisterEventHotKey` (zero Accessibility TCC),
//! `NSStatusItem` menu bar icon & dynamic menu, Dock-icon policy toggling, and
//! `NSWindow` `orderOut` hide with previous-app focus restoration.
//!
//! IMPORTANT: All `NSApplication` / `NSStatusBar` initialization MUST happen strictly
//! inside `gpui_kit::application().run(|cx| ...)` after `GPUIApplication` is instantiated.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io::Cursor;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

static MACOS_TRAY_LOCALE: AtomicU8 = AtomicU8::new(0);

pub fn set_tray_locale(locale: crate::prefs::Locale) {
    MACOS_TRAY_LOCALE.store(
        match locale {
            crate::prefs::Locale::En => 0,
            crate::prefs::Locale::ZhCn => 1,
        },
        Ordering::Relaxed,
    );
}

fn current_tray_locale() -> crate::prefs::Locale {
    if MACOS_TRAY_LOCALE.load(Ordering::Relaxed) == 1 {
        crate::prefs::Locale::ZhCn
    } else {
        crate::prefs::Locale::En
    }
}

use gpui_kit::Window;
use image::codecs::png::PngEncoder;
use image::{ColorType, ImageEncoder, Rgba, RgbaImage};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSControlStateValueOff, NSControlStateValueOn,
    NSEventMask, NSEventModifierFlags, NSEventType, NSImage, NSMenu, NSMenuItem,
    NSRunningApplication, NSStatusBar, NSStatusItem, NSView, NSWindow, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_foundation::{NSData, NSSize, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tokio::sync::mpsc::UnboundedSender;

use crate::platform_shell::{
    DesktopOs, GlobalHotkeyBinding, GlobalHotkeyError, GlobalHotkeySlot, HotkeyPreset, HudTone,
    ShellCommand,
};

const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const K_EVENT_HOT_KEY_PRESSED: u32 = 6;
const K_EVENT_PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const TYPE_EVENT_HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
const K_MYNOTE_HOTKEY_SIGNATURE: u32 = u32::from_be_bytes(*b"MNOT");
const K_MYNOTE_HOTKEY_ID_WINDOW: u32 = 1;
const K_MYNOTE_HOTKEY_ID_QUICK_CAPTURE: u32 = 2;
const K_MYNOTE_HOTKEY_ID_QUICK_EXCERPT: u32 = 3;

const K_VK_SPACE: u32 = 0x31;
const K_CG_VK_C: u16 = 0x08;
const K_CG_EVENT_SOURCE_STATE_PRIVATE: i32 = -1;
const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 1 << 20;
const K_CG_HID_EVENT_TAP: u32 = 0;
const OPTION_KEY: u32 = 1 << 11;
const CONTROL_KEY: u32 = 1 << 12;
const MAX_PASTEBOARD_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;
const UTI_TRANSIENT_MARKER: &str = "org.nspasteboard.TransientType";

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

type EventRef = *mut c_void;
type EventHandlerCallRef = *mut c_void;
type EventHandlerRef = *mut c_void;
type EventHotKeyRef = *mut c_void;
type EventTargetRef = *mut c_void;
type OSStatus = i32;

type EventHandlerProcPtr =
    extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> OSStatus;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> EventTargetRef;
    fn InstallEventHandler(
        target: EventTargetRef,
        handler: EventHandlerProcPtr,
        num_types: u32,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut EventHandlerRef,
    ) -> OSStatus;
    fn RemoveEventHandler(handler: EventHandlerRef) -> OSStatus;
    fn RegisterEventHotKey(
        hot_key_code: u32,
        hot_key_modifiers: u32,
        hot_key_id: EventHotKeyID,
        target: EventTargetRef,
        options: u32,
        out_ref: *mut EventHotKeyRef,
    ) -> OSStatus;
    fn UnregisterEventHotKey(hot_key: EventHotKeyRef) -> OSStatus;
    fn GetEventParameter(
        event: EventRef,
        name: u32,
        desired_type: u32,
        out_actual_type: *mut u32,
        buffer_size: usize,
        out_actual_size: *mut usize,
        out_data: *mut c_void,
    ) -> OSStatus;
}

static HOTKEY_SENDER: OnceLock<Mutex<Option<UnboundedSender<ShellCommand>>>> = OnceLock::new();

fn hotkey_sender_slot() -> &'static Mutex<Option<UnboundedSender<ShellCommand>>> {
    HOTKEY_SENDER.get_or_init(|| Mutex::new(None))
}

thread_local! {
    static PREVIOUS_FRONT_APP: RefCell<Option<Retained<NSRunningApplication>>> = const { RefCell::new(None) };
    static MACOS_SHELL_STATE: RefCell<Option<MacShellState>> = const { RefCell::new(None) };
}

extern "C" fn carbon_hotkey_callback(
    _next_handler: EventHandlerCallRef,
    event: EventRef,
    _user_data: *mut c_void,
) -> OSStatus {
    let mut hotkey_id = EventHotKeyID::default();
    let err = unsafe {
        GetEventParameter(
            event,
            K_EVENT_PARAM_DIRECT_OBJECT,
            TYPE_EVENT_HOT_KEY_ID,
            ptr::null_mut(),
            std::mem::size_of::<EventHotKeyID>(),
            ptr::null_mut(),
            (&mut hotkey_id as *mut EventHotKeyID).cast::<c_void>(),
        )
    };
    if err == 0 && hotkey_id.signature == K_MYNOTE_HOTKEY_SIGNATURE {
        let cmd = match hotkey_id.id {
            K_MYNOTE_HOTKEY_ID_WINDOW => Some(ShellCommand::ToggleWindow),
            K_MYNOTE_HOTKEY_ID_QUICK_CAPTURE => Some(ShellCommand::ToggleQuickCapture),
            K_MYNOTE_HOTKEY_ID_QUICK_EXCERPT => Some(ShellCommand::TriggerGlobalQuickExcerpt),
            _ => None,
        };
        if let Some(shell_cmd) = cmd {
            if let Ok(guard) = hotkey_sender_slot().lock() {
                if let Some(tx) = guard.as_ref() {
                    let _ = tx.send(shell_cmd);
                }
            }
        }
    }
    0
}

fn slot_hotkey_id(slot: GlobalHotkeySlot) -> u32 {
    match slot {
        GlobalHotkeySlot::ToggleWindow => K_MYNOTE_HOTKEY_ID_WINDOW,
        GlobalHotkeySlot::QuickCapture => K_MYNOTE_HOTKEY_ID_QUICK_CAPTURE,
        GlobalHotkeySlot::QuickExcerpt => K_MYNOTE_HOTKEY_ID_QUICK_EXCERPT,
    }
}

/// Probe Carbon hotkey registration & unregistration for `--self-test`.
pub fn probe_carbon_hotkey_registration() -> Result<i32, String> {
    let mut ref_ptr: EventHotKeyRef = ptr::null_mut();
    let hotkey_id = EventHotKeyID {
        signature: K_MYNOTE_HOTKEY_SIGNATURE,
        id: K_MYNOTE_HOTKEY_ID_WINDOW,
    };
    let status = unsafe {
        RegisterEventHotKey(
            K_VK_SPACE,
            CONTROL_KEY | OPTION_KEY,
            hotkey_id,
            GetApplicationEventTarget(),
            0,
            &mut ref_ptr,
        )
    };
    if !ref_ptr.is_null() {
        unsafe {
            let _ = UnregisterEventHotKey(ref_ptr);
        }
    }
    if status == 0 {
        Ok(status)
    } else {
        Err(format!("RegisterEventHotKey returned OSStatus {status}"))
    }
}

/// Test/diagnostic helper: attempt simultaneous registration of two Carbon hotkey slots
/// and return the raw `OSStatus` codes for slot 1, slot 2, and a deliberate duplicate attempt.
pub fn probe_dual_carbon_hotkeys(
    first: GlobalHotkeyBinding,
    second: GlobalHotkeyBinding,
) -> Result<(i32, i32, i32), String> {
    let (k1, m1) = first
        .carbon_keycode_and_modifiers()
        .ok_or_else(|| "invalid first hotkey chord".to_string())?;
    let (k2, m2) = second
        .carbon_keycode_and_modifiers()
        .ok_or_else(|| "invalid second hotkey chord".to_string())?;

    let mut r1: EventHotKeyRef = ptr::null_mut();
    let mut r2: EventHotKeyRef = ptr::null_mut();
    let mut r_dup: EventHotKeyRef = ptr::null_mut();
    let target = unsafe { GetApplicationEventTarget() };
    let s1 = unsafe {
        RegisterEventHotKey(
            k1,
            m1,
            EventHotKeyID {
                signature: K_MYNOTE_HOTKEY_SIGNATURE,
                id: K_MYNOTE_HOTKEY_ID_WINDOW,
            },
            target,
            0,
            &mut r1,
        )
    };
    let s2 = unsafe {
        RegisterEventHotKey(
            k2,
            m2,
            EventHotKeyID {
                signature: K_MYNOTE_HOTKEY_SIGNATURE,
                id: K_MYNOTE_HOTKEY_ID_QUICK_CAPTURE,
            },
            target,
            0,
            &mut r2,
        )
    };
    let s_dup = unsafe {
        RegisterEventHotKey(
            k1,
            m1,
            EventHotKeyID {
                signature: K_MYNOTE_HOTKEY_SIGNATURE,
                id: 99,
            },
            target,
            0,
            &mut r_dup,
        )
    };

    for ptr_ref in [r_dup, r2, r1] {
        if !ptr_ref.is_null() {
            unsafe {
                let _ = UnregisterEventHotKey(ptr_ref);
            }
        }
    }
    Ok((s1, s2, s_dup))
}

struct StatusTargetIvars {
    tx: UnboundedSender<ShellCommand>,
    window_visible: Cell<bool>,
    hide_dock_icon: Cell<bool>,
    window_hotkey: Cell<GlobalHotkeyBinding>,
    quick_capture_hotkey: Cell<GlobalHotkeyBinding>,
    quick_excerpt_hotkey: Cell<GlobalHotkeyBinding>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MyNoteStatusBarTarget"]
    #[ivars = StatusTargetIvars]
    struct StatusBarTarget;

    impl StatusBarTarget {
        #[unsafe(method(statusItemClicked:))]
        fn status_item_clicked(&self, _sender: &AnyObject) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let app = NSApplication::sharedApplication(mtm);
            let is_right_or_ctrl = app.currentEvent().is_some_and(|ev| {
                ev.r#type() == NSEventType::RightMouseUp
                    || ev.modifierFlags().contains(NSEventModifierFlags::Control)
            });
            if is_right_or_ctrl {
                MACOS_SHELL_STATE.with(|slot| {
                    if let Some(state) = slot.borrow().as_ref() {
                        let menu = build_status_menu(
                            mtm,
                            self,
                            self.ivars().window_visible.get(),
                            self.ivars().window_hotkey.get(),
                            self.ivars().quick_capture_hotkey.get(),
                            self.ivars().quick_excerpt_hotkey.get(),
                            self.ivars().hide_dock_icon.get(),
                        );
                        state.status_item.setMenu(Some(&menu));
                        if let Some(btn) = state.status_item.button(mtm) {
                            unsafe {
                                btn.performClick(None);
                            }
                        }
                        state.status_item.setMenu(None);
                    }
                });
            } else {
                let _ = self.ivars().tx.send(ShellCommand::ToggleWindow);
            }
        }

        #[unsafe(method(menuToggleWindow:))]
        fn menu_toggle_window(&self, _sender: &AnyObject) {
            let _ = self.ivars().tx.send(ShellCommand::ToggleWindow);
        }

        #[unsafe(method(menuQuickCapture:))]
        fn menu_quick_capture(&self, _sender: &AnyObject) {
            let _ = self.ivars().tx.send(ShellCommand::ToggleQuickCapture);
        }

        #[unsafe(method(menuQuickExcerpt:))]
        fn menu_quick_excerpt(&self, _sender: &AnyObject) {
            let _ = self.ivars().tx.send(ShellCommand::TriggerGlobalQuickExcerpt);
        }

        #[unsafe(method(menuNewBlock:))]
        fn menu_new_block(&self, _sender: &AnyObject) {
            let _ = self.ivars().tx.send(ShellCommand::NewBlock);
        }

        #[unsafe(method(handleSendSelectionService:userData:error:))]
        fn handle_send_selection_service(
            &self,
            pboard: Option<&AnyObject>,
            _user_data: Option<&NSString>,
            _error: *mut *mut NSString,
        ) {
            let emit_empty = || {
                let msg = crate::i18n::t(current_tray_locale())
                    .excerpt_no_selection_hud
                    .to_string();
                let _ = self.ivars().tx.send(ShellCommand::ShowFloatingHud {
                    tone: HudTone::Warning,
                    message: msg,
                });
            };
            let Some(pb) = pboard else {
                emit_empty();
                return;
            };
            unsafe {
                let utf8_uti = NSString::from_str("public.utf8-plain-text");
                let legacy_type = NSString::from_str("NSStringPboardType");
                let extracted: Option<Retained<NSString>> =
                    msg_send![pb, stringForType: &*utf8_uti];
                let text_opt =
                    extracted.or_else(|| msg_send![pb, stringForType: &*legacy_type]);
                match text_opt {
                    Some(ns_str) => {
                        let text = ns_str.to_string();
                        if !text.trim().is_empty() {
                            let _ = self.ivars().tx.send(ShellCommand::QuickExcerpt(text));
                        } else {
                            emit_empty();
                        }
                    }
                    None => emit_empty(),
                }
            }
        }

        #[unsafe(method(menuOpenClipboard:))]
        fn menu_open_clipboard(&self, _sender: &AnyObject) {
            let _ = self.ivars().tx.send(ShellCommand::OpenClipboard);
        }

        #[unsafe(method(menuLockVault:))]
        fn menu_lock_vault(&self, _sender: &AnyObject) {
            let _ = self.ivars().tx.send(ShellCommand::LockVault);
        }

        #[unsafe(method(menuSelectHotkey:))]
        fn menu_select_hotkey(&self, sender: &NSMenuItem) {
            let tag = sender.tag();
            let preset = match tag {
                0 => HotkeyPreset::CtrlOptSpace,
                1 => HotkeyPreset::OptSpace,
                2 => HotkeyPreset::OptCmdN,
                3 => HotkeyPreset::CtrlOptN,
                _ => HotkeyPreset::Disabled,
            };
            let _ = self.ivars().tx.send(ShellCommand::SetGlobalHotkey {
                slot: GlobalHotkeySlot::ToggleWindow,
                binding: GlobalHotkeyBinding::from_preset(preset),
            });
        }

        #[unsafe(method(menuToggleHideDock:))]
        fn menu_toggle_hide_dock(&self, _sender: &AnyObject) {
            let next = !self.ivars().hide_dock_icon.get();
            self.ivars().hide_dock_icon.set(next);
            let _ = self.ivars().tx.send(ShellCommand::SetHideDockIcon(next));
        }

        #[unsafe(method(menuQuitApp:))]
        fn menu_quit_app(&self, _sender: &AnyObject) {
            let _ = self.ivars().tx.send(ShellCommand::RequestQuit);
        }
    }
);

impl StatusBarTarget {
    fn new(
        tx: UnboundedSender<ShellCommand>,
        window_hotkey: GlobalHotkeyBinding,
        quick_capture_hotkey: GlobalHotkeyBinding,
        quick_excerpt_hotkey: GlobalHotkeyBinding,
        hide_dock_icon: bool,
    ) -> Retained<Self> {
        let this = Self::alloc().set_ivars(StatusTargetIvars {
            tx,
            window_visible: Cell::new(true),
            hide_dock_icon: Cell::new(hide_dock_icon),
            window_hotkey: Cell::new(window_hotkey),
            quick_capture_hotkey: Cell::new(quick_capture_hotkey),
            quick_excerpt_hotkey: Cell::new(quick_excerpt_hotkey),
        });
        unsafe { msg_send![super(this), init] }
    }
}

struct MacShellState {
    status_item: Retained<NSStatusItem>,
    target: Retained<StatusBarTarget>,
    event_handler: EventHandlerRef,
    window_hotkey_ref: Option<EventHotKeyRef>,
    quick_capture_hotkey_ref: Option<EventHotKeyRef>,
    quick_excerpt_hotkey_ref: Option<EventHotKeyRef>,
    window_hotkey: GlobalHotkeyBinding,
    quick_capture_hotkey: GlobalHotkeyBinding,
    quick_excerpt_hotkey: GlobalHotkeyBinding,
}

fn build_template_status_image(_mtm: MainThreadMarker) -> Option<Retained<NSImage>> {
    // 36x36 @2x crisp card-with-3-lines icon matching MyNote.app AppIcon geometry.
    let mut img = RgbaImage::from_pixel(36, 36, Rgba([0, 0, 0, 0]));
    let stroke = Rgba([0, 0, 0, 255]);

    for y in 5u32..=30 {
        for x in 5u32..=30 {
            let in_corner = |cx: i32, cy: i32| -> bool {
                let dx = x as i32 - cx;
                let dy = y as i32 - cy;
                dx * dx + dy * dy <= 25
            };
            let inside = if x < 10 && y < 10 {
                in_corner(10, 10)
            } else if x > 25 && y < 10 {
                in_corner(25, 10)
            } else if x < 10 && y > 25 {
                in_corner(10, 25)
            } else if x > 25 && y > 25 {
                in_corner(25, 25)
            } else {
                true
            };
            let inner_rect = (8..=27).contains(&x) && (8..=27).contains(&y);
            if inside && !inner_rect {
                img.put_pixel(x, y, stroke);
            }
        }
    }

    for (row_y, end_x) in [(13u32, 24u32), (18u32, 22u32), (23u32, 18u32)] {
        for y in row_y..=row_y + 1 {
            for x in 11..=end_x {
                img.put_pixel(x, y, stroke);
            }
        }
    }

    let mut png_bytes = Vec::new();
    let encoder = PngEncoder::new(Cursor::new(&mut png_bytes));
    encoder
        .write_image(img.as_raw(), 36, 36, ColorType::Rgba8.into())
        .ok()?;
    let ns_data = NSData::with_bytes(&png_bytes);
    let ns_image = NSImage::initWithData(NSImage::alloc(), &ns_data)?;
    ns_image.setSize(NSSize::new(18.0, 18.0));
    ns_image.setTemplate(true);
    Some(ns_image)
}

fn hotkey_tag(preset: HotkeyPreset) -> isize {
    match preset {
        HotkeyPreset::CtrlOptSpace => 0,
        HotkeyPreset::OptSpace => 1,
        HotkeyPreset::OptCmdN => 2,
        HotkeyPreset::CtrlOptN => 3,
        HotkeyPreset::Disabled => 4,
    }
}

fn add_menu_item(
    menu: &NSMenu,
    title: &str,
    action: objc2::runtime::Sel,
    target: &StatusBarTarget,
    key_eq: &str,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        menu.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key_eq),
        )
    };
    let target_obj: &AnyObject = unsafe { &*(target as *const StatusBarTarget).cast::<AnyObject>() };
    unsafe {
        item.setTarget(Some(target_obj));
    }
    item
}

fn build_status_menu(
    mtm: MainThreadMarker,
    target: &StatusBarTarget,
    window_visible: bool,
    window_hotkey: GlobalHotkeyBinding,
    quick_capture_hotkey: GlobalHotkeyBinding,
    quick_excerpt_hotkey: GlobalHotkeyBinding,
    hide_dock: bool,
) -> Retained<NSMenu> {
    let locale = current_tray_locale();
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    let window_label = window_hotkey.display_label(DesktopOs::MacOs, locale);
    let menu = NSMenu::new(mtm);
    let toggle_label = if window_visible {
        if is_zh {
            format!("隐藏窗口 ({window_label})")
        } else {
            format!("Hide Window ({window_label})")
        }
    } else if is_zh {
        format!("显示窗口 ({window_label})")
    } else {
        format!("Show Window ({window_label})")
    };
    add_menu_item(&menu, &toggle_label, sel!(menuToggleWindow:), target, "");
    let qc_title = if quick_capture_hotkey.is_disabled() {
        if is_zh {
            "快速速记 / 检索".to_string()
        } else {
            "Quick Capture & Search".to_string()
        }
    } else {
        let qc_label = quick_capture_hotkey.display_label(DesktopOs::MacOs, locale);
        if is_zh {
            format!("快速速记 / 检索 ({qc_label})")
        } else {
            format!("Quick Capture & Search ({qc_label})")
        }
    };
    add_menu_item(&menu, &qc_title, sel!(menuQuickCapture:), target, "");
    let qe_title = if quick_excerpt_hotkey.is_disabled() {
        if is_zh {
            "一键摘录选中内容".to_string()
        } else {
            "Excerpt Selection".to_string()
        }
    } else {
        let qe_label = quick_excerpt_hotkey.display_label(DesktopOs::MacOs, locale);
        if is_zh {
            format!("一键摘录选中内容 ({qe_label})")
        } else {
            format!("Excerpt Selection ({qe_label})")
        }
    };
    add_menu_item(&menu, &qe_title, sel!(menuQuickExcerpt:), target, "");
    add_menu_item(
        &menu,
        if is_zh { "新建笔记块" } else { "New Block" },
        sel!(menuNewBlock:),
        target,
        "",
    );
    add_menu_item(
        &menu,
        if is_zh { "打开剪贴板" } else { "Open Clipboard" },
        sel!(menuOpenClipboard:),
        target,
        "",
    );
    add_menu_item(
        &menu,
        if is_zh { "锁定保险库" } else { "Lock Vault" },
        sel!(menuLockVault:),
        target,
        "",
    );
    menu.addItem(&NSMenuItem::separatorItem(mtm));

    let hk_root = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(if is_zh { "全局呼出快捷键" } else { "Global Hotkey" }),
            None,
            &NSString::from_str(""),
        )
    };
    let hk_sub = NSMenu::new(mtm);
    let matched_preset = window_hotkey.matching_preset();
    if matched_preset.is_none() {
        let custom_item = unsafe {
            hk_sub.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(&window_label),
                None,
                &NSString::from_str(""),
            )
        };
        custom_item.setState(NSControlStateValueOn);
        hk_sub.addItem(&NSMenuItem::separatorItem(mtm));
    }
    for preset in HotkeyPreset::all_macos() {
        let item = add_menu_item(
            &hk_sub,
            preset.macos_label_for(locale),
            sel!(menuSelectHotkey:),
            target,
            "",
        );
        item.setTag(hotkey_tag(preset));
        item.setState(if matched_preset == Some(preset) {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
    }
    hk_root.setSubmenu(Some(&hk_sub));
    menu.addItem(&hk_root);

    let dock_item = add_menu_item(
        &menu,
        if is_zh {
            "仅菜单栏运行（隐藏 Dock 图标）"
        } else {
            "Menu Bar Only (Hide Dock Icon)"
        },
        sel!(menuToggleHideDock:),
        target,
        "",
    );
    dock_item.setState(if hide_dock {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });

    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_menu_item(
        &menu,
        if is_zh { "退出 my-note" } else { "Quit my-note" },
        sel!(menuQuitApp:),
        target,
        "q",
    );
    menu
}

/// Install Carbon hotkey handler and macOS `NSStatusItem` inside `application().run(...)`.
pub fn install_shell_hooks_inside_gpui_run(
    tx: UnboundedSender<ShellCommand>,
    initial_window_hotkey: GlobalHotkeyBinding,
    initial_quick_capture_hotkey: GlobalHotkeyBinding,
    initial_quick_excerpt_hotkey: GlobalHotkeyBinding,
    hide_dock_icon: bool,
) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };

    if let Ok(mut guard) = hotkey_sender_slot().lock() {
        *guard = Some(tx.clone());
    }

    let event_spec = EventTypeSpec {
        event_class: K_EVENT_CLASS_KEYBOARD,
        event_kind: K_EVENT_HOT_KEY_PRESSED,
    };
    let mut handler_ref: EventHandlerRef = ptr::null_mut();
    let _ = unsafe {
        InstallEventHandler(
            GetApplicationEventTarget(),
            carbon_hotkey_callback,
            1,
            &event_spec,
            ptr::null_mut(),
            &mut handler_ref,
        )
    };

    let status_bar = NSStatusBar::systemStatusBar();
    let status_item = status_bar.statusItemWithLength(-1.0);
    let target = StatusBarTarget::new(
        tx,
        initial_window_hotkey,
        initial_quick_capture_hotkey,
        initial_quick_excerpt_hotkey,
        hide_dock_icon,
    );
    let app = NSApplication::sharedApplication(mtm);
    let service_provider: &AnyObject =
        unsafe { &*Retained::as_ptr(&target).cast::<AnyObject>() };
    unsafe {
        let _: () = msg_send![&*app, setServicesProvider: service_provider];
    }

    if let Some(button) = status_item.button(mtm) {
        if let Some(img) = build_template_status_image(mtm) {
            button.setImage(Some(&img));
        }
        button.setToolTip(Some(&NSString::from_str("my-note")));
        let target_obj: &AnyObject =
            unsafe { &*Retained::as_ptr(&target).cast::<AnyObject>() };
        unsafe {
            button.setTarget(Some(target_obj));
            button.setAction(Some(sel!(statusItemClicked:)));
        }
        let mask = NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp;
        button.sendActionOn(mask);
    }

    let (window_hotkey_ref, registered_window) =
        match register_carbon_hotkey_internal(GlobalHotkeySlot::ToggleWindow, initial_window_hotkey)
        {
            Ok(opt_ref) => (opt_ref, initial_window_hotkey),
            Err(_) => {
                target.ivars().window_hotkey.set(GlobalHotkeyBinding::Disabled);
                (None, GlobalHotkeyBinding::Disabled)
            }
        };

    let (quick_capture_hotkey_ref, registered_qc) = match register_carbon_hotkey_internal(
        GlobalHotkeySlot::QuickCapture,
        initial_quick_capture_hotkey,
    ) {
        Ok(opt_ref) => (opt_ref, initial_quick_capture_hotkey),
        Err(_) => {
            target
                .ivars()
                .quick_capture_hotkey
                .set(GlobalHotkeyBinding::Disabled);
            (None, GlobalHotkeyBinding::Disabled)
        }
    };

    let (quick_excerpt_hotkey_ref, registered_qe) = match register_carbon_hotkey_internal(
        GlobalHotkeySlot::QuickExcerpt,
        initial_quick_excerpt_hotkey,
    ) {
        Ok(opt_ref) => (opt_ref, initial_quick_excerpt_hotkey),
        Err(_) => {
            target
                .ivars()
                .quick_excerpt_hotkey
                .set(GlobalHotkeyBinding::Disabled);
            (None, GlobalHotkeyBinding::Disabled)
        }
    };

    MACOS_SHELL_STATE.with(|slot| {
        *slot.borrow_mut() = Some(MacShellState {
            status_item,
            target,
            event_handler: handler_ref,
            window_hotkey_ref,
            quick_capture_hotkey_ref,
            quick_excerpt_hotkey_ref,
            window_hotkey: registered_window,
            quick_capture_hotkey: registered_qc,
            quick_excerpt_hotkey: registered_qe,
        });
    });
}

fn register_carbon_hotkey_internal(
    slot: GlobalHotkeySlot,
    binding: GlobalHotkeyBinding,
) -> Result<Option<EventHotKeyRef>, GlobalHotkeyError> {
    let Some((key_code, modifiers)) = binding.carbon_keycode_and_modifiers() else {
        return match binding {
            GlobalHotkeyBinding::Disabled => Ok(None),
            GlobalHotkeyBinding::Chord(_) => Err(GlobalHotkeyError::InvalidChord),
        };
    };
    let mut ref_ptr: EventHotKeyRef = ptr::null_mut();
    let hotkey_id = EventHotKeyID {
        signature: K_MYNOTE_HOTKEY_SIGNATURE,
        id: slot_hotkey_id(slot),
    };
    let status = unsafe {
        RegisterEventHotKey(
            key_code,
            modifiers,
            hotkey_id,
            GetApplicationEventTarget(),
            0,
            &mut ref_ptr,
        )
    };
    if status == 0 && !ref_ptr.is_null() {
        Ok(Some(ref_ptr))
    } else {
        Err(GlobalHotkeyError::OsConflictOrRejected { os_code: status })
    }
}

/// Update one Carbon global hotkey slot at runtime with atomic rollback on conflict.
pub fn update_global_hotkey(
    slot: GlobalHotkeySlot,
    binding: GlobalHotkeyBinding,
) -> Result<(), GlobalHotkeyError> {
    MACOS_SHELL_STATE.with(|state_slot| {
        let mut borrow = state_slot.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            // Headless unit test process without an installed macOS shell.
            return Ok(());
        };
        let (ref_slot, prev_binding) = match slot {
            GlobalHotkeySlot::ToggleWindow => (&mut state.window_hotkey_ref, state.window_hotkey),
            GlobalHotkeySlot::QuickCapture => (
                &mut state.quick_capture_hotkey_ref,
                state.quick_capture_hotkey,
            ),
            GlobalHotkeySlot::QuickExcerpt => (
                &mut state.quick_excerpt_hotkey_ref,
                state.quick_excerpt_hotkey,
            ),
        };
        if let Some(old_ref) = ref_slot.take() {
            unsafe {
                let _ = UnregisterEventHotKey(old_ref);
            }
        }
        match register_carbon_hotkey_internal(slot, binding) {
            Ok(new_ref) => {
                *ref_slot = new_ref;
                match slot {
                    GlobalHotkeySlot::ToggleWindow => {
                        state.window_hotkey = binding;
                        state.target.ivars().window_hotkey.set(binding);
                    }
                    GlobalHotkeySlot::QuickCapture => {
                        state.quick_capture_hotkey = binding;
                        state.target.ivars().quick_capture_hotkey.set(binding);
                    }
                    GlobalHotkeySlot::QuickExcerpt => {
                        state.quick_excerpt_hotkey = binding;
                        state.target.ivars().quick_excerpt_hotkey.set(binding);
                    }
                }
                Ok(())
            }
            Err(err) => {
                // Roll back to previous working registration so the user never loses their old hotkey.
                if let Ok(restored) = register_carbon_hotkey_internal(slot, prev_binding) {
                    *ref_slot = restored;
                }
                Err(err)
            }
        }
    })
}

/// Update active Carbon global hotkey preset at runtime (compatibility wrapper).
pub fn update_hotkey_preset(preset: HotkeyPreset) {
    let _ = update_global_hotkey(
        GlobalHotkeySlot::ToggleWindow,
        GlobalHotkeyBinding::from_preset(preset),
    );
}

/// Update menu-bar state indicators after showing/hiding window or toggling Dock visibility.
pub fn sync_menu_state(window_visible: bool, hide_dock_icon: bool) {
    MACOS_SHELL_STATE.with(|slot| {
        if let Some(state) = slot.borrow().as_ref() {
            state.target.ivars().window_visible.set(window_visible);
            state.target.ivars().hide_dock_icon.set(hide_dock_icon);
        }
    });
}

/// Teardown Carbon hotkey and menu bar target cleanly on explicit process exit.
pub fn teardown_shell_hooks() {
    if let Ok(mut guard) = hotkey_sender_slot().lock() {
        *guard = None;
    }
    MACOS_SHELL_STATE.with(|slot| {
        if let Some(mut state) = slot.borrow_mut().take() {
            if let Some(hk) = state.window_hotkey_ref.take() {
                unsafe {
                    let _ = UnregisterEventHotKey(hk);
                }
            }
            if let Some(hk) = state.quick_capture_hotkey_ref.take() {
                unsafe {
                    let _ = UnregisterEventHotKey(hk);
                }
            }
            if let Some(hk) = state.quick_excerpt_hotkey_ref.take() {
                unsafe {
                    let _ = UnregisterEventHotKey(hk);
                }
            }
            if !state.event_handler.is_null() {
                unsafe {
                    let _ = RemoveEventHandler(state.event_handler);
                }
            }
        }
    });
    PREVIOUS_FRONT_APP.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

fn ns_window_from_gpui(window: &Window) -> Option<Retained<NSWindow>> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::AppKit(appkit) => {
            let view_ptr: NonNull<c_void> = appkit.ns_view;
            let ns_view: &NSView = unsafe { view_ptr.cast::<NSView>().as_ref() };
            ns_view.window()
        }
        _ => None,
    }
}

/// Remember whichever external app had focus right before showing my-note.
pub fn capture_previous_frontmost_app() {
    let workspace = NSWorkspace::sharedWorkspace();
    let Some(front) = workspace.frontmostApplication() else {
        return;
    };
    let current = NSRunningApplication::currentApplication();
    if front.processIdentifier() != current.processIdentifier() {
        PREVIOUS_FRONT_APP.with(|slot| {
            *slot.borrow_mut() = Some(front);
        });
    }
}

/// Check if the window is currently visible on macOS (regardless of active app state).
pub fn is_ns_window_visible(window: &Window) -> bool {
    ns_window_from_gpui(window).is_some_and(|w| w.isVisible())
}

/// Check if the window is currently visible and our app is active on macOS.
pub fn is_ns_window_visible_and_active(window: &Window) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(ns_win) = ns_window_from_gpui(window) else {
        return false;
    };
    ns_win.isVisible() && app.isActive()
}

/// Hide the persistent floating Quick Capture `NSPanel` synchronously via `orderOut:`.
pub fn hide_quick_capture_panel(window: &Window) {
    if let Some(ns_win) = ns_window_from_gpui(window) {
        ns_win.orderOut(None);
    }
}

/// Show and focus the persistent floating Quick Capture `NSPanel` immediately.
pub fn show_quick_capture_panel(window: &Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    if let RawWindowHandle::AppKit(appkit) = handle.as_raw() {
        let ns_view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        if let Some(ns_win) = ns_view.window() {
            ns_win.makeKeyAndOrderFront(None);
            let _ = ns_win.makeFirstResponder(Some(ns_view));
        }
    }
}

/// Check if our app is currently the active macOS application.
pub fn is_app_active() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    NSApplication::sharedApplication(mtm).isActive()
}

/// Restore focus to whichever external app was frontmost before my-note appeared,
/// without hiding or altering the main window state. Only restores if my-note is still
/// the frontmost application so switching directly to a third app is never overridden.
pub fn restore_previous_frontmost_app() {
    let workspace = NSWorkspace::sharedWorkspace();
    let Some(front) = workspace.frontmostApplication() else {
        return;
    };
    let current = NSRunningApplication::currentApplication();
    if front.processIdentifier() != current.processIdentifier() {
        return;
    }
    PREVIOUS_FRONT_APP.with(|slot| {
        if let Some(prev) = slot.borrow().as_ref() {
            if !prev.isTerminated() {
                #[allow(deprecated)]
                let _ = prev.activateWithOptions(NSApplicationActivationOptions::empty());
            }
        }
    });
}

/// Configure the standalone transparent Quick Capture `NSPanel` so AppKit removes the
/// titled border rim and rectangular system drop shadow, keeps the panel visible when
/// `MyNote` is inactive, and focuses the GPUI input view immediately.
pub fn configure_quick_capture_panel(window: &Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    if let RawWindowHandle::AppKit(appkit) = handle.as_raw() {
        let ns_view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        if let Some(ns_win) = ns_view.window() {
            ns_win.setStyleMask(
                NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            );
            ns_win.setOpaque(false);
            ns_win.setHasShadow(false);
            unsafe {
                let _: () = msg_send![&*ns_win, setHidesOnDeactivate: false];
            }
            ns_win.makeKeyAndOrderFront(None);
            let _ = ns_win.makeFirstResponder(Some(ns_view));
        }
    }
}

/// Configure a non-activating, click-through transparent floating HUD `NSPanel`.
pub fn configure_hud_panel(window: &Window) {
    if let Some(ns_win) = ns_window_from_gpui(window) {
        ns_win.setStyleMask(
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        );
        ns_win.setOpaque(false);
        ns_win.setHasShadow(false);
        unsafe {
            let _: () = msg_send![&*ns_win, setHidesOnDeactivate: false];
            let _: () = msg_send![&*ns_win, setIgnoresMouseEvents: true];
            // NSStatusWindowLevel floats above normal and floating windows across Spaces/full-screen apps.
            let _: () = msg_send![&*ns_win, setLevel: 25isize];
            let collection_behavior: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
            let _: () = msg_send![&*ns_win, setCollectionBehavior: collection_behavior];
        }
    }
}

/// Show the floating HUD panel without stealing keyboard focus or activating `MyNote`.
pub fn show_hud_panel_nonactivating(window: &Window) {
    if let Some(ns_win) = ns_window_from_gpui(window) {
        unsafe {
            let _: () = msg_send![&*ns_win, orderFrontRegardless];
        }
    }
}

/// Snapshot of `NSPasteboard::generalPasteboard` taken before synthesizing `Cmd+C`.
pub struct PasteboardSnapshot {
    change_count: isize,
    items: Vec<Vec<(String, Vec<u8>)>>,
    can_restore: bool,
}

/// Result of attempting to capture the currently selected text from the frontmost external app.
pub enum MacSelectionProbe {
    Immediate(String),
    NeedsSyntheticCopy(PasteboardSnapshot),
    AccessibilityUntrusted,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: core_foundation::dictionary::CFDictionaryRef) -> u8;
    fn AXUIElementCreateSystemWide() -> *const c_void;
    fn AXUIElementCopyAttributeValue(
        element: *const c_void,
        attribute: core_foundation::string::CFStringRef,
        value: *mut core_foundation::base::CFTypeRef,
    ) -> i32;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceCreate(state_id: i32) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(
        source: *const c_void,
        virtual_key: u16,
        key_down: bool,
    ) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
}

fn try_read_ax_selected_text() -> Option<String> {
    use core_foundation::base::{CFGetTypeID, CFRelease, CFTypeRef, TCFType};
    use core_foundation::string::CFString;

    unsafe {
        if AXIsProcessTrusted() == 0 {
            return None;
        }
        let sys = AXUIElementCreateSystemWide();
        if sys.is_null() {
            return None;
        }
        let mut focused: CFTypeRef = ptr::null();
        let attr_focused = CFString::from_static_string("AXFocusedUIElement");
        let err_f = AXUIElementCopyAttributeValue(
            sys,
            attr_focused.as_concrete_TypeRef(),
            &mut focused,
        );
        CFRelease(sys);
        if err_f != 0 || focused.is_null() {
            if !focused.is_null() {
                CFRelease(focused);
            }
            return None;
        }

        let mut selected: CFTypeRef = ptr::null();
        let attr_selected = CFString::from_static_string("AXSelectedText");
        let err_s = AXUIElementCopyAttributeValue(
            focused,
            attr_selected.as_concrete_TypeRef(),
            &mut selected,
        );
        CFRelease(focused);
        if err_s != 0 || selected.is_null() {
            if !selected.is_null() {
                CFRelease(selected);
            }
            return None;
        }

        let out = if CFGetTypeID(selected) == CFString::type_id() {
            let cf_str = CFString::wrap_under_create_rule(selected.cast());
            let s = cf_str.to_string();
            (!s.trim().is_empty()).then_some(s)
        } else {
            CFRelease(selected);
            None
        };
        out
    }
}

fn snapshot_general_pasteboard() -> PasteboardSnapshot {
    use objc2_foundation::NSArray;

    objc2::rc::autoreleasepool(|_| unsafe {
        let Some(pb_cls) = objc2::runtime::AnyClass::get(c"NSPasteboard") else {
            return PasteboardSnapshot {
                change_count: 0,
                items: Vec::new(),
                can_restore: false,
            };
        };
        let pb: *mut AnyObject = msg_send![pb_cls, generalPasteboard];
        if pb.is_null() {
            return PasteboardSnapshot {
                change_count: 0,
                items: Vec::new(),
                can_restore: false,
            };
        }
        let change_count: isize = msg_send![pb, changeCount];
        let mut total_bytes = 0usize;
        let mut can_restore = true;
        let mut items_out = Vec::new();
        let pb_items: Option<Retained<NSArray<AnyObject>>> = msg_send![pb, pasteboardItems];
        if let Some(pb_items) = pb_items {
            for item in pb_items.iter() {
                let types: Option<Retained<NSArray<NSString>>> = msg_send![&*item, types];
                let Some(types) = types else {
                    continue;
                };
                let mut pairs = Vec::new();
                for uti in types.iter() {
                    let data: Option<Retained<NSData>> = msg_send![&*item, dataForType: &*uti];
                    if let Some(data) = data {
                        let bytes = data.to_vec();
                        total_bytes = total_bytes.saturating_add(bytes.len());
                        if total_bytes > MAX_PASTEBOARD_SNAPSHOT_BYTES {
                            can_restore = false;
                            break;
                        }
                        pairs.push((uti.to_string(), bytes));
                    }
                }
                if !can_restore {
                    break;
                }
                if !pairs.is_empty() {
                    items_out.push(pairs);
                }
            }
        }
        if !can_restore {
            items_out.clear();
        }
        PasteboardSnapshot {
            change_count,
            items: items_out,
            can_restore,
        }
    })
}

fn restore_general_pasteboard(pb: *mut AnyObject, snapshot: &PasteboardSnapshot) {
    if !snapshot.can_restore {
        return;
    }
    objc2::rc::autoreleasepool(|_| unsafe {
        let Some(item_cls) = objc2::runtime::AnyClass::get(c"NSPasteboardItem") else {
            return;
        };
        let Some(arr_cls) = objc2::runtime::AnyClass::get(c"NSMutableArray") else {
            return;
        };
        let _: isize = msg_send![pb, clearContents];
        let arr: *mut AnyObject = msg_send![arr_cls, array];
        let transient_uti = NSString::from_str(UTI_TRANSIENT_MARKER);
        let empty_data = NSData::new();

        if snapshot.items.is_empty() {
            let item: *mut AnyObject = msg_send![item_cls, new];
            if !item.is_null() {
                let _: bool = msg_send![item, setData: &*empty_data, forType: &*transient_uti];
                let _: () = msg_send![arr, addObject: item];
                let _: () = msg_send![item, release];
            }
        } else {
            for pairs in &snapshot.items {
                let item: *mut AnyObject = msg_send![item_cls, new];
                if item.is_null() {
                    continue;
                }
                for (uti_str, bytes) in pairs {
                    let uti = NSString::from_str(uti_str);
                    let data = NSData::with_bytes(bytes);
                    let _: bool = msg_send![item, setData: &*data, forType: &*uti];
                }
                let _: bool = msg_send![item, setData: &*empty_data, forType: &*transient_uti];
                let _: () = msg_send![arr, addObject: item];
                let _: () = msg_send![item, release];
            }
        }
        let _: bool = msg_send![pb, writeObjects: arr];
    });
}

/// Begin capturing selected text from whichever external app is currently frontmost:
/// tries zero-side-effect `AXSelectedText` first, then checks Accessibility trust (prompting once),
/// and finally snapshots the pasteboard and posts a private-source `Cmd+C`.
pub fn begin_external_selection_capture() -> MacSelectionProbe {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;

    if let Some(text) = try_read_ax_selected_text() {
        return MacSelectionProbe::Immediate(text);
    }
    if unsafe { AXIsProcessTrusted() == 0 } {
        let key = CFString::from_static_string("AXTrustedCheckOptionPrompt");
        let val = CFBoolean::true_value();
        let opts = CFDictionary::from_CFType_pairs(&[(key, val)]);
        unsafe {
            let _ = AXIsProcessTrustedWithOptions(opts.as_concrete_TypeRef());
        }
        return MacSelectionProbe::AccessibilityUntrusted;
    }

    let snapshot = snapshot_general_pasteboard();
    unsafe {
        let src = CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_PRIVATE);
        let down = CGEventCreateKeyboardEvent(src, K_CG_VK_C, true);
        let up = CGEventCreateKeyboardEvent(src, K_CG_VK_C, false);
        if !down.is_null() {
            CGEventSetFlags(down, K_CG_EVENT_FLAG_MASK_COMMAND);
            CGEventPost(K_CG_HID_EVENT_TAP, down);
            core_foundation::base::CFRelease(down);
        }
        if !up.is_null() {
            CGEventSetFlags(up, K_CG_EVENT_FLAG_MASK_COMMAND);
            CGEventPost(K_CG_HID_EVENT_TAP, up);
            core_foundation::base::CFRelease(up);
        }
        if !src.is_null() {
            core_foundation::base::CFRelease(src);
        }
    }
    MacSelectionProbe::NeedsSyntheticCopy(snapshot)
}

/// Check whether the pasteboard `changeCount` changed after synthetic `Cmd+C`.
pub fn pasteboard_changed_since(snapshot: &PasteboardSnapshot) -> bool {
    objc2::rc::autoreleasepool(|_| unsafe {
        let Some(pb_cls) = objc2::runtime::AnyClass::get(c"NSPasteboard") else {
            return false;
        };
        let pb: *mut AnyObject = msg_send![pb_cls, generalPasteboard];
        if pb.is_null() {
            return false;
        }
        let cur_count: isize = msg_send![pb, changeCount];
        cur_count != snapshot.change_count
    })
}

/// Read the newly copied selection string and immediately restore the prior pasteboard snapshot
/// tagged with `org.nspasteboard.TransientType`.
pub fn finish_synthetic_copy_and_restore(snapshot: &PasteboardSnapshot) -> Option<String> {
    objc2::rc::autoreleasepool(|_| unsafe {
        let Some(pb_cls) = objc2::runtime::AnyClass::get(c"NSPasteboard") else {
            return None;
        };
        let pb: *mut AnyObject = msg_send![pb_cls, generalPasteboard];
        if pb.is_null() {
            return None;
        }
        let utf8_uti = NSString::from_str("public.utf8-plain-text");
        let legacy_type = NSString::from_str("NSStringPboardType");
        let extracted: Option<Retained<NSString>> = msg_send![pb, stringForType: &*utf8_uti];
        let text_opt = extracted.or_else(|| msg_send![pb, stringForType: &*legacy_type]);
        let result = text_opt
            .map(|ns| ns.to_string())
            .filter(|s| !s.trim().is_empty());
        restore_general_pasteboard(pb, snapshot);
        result
    })
}

/// Hide the window via `[ns_window orderOut:nil]` (keeps `Accessory` mode working and ensures
/// Dock clicks fire `Application::on_reopen`) and restore focus to the previous frontmost app.
pub fn hide_ns_window_and_restore_focus(window: &Window) {
    if let Some(ns_win) = ns_window_from_gpui(window) {
        ns_win.orderOut(None);
    }
    restore_previous_frontmost_app();
}

/// Classify the macOS system general pasteboard UTIs without reading image payload bytes.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn probe_pasteboard_image_kind() -> crate::piclist::PasteboardImageProbe {
    use crate::piclist::PasteboardImageProbe;
    use objc2_foundation::NSArray;

    objc2::rc::autoreleasepool(|_| unsafe {
        let Some(pb_cls) = objc2::runtime::AnyClass::get(c"NSPasteboard") else {
            return PasteboardImageProbe::None;
        };
        let pb: *mut AnyObject = msg_send![pb_cls, generalPasteboard];
        if pb.is_null() {
            return PasteboardImageProbe::None;
        }
        let types: Option<Retained<NSArray<NSString>>> = msg_send![pb, types];
        let Some(types) = types else {
            return PasteboardImageProbe::None;
        };
        let mut saw_tiff = false;
        let mut saw_svg = false;
        for uti in types.iter() {
            match uti.to_string().as_str() {
                "public.png" | "public.jpeg" | "org.webmproject.webp" | "com.compuserve.gif" => {
                    return PasteboardImageProbe::RasterExplicit;
                }
                "public.tiff" => saw_tiff = true,
                "public.svg-image" => saw_svg = true,
                _ => {}
            }
        }
        if saw_tiff {
            PasteboardImageProbe::TiffOnly
        } else if saw_svg {
            PasteboardImageProbe::SvgOnly
        } else {
            PasteboardImageProbe::None
        }
    })
}
