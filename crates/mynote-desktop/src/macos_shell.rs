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
    NSRunningApplication, NSStatusBar, NSStatusItem, NSView, NSWindow, NSWorkspace,
};
use objc2_foundation::{NSData, NSSize, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tokio::sync::mpsc::UnboundedSender;

use crate::platform_shell::{HotkeyPreset, ShellCommand};

const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const K_EVENT_HOT_KEY_PRESSED: u32 = 6;
const K_EVENT_PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const TYPE_EVENT_HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
const K_MYNOTE_HOTKEY_SIGNATURE: u32 = u32::from_be_bytes(*b"MNOT");
const K_MYNOTE_HOTKEY_ID: u32 = 1;

const K_VK_SPACE: u32 = 0x31;
const K_VK_ANSI_N: u32 = 0x2D;
const CMD_KEY: u32 = 1 << 8;
const OPTION_KEY: u32 = 1 << 11;
const CONTROL_KEY: u32 = 1 << 12;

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
    if err == 0
        && hotkey_id.signature == K_MYNOTE_HOTKEY_SIGNATURE
        && hotkey_id.id == K_MYNOTE_HOTKEY_ID
    {
        if let Ok(guard) = hotkey_sender_slot().lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(ShellCommand::ToggleWindow);
            }
        }
    }
    0
}

fn carbon_spec(preset: HotkeyPreset) -> Option<(u32, u32)> {
    match preset {
        HotkeyPreset::CtrlOptSpace => Some((K_VK_SPACE, CONTROL_KEY | OPTION_KEY)),
        HotkeyPreset::OptSpace => Some((K_VK_SPACE, OPTION_KEY)),
        HotkeyPreset::OptCmdN => Some((K_VK_ANSI_N, OPTION_KEY | CMD_KEY)),
        HotkeyPreset::CtrlOptN => Some((K_VK_ANSI_N, CONTROL_KEY | OPTION_KEY)),
        HotkeyPreset::Disabled => None,
    }
}

/// Probe Carbon hotkey registration & unregistration for `--self-test`.
pub fn probe_carbon_hotkey_registration() -> Result<i32, String> {
    let mut ref_ptr: EventHotKeyRef = ptr::null_mut();
    let hotkey_id = EventHotKeyID {
        signature: K_MYNOTE_HOTKEY_SIGNATURE,
        id: K_MYNOTE_HOTKEY_ID,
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

struct StatusTargetIvars {
    tx: UnboundedSender<ShellCommand>,
    window_visible: Cell<bool>,
    hide_dock_icon: Cell<bool>,
    current_preset: Cell<HotkeyPreset>,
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
                            self.ivars().current_preset.get(),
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

        #[unsafe(method(menuNewBlock:))]
        fn menu_new_block(&self, _sender: &AnyObject) {
            let _ = self.ivars().tx.send(ShellCommand::NewBlock);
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
            let _ = self.ivars().tx.send(ShellCommand::SetHotkeyPreset(preset));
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
        preset: HotkeyPreset,
        hide_dock_icon: bool,
    ) -> Retained<Self> {
        let this = Self::alloc().set_ivars(StatusTargetIvars {
            tx,
            window_visible: Cell::new(true),
            hide_dock_icon: Cell::new(hide_dock_icon),
            current_preset: Cell::new(preset),
        });
        unsafe { msg_send![super(this), init] }
    }
}

struct MacShellState {
    status_item: Retained<NSStatusItem>,
    target: Retained<StatusBarTarget>,
    event_handler: EventHandlerRef,
    hotkey_ref: Option<EventHotKeyRef>,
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
    current_preset: HotkeyPreset,
    hide_dock: bool,
) -> Retained<NSMenu> {
    let locale = current_tray_locale();
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    let preset_label = current_preset.macos_label_for(locale);
    let menu = NSMenu::new(mtm);
    let toggle_label = if window_visible {
        if is_zh {
            format!("隐藏窗口 ({preset_label})")
        } else {
            format!("Hide Window ({preset_label})")
        }
    } else if is_zh {
        format!("显示窗口 ({preset_label})")
    } else {
        format!("Show Window ({preset_label})")
    };
    add_menu_item(&menu, &toggle_label, sel!(menuToggleWindow:), target, "");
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
    for preset in HotkeyPreset::all_macos() {
        let item = add_menu_item(
            &hk_sub,
            preset.macos_label_for(locale),
            sel!(menuSelectHotkey:),
            target,
            "",
        );
        item.setTag(hotkey_tag(preset));
        item.setState(if preset == current_preset {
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
    initial_preset: HotkeyPreset,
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
    let target = StatusBarTarget::new(tx, initial_preset, hide_dock_icon);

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

    let hotkey_ref = register_carbon_hotkey_internal(initial_preset);

    MACOS_SHELL_STATE.with(|slot| {
        *slot.borrow_mut() = Some(MacShellState {
            status_item,
            target,
            event_handler: handler_ref,
            hotkey_ref,
        });
    });
}

fn register_carbon_hotkey_internal(preset: HotkeyPreset) -> Option<EventHotKeyRef> {
    let (key_code, modifiers) = carbon_spec(preset)?;
    let mut ref_ptr: EventHotKeyRef = ptr::null_mut();
    let hotkey_id = EventHotKeyID {
        signature: K_MYNOTE_HOTKEY_SIGNATURE,
        id: K_MYNOTE_HOTKEY_ID,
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
        Some(ref_ptr)
    } else {
        None
    }
}

/// Update active Carbon global hotkey preset at runtime.
pub fn update_hotkey_preset(preset: HotkeyPreset) {
    MACOS_SHELL_STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            if let Some(old_ref) = state.hotkey_ref.take() {
                unsafe {
                    let _ = UnregisterEventHotKey(old_ref);
                }
            }
            state.hotkey_ref = register_carbon_hotkey_internal(preset);
            state.target.ivars().current_preset.set(preset);
        }
    });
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
            if let Some(hk) = state.hotkey_ref.take() {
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

/// Hide the window via `[ns_window orderOut:nil]` (keeps `Accessory` mode working and ensures
/// Dock clicks fire `Application::on_reopen`) and restore focus to the previous frontmost app.
pub fn hide_ns_window_and_restore_focus(window: &Window) {
    if let Some(ns_win) = ns_window_from_gpui(window) {
        ns_win.orderOut(None);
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
