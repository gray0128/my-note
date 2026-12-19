#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::TitleBar;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::AlertDialog;
use gpui_kit::{
    ActivationPolicy, AnyWindowHandle, App, AppContext, Bounds, Entity, Menu, MenuItem, OsAction,
    QuitMode, Styled, SystemMenuType, TaskExt, Window, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowKind, WindowOptions, point, px, size,
};
use mynote_desktop::actions::{
    HideWindow, NewBlockBelow, NewBuffer, RequestQuit, SwitchPaletteQuartz, SwitchPaletteWarm,
    ToggleClipboardDrawer, ToggleCommandPalette, ToggleQuickCapture, ToggleReaderMode,
    ToggleSidebar, register_default_keybindings,
};
use mynote_desktop::bench::{print_report, run_headless_bench};
use mynote_desktop::corpus::CorpusKind;
use mynote_desktop::daemon_workbench::{
    DaemonWorkbenchView, QuickCaptureFloatingView, QuickExcerptHudView,
};
#[cfg(target_os = "macos")]
use mynote_desktop::macos_shell;
#[cfg(unix)]
use mynote_desktop::platform_shell::SingleInstanceActivator;
use mynote_desktop::platform_shell::{
    ActivationCommand, DesktopPlatformPolicy, GlobalHotkeyBinding, GlobalHotkeySlot, HudTone,
    LifecycleDecision, ShellCommand, bind_single_instance_command, try_send_activation_command_any,
};
use mynote_desktop::prefs::{DesktopPrefs, ThemePalette, ThemePreference};
use mynote_desktop::transport::LocalDaemonClient;
use mynote_desktop::workbench::WorkbenchView;

#[cfg(windows)]
fn attach_parent_console_if_present() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn build_app_menus(locale: mynote_desktop::prefs::Locale) -> Vec<Menu> {
    let is_zh = locale == mynote_desktop::prefs::Locale::ZhCn;
    vec![
        Menu::new("my-note").items([
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(
                if is_zh { "隐藏窗口" } else { "Hide Window" },
                HideWindow,
            ),
            MenuItem::separator(),
            MenuItem::action(
                if is_zh { "退出 my-note" } else { "Quit my-note" },
                RequestQuit,
            ),
        ]),
        Menu::new(if is_zh { "文件" } else { "File" }).items([
            MenuItem::action(
                if is_zh { "快速速记 / 检索" } else { "Quick Capture & Search" },
                ToggleQuickCapture,
            ),
            MenuItem::separator(),
            MenuItem::action(
                if is_zh { "新建笔记块" } else { "New Block" },
                NewBlockBelow,
            ),
            MenuItem::action(
                if is_zh { "新建笔记本" } else { "New Notebook" },
                NewBuffer,
            ),
            MenuItem::separator(),
            MenuItem::action(
                if is_zh {
                    "关闭窗口（保持后台常驻）"
                } else {
                    "Close Window (Keep Running in Background)"
                },
                HideWindow,
            ),
        ]),
        Menu::new(if is_zh { "编辑" } else { "Edit" }).items([
            MenuItem::os_action(
                if is_zh { "撤销" } else { "Undo" },
                gpui_kit::component::input::Undo,
                OsAction::Undo,
            ),
            MenuItem::os_action(
                if is_zh { "重做" } else { "Redo" },
                gpui_kit::component::input::Redo,
                OsAction::Redo,
            ),
            MenuItem::separator(),
            MenuItem::os_action(
                if is_zh { "剪切" } else { "Cut" },
                gpui_kit::component::input::Cut,
                OsAction::Cut,
            ),
            MenuItem::os_action(
                if is_zh { "复制" } else { "Copy" },
                gpui_kit::component::input::Copy,
                OsAction::Copy,
            ),
            MenuItem::os_action(
                if is_zh { "粘贴" } else { "Paste" },
                gpui_kit::component::input::Paste,
                OsAction::Paste,
            ),
            MenuItem::os_action(
                if is_zh { "全选" } else { "Select All" },
                gpui_kit::component::input::SelectAll,
                OsAction::SelectAll,
            ),
        ]),
        Menu::new(if is_zh { "视图" } else { "View" }).items([
            MenuItem::action(
                if is_zh { "命令面板" } else { "Command Palette" },
                ToggleCommandPalette,
            ),
            MenuItem::action(
                if is_zh { "专注阅读模式" } else { "Focus Reader Mode" },
                ToggleReaderMode,
            ),
            MenuItem::action(
                if is_zh { "切换侧边栏" } else { "Toggle Sidebar" },
                ToggleSidebar,
            ),
            MenuItem::action(
                if is_zh { "剪贴板抽屉" } else { "Clipboard Drawer" },
                ToggleClipboardDrawer,
            ),
            MenuItem::separator(),
            MenuItem::action(
                if is_zh {
                    "色温：纸墨暖调"
                } else {
                    "Color Tone: Editorial Warm"
                },
                SwitchPaletteWarm,
            ),
            MenuItem::action(
                if is_zh {
                    "色温：石英冷调"
                } else {
                    "Color Tone: Quartz Cool"
                },
                SwitchPaletteQuartz,
            ),
        ]),
    ]
}

fn hide_main_window(window: &mut Window, view: &Entity<DaemonWorkbenchView>, cx: &mut App) {
    view.update(cx, |v, cx| {
        let _ = v.handle_window_close_request(false, window, cx);
    });
    #[cfg(target_os = "macos")]
    {
        macos_shell::hide_ns_window_and_restore_focus(window);
        let prefs = DesktopPrefs::load();
        macos_shell::sync_menu_state(false, prefs.hide_dock_icon);
    }
    #[cfg(not(target_os = "macos"))]
    {
        window.minimize_window();
    }
}

fn show_and_activate_main_window(
    window: &mut Window,
    view: &Entity<DaemonWorkbenchView>,
    cx: &mut App,
) {
    #[cfg(target_os = "macos")]
    macos_shell::capture_previous_frontmost_app();

    cx.activate(true);
    window.activate_window();
    view.update(cx, |v, cx| {
        v.ensure_connected_on_activate(cx);
    });

    #[cfg(target_os = "macos")]
    {
        let prefs = DesktopPrefs::load();
        macos_shell::sync_menu_state(true, prefs.hide_dock_icon);
    }
}

fn handle_quit_request(window: &mut Window, view: &Entity<DaemonWorkbenchView>, cx: &mut App) {
    let decision = view.update(cx, |v, cx| v.handle_window_close_request(true, window, cx));
    match decision {
        LifecycleDecision::QuitAllowed | LifecycleDecision::HideWindowAndKeepResident => {
            cx.quit();
        }
        LifecycleDecision::QuitBlocked { message, .. } => {
            show_and_activate_main_window(window, view, cx);
            let is_zh = DesktopPrefs::load().locale == mynote_desktop::prefs::Locale::ZhCn;
            window.open_alert_dialog(cx, move |alert: AlertDialog, _, _| {
                alert
                    .centered()
                    .title(if is_zh {
                        "尚有未完成保存的内容"
                    } else {
                        "Unsaved Changes Pending"
                    })
                    .description(message.clone())
                    .confirm()
                    .on_ok(|_, _, cx| {
                        cx.quit();
                        true
                    })
            });
        }
    }
}

fn run_self_test(data_dir: &Path) -> i32 {
    #[cfg(windows)]
    attach_parent_console_if_present();

    let ping = match mynote_ipc_client::ping(data_dir) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("self-test ping failed: {e}");
            return 1;
        }
    };
    let ticket = match mynote_ipc_client::open_ticket(data_dir) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("self-test open_ticket failed: {e}");
            return 1;
        }
    };

    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("self-test tokio runtime failed: {e}");
            return 1;
        }
    };
    let client = match LocalDaemonClient::new(data_dir) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("self-test client init failed: {e}");
            return 1;
        }
    };
    let (auth_port, bootstrap_buffers, ws_ok) = match rt.block_on(async {
        let port = client.authenticate().await?;
        let boot = client.bootstrap().await?;
        let ws = client.connect_ws().await?;
        drop(ws);
        Ok::<_, mynote_desktop::transport::TransportError>((port, boot.buffers.len(), true))
    }) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("self-test HTTP/WS exchange failed: {e}");
            return 1;
        }
    };

    // Single-instance roundtrip on an isolated temp dir (never modifies user data_dir socket).
    let probe_dir = std::env::temp_dir().join(format!("mn-selftest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&probe_dir);
    let _ = std::fs::create_dir_all(&probe_dir);
    let single_instance_ok = {
        #[cfg(unix)]
        {
            let hit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let hit_cb = hit.clone();
            let guard = SingleInstanceActivator::bind(&probe_dir, move || {
                hit_cb.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            let ok = match guard {
                Ok(_g) => {
                    SingleInstanceActivator::try_activate_existing(&probe_dir).unwrap_or(false)
                        && hit.load(std::sync::atomic::Ordering::SeqCst)
                }
                Err(_) => false,
            };
            ok
        }
        #[cfg(not(unix))]
        {
            true
        }
    };
    let _ = std::fs::remove_dir_all(&probe_dir);
    if !single_instance_ok {
        eprintln!("self-test single-instance activation roundtrip failed");
        return 1;
    }

    #[cfg(target_os = "macos")]
    let hotkey_status = match macos_shell::probe_carbon_hotkey_registration() {
        Ok(st) => serde_json::json!({ "ok": true, "os_status": st }),
        Err(e) => {
            eprintln!("self-test Carbon hotkey registration failed: {e}");
            return 1;
        }
    };
    #[cfg(not(target_os = "macos"))]
    let hotkey_status = serde_json::json!({ "ok": true });

    let summary = serde_json::json!({
        "ok": true,
        "data_dir": data_dir.display().to_string(),
        "daemon_pid": ping.pid,
        "daemon_port": ticket.port(),
        "auth_port": auth_port,
        "bootstrap_buffers": bootstrap_buffers,
        "ws_connected": ws_ok,
        "single_instance_ok": single_instance_ok,
        "hotkey_probe": hotkey_status,
    });
    println!("{summary}");
    0
}

fn apply_theme_preference(
    pref: ThemePreference,
    palette: ThemePalette,
    window: &mut Window,
    cx: &mut App,
) {
    mynote_desktop::theme::apply_desktop_theme(pref, palette, Some(window), cx);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let mut run_bench = false;
    let mut run_selftest = false;
    let mut quick_capture_launch = false;
    let mut quick_excerpt_launch = false;
    let mut bench_samples = 7usize;
    let mut use_synthetic_corpus = false;
    let mut initial_corpus = CorpusKind::MixedWrap;
    let mut daemon_dir: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg.starts_with("-psn_") {
            i += 1;
            continue;
        }
        if arg == "-NSDocumentRevisionsDebugMode" {
            i += 2;
            continue;
        }
        if arg.starts_with("-NS") || arg == "-ApplePersistenceIgnoreState" {
            i += 1;
            continue;
        }
        match arg {
            "--bench" => run_bench = true,
            "--self-test" => run_selftest = true,
            "--activate" => {}
            "--quick-capture" => quick_capture_launch = true,
            "--quick-excerpt" => quick_excerpt_launch = true,
            "--samples" if i + 1 < args.len() => {
                i += 1;
                bench_samples = args[i].parse().unwrap_or(7);
            }
            "--corpus" if i + 1 < args.len() => {
                i += 1;
                if let Some(kind) = CorpusKind::parse_cli(&args[i]) {
                    use_synthetic_corpus = true;
                    initial_corpus = kind;
                } else {
                    eprintln!(
                        "Unknown corpus `{}`; valid values: empty | 1000 | 1mib | mixed",
                        args[i]
                    );
                    std::process::exit(2);
                }
            }
            "--daemon-dir" | "--data-dir" if i + 1 < args.len() => {
                i += 1;
                daemon_dir = Some(PathBuf::from(&args[i]));
            }
            "--help" | "-h" => {
                #[cfg(windows)]
                attach_parent_console_if_present();
                println!(
                    "mynote-desktop — Native GPUI desktop workbench for my-note\n\
                     Usage:\n\
                       mynote-desktop [--data-dir <PATH>] [--activate] [--quick-capture] [--quick-excerpt]\n\
                       mynote-desktop --corpus empty|1000|1mib|mixed\n\
                       mynote-desktop --bench [--samples N]\n\
                       mynote-desktop --self-test [--data-dir <PATH>]"
                );
                return;
            }
            other => {
                #[cfg(windows)]
                attach_parent_console_if_present();
                eprintln!("Unknown argument: {other} (run with --help for usage)");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let _policy = DesktopPlatformPolicy::detect_current();

    if run_bench {
        #[cfg(windows)]
        attach_parent_console_if_present();
        let report = run_headless_bench(bench_samples);
        print_report(&report);
        return;
    }

    let resolved_data_dir = mynote_ipc_client::resolve_data_dir(daemon_dir);

    if run_selftest {
        std::process::exit(run_self_test(&resolved_data_dir));
    }

    if !use_synthetic_corpus {
        let act_cmd = if quick_excerpt_launch {
            ActivationCommand::QuickExcerpt
        } else if quick_capture_launch {
            ActivationCommand::QuickCapture
        } else {
            ActivationCommand::Activate
        };
        if let Ok(true) = try_send_activation_command_any(&resolved_data_dir, act_cmd) {
            return;
        }
    }

    let (shell_tx, shell_rx) = tokio::sync::mpsc::unbounded_channel::<ShellCommand>();
    let _single_instance_guard = if !use_synthetic_corpus {
        let tx_ipc = shell_tx.clone();
        bind_single_instance_command(&resolved_data_dir, move |cmd| {
            let shell_cmd = match cmd {
                ActivationCommand::Activate => ShellCommand::ActivateWindow,
                ActivationCommand::QuickCapture => ShellCommand::ToggleQuickCapture,
                ActivationCommand::QuickExcerpt => ShellCommand::TriggerGlobalQuickExcerpt,
            };
            let _ = tx_ipc.send(shell_cmd);
        })
        .ok()
    } else {
        None
    };

    let prefs = DesktopPrefs::load();
    let app = gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .with_quit_mode(QuitMode::Explicit);

    let tx_reopen = shell_tx.clone();
    app.on_reopen(move |_cx| {
        let _ = tx_reopen.send(ShellCommand::ActivateWindow);
    });

    app.run(move |cx| {
        cx.set_app_identity("dev.mynote.desktop", "my-note");
        gpui_kit::init(cx);
        mynote_desktop::mermaid::prewarm_font_resolver();
        register_default_keybindings(cx);
        cx.set_menus(build_app_menus(prefs.locale));

        #[cfg(target_os = "macos")]
        {
            macos_shell::set_tray_locale(prefs.locale);
            macos_shell::install_shell_hooks_inside_gpui_run(
                shell_tx.clone(),
                prefs.effective_window_hotkey(),
                prefs.effective_quick_capture_hotkey(),
                prefs.effective_quick_excerpt_hotkey(),
                prefs.hide_dock_icon,
            );
            if prefs.hide_dock_icon {
                cx.set_activation_policy(ActivationPolicy::Accessory);
            }
            macos_shell::capture_previous_frontmost_app();
        }
        #[cfg(windows)]
        {
            mynote_desktop::platform_shell::install_windows_hotkey_hooks(
                shell_tx.clone(),
                prefs.effective_window_hotkey(),
                prefs.effective_quick_capture_hotkey(),
                prefs.effective_quick_excerpt_hotkey(),
            );
        }

        cx.on_app_quit(|_cx| async {
            #[cfg(target_os = "macos")]
            macos_shell::teardown_shell_hooks();
            #[cfg(windows)]
            mynote_desktop::platform_shell::teardown_windows_hotkey_hooks();
        })
        .detach();

        let tx_quit = shell_tx.clone();
        cx.on_action(move |_: &RequestQuit, _cx| {
            let _ = tx_quit.send(ShellCommand::RequestQuit);
        });
        let tx_hide = shell_tx.clone();
        cx.on_action(move |_: &HideWindow, _cx| {
            let _ = tx_hide.send(ShellCommand::ToggleWindow);
        });

        let bounds = Bounds::centered(None, size(px(1180.0), px(780.0)), cx);
        let hide_on_boot = quick_capture_launch || quick_excerpt_launch;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("dev.mynote.desktop".to_string()),
            window_decorations: Some(WindowDecorations::Client),
            window_min_size: Some(size(px(720.0), px(480.0))),
            show: !hide_on_boot,
            focus: !hide_on_boot,
            use_display_p3: true,
            ..TitleBar::window_options()
        };

        if use_synthetic_corpus {
            gpui_kit::open_window(options, cx, move |window, cx| {
                apply_theme_preference(prefs.theme, prefs.palette, window, cx);
                cx.new(|cx| WorkbenchView::with_default_pool(initial_corpus, window, cx))
            })
            .detach_and_log_err(cx);
            return;
        }

        struct QcPanelState {
            handle: AnyWindowHandle,
            view: Entity<QuickCaptureFloatingView>,
            is_open: bool,
            summoned_hidden: bool,
        }

        struct HudPanelState {
            handle: AnyWindowHandle,
            view: Entity<QuickExcerptHudView>,
            seq: u64,
        }

        let main_window_slot: Rc<RefCell<Option<AnyWindowHandle>>> = Rc::new(RefCell::new(None));
        let main_view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(RefCell::new(None));
        let qc_panel_slot: Rc<RefCell<Option<QcPanelState>>> = Rc::new(RefCell::new(None));
        let hud_panel_slot: Rc<RefCell<Option<HudPanelState>>> = Rc::new(RefCell::new(None));
        let hud_opening: Rc<std::cell::Cell<bool>> = Rc::new(std::cell::Cell::new(false));
        let hud_pending: Rc<RefCell<Option<(HudTone, String)>>> = Rc::new(RefCell::new(None));
        let qc_opening: Rc<std::cell::Cell<bool>> = Rc::new(std::cell::Cell::new(false));
        let qc_cancel_open: Rc<std::cell::Cell<bool>> = Rc::new(std::cell::Cell::new(false));
        let qc_last_focus_close: Rc<std::cell::Cell<Option<std::time::Instant>>> =
            Rc::new(std::cell::Cell::new(None));

        let win_slot_open = main_window_slot.clone();
        let view_slot_open = main_view_slot.clone();
        let data_dir_open = resolved_data_dir.clone();
        let initial_theme = prefs.theme;
        let initial_palette = prefs.palette;
        let shell_tx_view = shell_tx.clone();
        let open_quick_capture_on_boot = quick_capture_launch;
        let run_quick_excerpt_on_boot = quick_excerpt_launch;

        let open_task = gpui_kit::open_window(options, cx, move |window, cx| {
            apply_theme_preference(initial_theme, initial_palette, window, cx);
            window
                .observe_window_appearance(move |window, cx| {
                    let cur_prefs = DesktopPrefs::load();
                    if cur_prefs.theme == ThemePreference::System {
                        mynote_desktop::theme::apply_desktop_theme(
                            ThemePreference::System,
                            cur_prefs.palette,
                            Some(window),
                            cx,
                        );
                    }
                })
                .detach();

            let view = cx.new(|cx| {
                let mut v = DaemonWorkbenchView::new_desktop(data_dir_open, true, window, cx);
                v.set_shell_command_sender(shell_tx_view);
                v
            });
            let view_for_close = view.clone();
            window.on_window_should_close(cx, move |window, cx| {
                hide_main_window(window, &view_for_close, cx);
                false
            });
            *view_slot_open.borrow_mut() = Some(view.clone());
            view
        });

        let win_slot_pump = main_window_slot.clone();
        let view_slot_pump = main_view_slot.clone();
        let qc_slot_pump = qc_panel_slot.clone();
        let qc_opening_pump = qc_opening.clone();
        let qc_cancel_pump = qc_cancel_open.clone();
        let qc_focus_close_pump = qc_last_focus_close.clone();
        let hud_slot_pump = hud_panel_slot.clone();
        let hud_opening_pump = hud_opening.clone();
        let hud_pending_pump = hud_pending.clone();
        let shell_tx_pump = shell_tx.clone();
        let shell_tx_boot = shell_tx.clone();
        let initial_hide_dock = prefs.hide_dock_icon;
        cx.spawn(async move |cx| {
            if let Ok((win_handle, view)) = open_task.await {
                *win_slot_open.borrow_mut() = Some(win_handle);
                *view_slot_pump.borrow_mut() = Some(view.clone());
                if open_quick_capture_on_boot || run_quick_excerpt_on_boot {
                    let _ = cx.update(|app| {
                        let _ = win_handle.update(app, |_, window, _app| {
                            #[cfg(target_os = "macos")]
                            {
                                macos_shell::hide_ns_window_and_restore_focus(window);
                                macos_shell::sync_menu_state(false, initial_hide_dock);
                            }
                            #[cfg(not(target_os = "macos"))]
                            {
                                window.minimize_window();
                            }
                        });
                        if open_quick_capture_on_boot {
                            let _ = shell_tx_boot.send(ShellCommand::ToggleQuickCapture);
                        } else if run_quick_excerpt_on_boot {
                            let _ = shell_tx_boot.send(ShellCommand::TriggerGlobalQuickExcerpt);
                        }
                    });
                } else if !initial_hide_dock {
                    let _ = cx.update(|app| {
                        let _ = win_handle.update(app, |_, window, app| {
                            app.activate(true);
                            window.activate_window();
                        });
                    });
                }
            }

            let hide_qc_if_open = |slot: &Rc<RefCell<Option<QcPanelState>>>,
                                   opening: &Rc<std::cell::Cell<bool>>,
                                   cancel_open: &Rc<std::cell::Cell<bool>>,
                                   main_win: AnyWindowHandle,
                                   app: &mut App,
                                   restore_prev: bool,
                                   destroy_window: bool|
             -> bool {
                if opening.get() {
                    cancel_open.set(true);
                    return true;
                }
                let (was_open, summoned_hidden, qh, qv) = {
                    let mut borrow = slot.borrow_mut();
                    let Some(st) = borrow.as_mut() else {
                        return false;
                    };
                    let was_open = st.is_open;
                    let summoned_hidden = st.summoned_hidden;
                    let qh = st.handle;
                    let qv = st.view.clone();
                    st.is_open = false;
                    (was_open, summoned_hidden, qh, qv)
                };
                if destroy_window {
                    let _ = qh.update(app, |_, w, _| {
                        #[cfg(target_os = "macos")]
                        macos_shell::hide_quick_capture_panel(w);
                        w.remove_window();
                    });
                    *slot.borrow_mut() = None;
                    return was_open;
                }
                if !was_open {
                    return false;
                }
                qv.update(app, |v, cx| {
                    v.mark_hidden_from_shell(cx);
                });
                let _ = qh.update(app, |_, w, _| {
                    #[cfg(target_os = "macos")]
                    macos_shell::hide_quick_capture_panel(w);
                    #[cfg(not(target_os = "macos"))]
                    w.minimize_window();
                });
                if restore_prev {
                    if summoned_hidden {
                        #[cfg(target_os = "macos")]
                        macos_shell::restore_previous_frontmost_app();
                    } else {
                        #[cfg(target_os = "macos")]
                        let should_refocus = macos_shell::is_app_active();
                        #[cfg(not(target_os = "macos"))]
                        let should_refocus = true;
                        if should_refocus {
                            let _ = main_win.update(app, |_, w, _| {
                                w.activate_window();
                            });
                        }
                    }
                }
                true
            };

            let mut rx = shell_rx;
            while let Some(cmd) = rx.recv().await {
                let win_opt = *win_slot_pump.borrow();
                let view_opt = view_slot_pump.borrow().clone();
                let (Some(win_handle), Some(view)) = (win_opt, view_opt) else {
                    continue;
                };
                let _ = cx.update(|app| {
                    if matches!(cmd, ShellCommand::ToggleQuickCapture) {
                        if hide_qc_if_open(
                            &qc_slot_pump,
                            &qc_opening_pump,
                            &qc_cancel_pump,
                            win_handle,
                            app,
                            true,
                            false,
                        ) {
                            qc_focus_close_pump.set(None);
                            return;
                        }
                        if let Some(t0) = qc_focus_close_pump.take() {
                            if t0.elapsed() < std::time::Duration::from_millis(300) {
                                return;
                            }
                        }
                        let (was_main_active, is_main_visible) = win_handle
                            .update(app, |_, window, _| {
                                #[cfg(target_os = "macos")]
                                {
                                    (
                                        macos_shell::is_ns_window_visible_and_active(window),
                                        macos_shell::is_ns_window_visible(window),
                                    )
                                }
                                #[cfg(not(target_os = "macos"))]
                                {
                                    let active = window.is_window_active();
                                    (active, active)
                                }
                            })
                            .unwrap_or((false, false));
                        let summoned_hidden = !was_main_active;
                        if summoned_hidden {
                            #[cfg(target_os = "macos")]
                            macos_shell::capture_previous_frontmost_app();
                        }
                        #[cfg(target_os = "macos")]
                        if !is_main_visible {
                            // Main window is orderOut-hidden so activating the app never reveals it,
                            // while ensuring macOS grants key focus to the floating Quick Capture panel.
                            app.activate(true);
                        }

                        let existing = qc_slot_pump.borrow_mut().as_mut().map(|st| {
                            st.is_open = true;
                            st.summoned_hidden = summoned_hidden;
                            (st.handle, st.view.clone())
                        });
                        if let Some((qh, qv)) = existing {
                            let qc_prefs = DesktopPrefs::load();
                            let _ = qh.update(app, |_, qc_win, app| {
                                apply_theme_preference(qc_prefs.theme, qc_prefs.palette, qc_win, app);
                                qv.update(app, |v, cx| {
                                    v.prepare_for_open(summoned_hidden, qc_win, cx);
                                });
                                #[cfg(target_os = "macos")]
                                macos_shell::show_quick_capture_panel(qc_win);
                                #[cfg(not(target_os = "macos"))]
                                qc_win.activate_window();
                            });
                            return;
                        }

                        let display_bounds = app
                            .primary_display()
                            .map(|d| d.bounds())
                            .unwrap_or_else(|| {
                                Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0)))
                            });
                        let qc_w = px(652.0);
                        let qc_h = px(420.0);
                        let qc_x =
                            display_bounds.origin.x + (display_bounds.size.width - qc_w) * 0.5;
                        let qc_y = display_bounds.origin.y
                            + (display_bounds.size.height * 0.18).max(px(72.0));
                        let qc_bounds = Bounds::new(point(qc_x, qc_y), size(qc_w, qc_h));
                        let qc_opts = WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(qc_bounds)),
                            titlebar: None,
                            window_background: WindowBackgroundAppearance::Transparent,
                            focus: true,
                            show: true,
                            kind: WindowKind::PopUp,
                            is_movable: false,
                            is_resizable: false,
                            is_minimizable: false,
                            use_display_p3: true,
                            app_id: Some("dev.mynote.desktop.quick-capture".to_string()),
                            ..Default::default()
                        };

                        let qc_slot_for_finish = qc_slot_pump.clone();
                        let qc_focus_close_finish = qc_focus_close_pump.clone();
                        let main_win_for_finish = win_handle;
                        let main_view_for_finish = view.clone();
                        let on_finish: std::rc::Rc<
                            dyn Fn(Option<(String, String)>, bool, &mut Window, &mut App),
                        > = std::rc::Rc::new(move |jump, is_focus_loss, qc_win, app| {
                            let was_hidden = {
                                let mut borrow = qc_slot_for_finish.borrow_mut();
                                if let Some(st) = borrow.as_mut() {
                                    let h = st.summoned_hidden;
                                    st.is_open = false;
                                    h
                                } else {
                                    summoned_hidden
                                }
                            };
                            if is_focus_loss && jump.is_none() {
                                qc_focus_close_finish.set(Some(std::time::Instant::now()));
                            } else {
                                qc_focus_close_finish.set(None);
                            }
                            #[cfg(target_os = "macos")]
                            macos_shell::hide_quick_capture_panel(qc_win);
                            #[cfg(not(target_os = "macos"))]
                            qc_win.minimize_window();

                            if let Some((buf_id, blk_id)) = jump {
                                let _ = main_win_for_finish.update(app, |_, main_win, app| {
                                    show_and_activate_main_window(
                                        main_win,
                                        &main_view_for_finish,
                                        app,
                                    );
                                    main_view_for_finish.update(app, |v, cx| {
                                        v.jump_from_quick_capture_public(
                                            &buf_id, &blk_id, main_win, cx,
                                        );
                                    });
                                });
                            } else if was_hidden {
                                #[cfg(target_os = "macos")]
                                macos_shell::restore_previous_frontmost_app();
                            } else {
                                #[cfg(target_os = "macos")]
                                let should_refocus = macos_shell::is_app_active();
                                #[cfg(not(target_os = "macos"))]
                                let should_refocus = true;
                                if should_refocus {
                                    let _ = main_win_for_finish.update(app, |_, w, _| {
                                        w.activate_window();
                                    });
                                }
                            }
                        });

                        let qc_slot_store = qc_slot_pump.clone();
                        let qc_opening_done = qc_opening_pump.clone();
                        let qc_cancel_done = qc_cancel_pump.clone();
                        qc_opening_pump.set(true);
                        qc_cancel_pump.set(false);
                        let wb_for_qc = view.clone();
                        let qc_prefs = DesktopPrefs::load();
                        let qv_built: Rc<RefCell<Option<Entity<QuickCaptureFloatingView>>>> =
                            Rc::new(RefCell::new(None));
                        let qv_built_in = qv_built.clone();
                        let qc_open_task = app.open_window(qc_opts, move |qc_win, cx| {
                            apply_theme_preference(qc_prefs.theme, qc_prefs.palette, qc_win, cx);
                            #[cfg(target_os = "macos")]
                            macos_shell::configure_quick_capture_panel(qc_win);
                            let qv = cx.new(|cx| {
                                QuickCaptureFloatingView::new(
                                    wb_for_qc,
                                    summoned_hidden,
                                    on_finish,
                                    qc_win,
                                    cx,
                                )
                            });
                            *qv_built_in.borrow_mut() = Some(qv.clone());
                            cx.new(|cx| {
                                gpui_kit::base::Root::new(qv, qc_win, cx)
                                    .bg(gpui_kit::transparent_black())
                            })
                        });
                        app.spawn(async move |async_cx| {
                            let res = qc_open_task.await;
                            qc_opening_done.set(false);
                            let cancelled = qc_cancel_done.replace(false);
                            if let (Ok(win_h), Some(qv)) = (res, qv_built.borrow_mut().take()) {
                                let qh: AnyWindowHandle = win_h.into();
                                *qc_slot_store.borrow_mut() = Some(QcPanelState {
                                    handle: qh,
                                    view: qv.clone(),
                                    is_open: !cancelled,
                                    summoned_hidden,
                                });
                                let _ = async_cx.update(|app| {
                                    let _ = qh.update(app, |_, w, app| {
                                        if cancelled {
                                            qv.update(app, |v, cx| {
                                                v.mark_hidden_from_shell(cx);
                                            });
                                            #[cfg(target_os = "macos")]
                                            macos_shell::hide_quick_capture_panel(w);
                                            #[cfg(not(target_os = "macos"))]
                                            w.minimize_window();
                                        } else {
                                            #[cfg(target_os = "macos")]
                                            macos_shell::show_quick_capture_panel(w);
                                            #[cfg(not(target_os = "macos"))]
                                            w.activate_window();
                                        }
                                    });
                                });
                            }
                        })
                        .detach();
                        return;
                    }

                    if matches!(cmd, ShellCommand::ShowFloatingHud { .. }) {
                        let ShellCommand::ShowFloatingHud { tone, message: msg } = cmd else {
                            unreachable!();
                        };
                        let hold_ms_for = |t: HudTone| match t {
                            HudTone::Success => 1800u64,
                            HudTone::Warning | HudTone::Error => 2600u64,
                        };
                        let existing = hud_slot_pump.borrow_mut().as_mut().map(|st| {
                            st.seq = st.seq.wrapping_add(1);
                            (st.handle, st.view.clone(), st.seq)
                        });
                        let hud_slot_hide = hud_slot_pump.clone();
                        if let Some((hh, hv, my_seq)) = existing {
                            let hud_prefs = DesktopPrefs::load();
                            let hold_ms = hold_ms_for(tone);
                            let _ = hh.update(app, |_, w, app| {
                                apply_theme_preference(hud_prefs.theme, hud_prefs.palette, w, app);
                                hv.update(app, |v, cx| v.set_feedback(tone, msg, cx));
                                #[cfg(target_os = "macos")]
                                macos_shell::show_hud_panel_nonactivating(w);
                                #[cfg(not(target_os = "macos"))]
                                w.activate_window();
                            });
                            app.spawn(async move |async_cx| {
                                async_cx
                                    .background_executor()
                                    .timer(std::time::Duration::from_millis(hold_ms))
                                    .await;
                                let _ = async_cx.update(|app| {
                                    let should_hide = hud_slot_hide
                                        .borrow()
                                        .as_ref()
                                        .is_some_and(|st| st.seq == my_seq);
                                    if should_hide {
                                        let _ = hh.update(app, |_, w, _| {
                                            #[cfg(target_os = "macos")]
                                            macos_shell::hide_quick_capture_panel(w);
                                            #[cfg(not(target_os = "macos"))]
                                            w.minimize_window();
                                        });
                                    }
                                });
                            })
                            .detach();
                            return;
                        }
                        if hud_opening_pump.get() {
                            *hud_pending_pump.borrow_mut() = Some((tone, msg));
                            return;
                        }
                        hud_opening_pump.set(true);
                        let display_bounds = app
                            .primary_display()
                            .map(|d| d.bounds())
                            .unwrap_or_else(|| {
                                Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0)))
                            });
                        let hud_w = px(460.0);
                        let hud_h = px(84.0);
                        let hud_x =
                            display_bounds.origin.x + (display_bounds.size.width - hud_w) * 0.5;
                        let hud_y = display_bounds.origin.y + px(56.0);
                        let hud_bounds = Bounds::new(point(hud_x, hud_y), size(hud_w, hud_h));
                        let hud_opts = WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(hud_bounds)),
                            titlebar: None,
                            window_background: WindowBackgroundAppearance::Transparent,
                            focus: false,
                            show: true,
                            kind: WindowKind::PopUp,
                            is_movable: false,
                            is_resizable: false,
                            is_minimizable: false,
                            use_display_p3: true,
                            app_id: Some("dev.mynote.desktop.hud".to_string()),
                            ..Default::default()
                        };
                        let hud_prefs = DesktopPrefs::load();
                        let hv_built: Rc<RefCell<Option<Entity<QuickExcerptHudView>>>> =
                            Rc::new(RefCell::new(None));
                        let hv_built_in = hv_built.clone();
                        let hud_open_task = app.open_window(hud_opts, move |hud_win, cx| {
                            apply_theme_preference(hud_prefs.theme, hud_prefs.palette, hud_win, cx);
                            #[cfg(target_os = "macos")]
                            macos_shell::configure_hud_panel(hud_win);
                            let hv = cx.new(|_| QuickExcerptHudView::new(tone, msg));
                            *hv_built_in.borrow_mut() = Some(hv.clone());
                            cx.new(|cx| {
                                gpui_kit::base::Root::new(hv, hud_win, cx)
                                    .bg(gpui_kit::transparent_black())
                            })
                        });
                        let hud_slot_store = hud_panel_slot.clone();
                        let hud_opening_done = hud_opening_pump.clone();
                        let hud_pending_done = hud_pending_pump.clone();
                        app.spawn(async move |async_cx| {
                            let res = hud_open_task.await;
                            hud_opening_done.set(false);
                            if let (Ok(win_h), Some(hv)) = (res, hv_built.borrow_mut().take()) {
                                let hh: AnyWindowHandle = win_h.into();
                                let my_seq = 1u64;
                                let pending_update = hud_pending_done.borrow_mut().take();
                                let effective_tone =
                                    pending_update.as_ref().map(|(t, _)| *t).unwrap_or(tone);
                                *hud_slot_store.borrow_mut() = Some(HudPanelState {
                                    handle: hh,
                                    view: hv.clone(),
                                    seq: my_seq,
                                });
                                let _ = async_cx.update(|app| {
                                    if let Some((latest_tone, latest_msg)) = pending_update {
                                        let _ = hh.update(app, |_, _, app| {
                                            hv.update(app, |v, cx| {
                                                v.set_feedback(latest_tone, latest_msg, cx);
                                            });
                                        });
                                    }
                                    let _ = hh.update(app, |_, w, _| {
                                        #[cfg(target_os = "macos")]
                                        macos_shell::show_hud_panel_nonactivating(w);
                                    });
                                });
                                async_cx
                                    .background_executor()
                                    .timer(std::time::Duration::from_millis(hold_ms_for(
                                        effective_tone,
                                    )))
                                    .await;
                                let _ = async_cx.update(|app| {
                                    let should_hide = hud_slot_store
                                        .borrow()
                                        .as_ref()
                                        .is_some_and(|st| st.seq == my_seq);
                                    if should_hide {
                                        let _ = hh.update(app, |_, w, _| {
                                            #[cfg(target_os = "macos")]
                                            macos_shell::hide_quick_capture_panel(w);
                                            #[cfg(not(target_os = "macos"))]
                                            w.minimize_window();
                                        });
                                    }
                                });
                            }
                        })
                        .detach();
                        return;
                    }

                    if matches!(cmd, ShellCommand::TriggerGlobalQuickExcerpt) {
                        let locale = view.read(app).prefs().locale;
                        let s = mynote_desktop::i18n::t(locale);
                        #[cfg(target_os = "macos")]
                        let app_active = win_handle
                            .update(app, |_, w, _| macos_shell::is_ns_window_visible_and_active(w))
                            .unwrap_or(false);
                        #[cfg(not(target_os = "macos"))]
                        let app_active = win_handle
                            .update(app, |_, w, _| w.is_window_active())
                            .unwrap_or(false);

                        if app_active {
                            match view.read(app).selected_tier1_text_if_any(app) {
                                Ok(Some(sel)) => {
                                    let _ = shell_tx_pump.send(ShellCommand::QuickExcerpt(sel));
                                }
                                Ok(None) => {
                                    let _ = shell_tx_pump.send(ShellCommand::ShowFloatingHud {
                                        tone: HudTone::Warning,
                                        message: s.excerpt_no_selection_hud.to_string(),
                                    });
                                }
                                Err(msg) => {
                                    let _ = shell_tx_pump.send(ShellCommand::ShowFloatingHud {
                                        tone: HudTone::Error,
                                        message: msg.to_string(),
                                    });
                                }
                            }
                            return;
                        }

                        #[cfg(target_os = "macos")]
                        {
                            match macos_shell::begin_external_selection_capture() {
                                macos_shell::MacSelectionProbe::Immediate(text) => {
                                    let _ = shell_tx_pump.send(ShellCommand::QuickExcerpt(text));
                                }
                                macos_shell::MacSelectionProbe::AccessibilityUntrusted => {
                                    let _ = shell_tx_pump.send(ShellCommand::ShowFloatingHud {
                                        tone: HudTone::Warning,
                                        message: s.excerpt_ax_permission_hud.to_string(),
                                    });
                                }
                                macos_shell::MacSelectionProbe::NeedsSyntheticCopy(snapshot) => {
                                    let tx_done = shell_tx_pump.clone();
                                    let empty_msg = s.excerpt_no_selection_hud.to_string();
                                    app.spawn(async move |async_cx| {
                                        let mut changed = false;
                                        for _ in 0..25 {
                                            async_cx
                                                .background_executor()
                                                .timer(std::time::Duration::from_millis(12))
                                                .await;
                                            if macos_shell::pasteboard_changed_since(&snapshot) {
                                                changed = true;
                                                break;
                                            }
                                        }
                                        if changed {
                                            async_cx
                                                .background_executor()
                                                .timer(std::time::Duration::from_millis(8))
                                                .await;
                                            if let Some(text) =
                                                macos_shell::finish_synthetic_copy_and_restore(
                                                    &snapshot,
                                                )
                                            {
                                                let _ = tx_done
                                                    .send(ShellCommand::QuickExcerpt(text));
                                            } else {
                                                let _ =
                                                    tx_done.send(ShellCommand::ShowFloatingHud {
                                                        tone: HudTone::Warning,
                                                        message: empty_msg,
                                                    });
                                            }
                                        } else {
                                            let _ = tx_done.send(ShellCommand::ShowFloatingHud {
                                                tone: HudTone::Warning,
                                                message: empty_msg,
                                            });
                                        }
                                    })
                                    .detach();
                                }
                            }
                        }
                        #[cfg(windows)]
                        {
                            let old_clip = app.read_from_clipboard();
                            mynote_desktop::platform_shell::synthesize_windows_ctrl_c();
                            let tx_done = shell_tx_pump.clone();
                            let empty_msg = s.excerpt_no_selection_hud.to_string();
                            app.spawn(async move |async_cx| {
                                async_cx
                                    .background_executor()
                                    .timer(std::time::Duration::from_millis(90))
                                    .await;
                                let _ = async_cx.update(|app| {
                                    let copied = app
                                        .read_from_clipboard()
                                        .and_then(|c| c.text())
                                        .filter(|t| !t.trim().is_empty());
                                    if let Some(prev) = old_clip {
                                        app.write_to_clipboard(prev);
                                    }
                                    if let Some(text) = copied {
                                        let _ = tx_done.send(ShellCommand::QuickExcerpt(text));
                                    } else {
                                        let _ = tx_done.send(ShellCommand::ShowFloatingHud {
                                            tone: HudTone::Warning,
                                            message: empty_msg,
                                        });
                                    }
                                });
                            })
                            .detach();
                        }
                        #[cfg(not(any(target_os = "macos", windows)))]
                        {
                            let text_opt = app
                                .read_from_primary()
                                .and_then(|c| c.text())
                                .filter(|t| !t.trim().is_empty())
                                .or_else(|| {
                                    app.read_from_clipboard()
                                        .and_then(|c| c.text())
                                        .filter(|t| !t.trim().is_empty())
                                });
                            if let Some(text) = text_opt {
                                let _ = shell_tx_pump.send(ShellCommand::QuickExcerpt(text));
                            } else {
                                let _ = shell_tx_pump.send(ShellCommand::ShowFloatingHud {
                                    tone: HudTone::Warning,
                                    message: s.excerpt_no_selection_hud.to_string(),
                                });
                            }
                        }
                        return;
                    }

                    if matches!(cmd, ShellCommand::RequestQuit) {
                        if let Some(st) = hud_slot_pump.borrow_mut().take() {
                            let _ = st.handle.update(app, |_, w, _| {
                                #[cfg(target_os = "macos")]
                                macos_shell::hide_quick_capture_panel(w);
                                w.remove_window();
                            });
                        }
                    }

                    if matches!(
                        cmd,
                        ShellCommand::ActivateWindow
                            | ShellCommand::ToggleWindow
                            | ShellCommand::NewBlock
                            | ShellCommand::OpenClipboard
                            | ShellCommand::LockVault
                            | ShellCommand::RequestQuit
                    ) {
                        hide_qc_if_open(
                            &qc_slot_pump,
                            &qc_opening_pump,
                            &qc_cancel_pump,
                            win_handle,
                            app,
                            false,
                            matches!(cmd, ShellCommand::RequestQuit),
                        );
                    }

                    let _ = win_handle.update(app, |_, window, app| {
                        match cmd {
                            ShellCommand::ActivateWindow => {
                                show_and_activate_main_window(window, &view, app);
                            }
                            ShellCommand::ToggleWindow => {
                                #[cfg(target_os = "macos")]
                                let should_hide = macos_shell::is_ns_window_visible_and_active(window);
                                #[cfg(not(target_os = "macos"))]
                                let should_hide = window.is_window_active();

                                if should_hide {
                                    hide_main_window(window, &view, app);
                                } else {
                                    show_and_activate_main_window(window, &view, app);
                                }
                            }
                            ShellCommand::ToggleQuickCapture
                            | ShellCommand::TriggerGlobalQuickExcerpt
                            | ShellCommand::ShowFloatingHud { .. } => unreachable!(),
                            ShellCommand::QuickExcerpt(ref _text) => {
                                view.update(app, |v, cx| {
                                    v.apply_shell_command_from_bus(cmd.clone(), window, cx);
                                });
                            }
                            ShellCommand::NewBlock | ShellCommand::OpenClipboard => {
                                show_and_activate_main_window(window, &view, app);
                                view.update(app, |v, cx| {
                                    v.apply_shell_command_from_bus(cmd.clone(), window, cx);
                                });
                            }
                            ShellCommand::LockVault => {
                                view.update(app, |v, cx| {
                                    v.apply_shell_command_from_bus(ShellCommand::LockVault, window, cx);
                                });
                            }
                            ShellCommand::SetHotkeyPreset(preset) => {
                                view.update(app, |v, cx| {
                                    let _ = v.set_global_hotkey_binding(
                                        GlobalHotkeySlot::ToggleWindow,
                                        GlobalHotkeyBinding::from_preset(preset),
                                        window,
                                        cx,
                                    );
                                });
                            }
                            ShellCommand::SetGlobalHotkey { slot, binding } => {
                                view.update(app, |v, cx| {
                                    let _ = v.set_global_hotkey_binding(slot, binding, window, cx);
                                });
                            }
                            ShellCommand::SetHideDockIcon(hide) => {
                                let mut p = DesktopPrefs::load();
                                p.hide_dock_icon = hide;
                                p.save();
                                app.set_activation_policy(if hide {
                                    ActivationPolicy::Accessory
                                } else {
                                    ActivationPolicy::Regular
                                });
                                #[cfg(target_os = "macos")]
                                macos_shell::sync_menu_state(true, hide);
                                if !hide {
                                    show_and_activate_main_window(window, &view, app);
                                }
                            }
                            ShellCommand::RequestQuit => {
                                handle_quit_request(window, &view, app);
                            }
                        }
                    });
                });
            }
        })
        .detach();
    });
}
