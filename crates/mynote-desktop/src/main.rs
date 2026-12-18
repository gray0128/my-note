#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::TitleBar;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::AlertDialog;
use gpui_kit::{
    ActivationPolicy, AnyWindowHandle, App, AppContext, Bounds, Entity, Menu, MenuItem, OsAction,
    QuitMode, SystemMenuType, TaskExt, Window, WindowBounds, WindowDecorations, WindowOptions, px,
    size,
};
use mynote_desktop::actions::{
    HideWindow, NewBlockBelow, NewBuffer, RequestQuit, ToggleClipboardDrawer, ToggleCommandPalette,
    ToggleSidebar, register_default_keybindings,
};
use mynote_desktop::bench::{print_report, run_headless_bench};
use mynote_desktop::corpus::CorpusKind;
use mynote_desktop::daemon_workbench::DaemonWorkbenchView;
#[cfg(target_os = "macos")]
use mynote_desktop::macos_shell;
#[cfg(unix)]
use mynote_desktop::platform_shell::SingleInstanceActivator;
use mynote_desktop::platform_shell::{
    DesktopPlatformPolicy, LifecycleDecision, ShellCommand, bind_single_instance,
    try_activate_existing_any,
};
use mynote_desktop::prefs::{DesktopPrefs, ThemePreference};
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
                if is_zh { "切换侧边栏" } else { "Toggle Sidebar" },
                ToggleSidebar,
            ),
            MenuItem::action(
                if is_zh { "剪贴板抽屉" } else { "Clipboard Drawer" },
                ToggleClipboardDrawer,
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

fn apply_theme_preference(pref: ThemePreference, window: &mut Window, cx: &mut App) {
    mynote_desktop::theme::apply_editorial_theme(pref, Some(window), cx);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let mut run_bench = false;
    let mut run_selftest = false;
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
                       mynote-desktop [--data-dir <PATH>] [--activate]\n\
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
        if let Ok(true) = try_activate_existing_any(&resolved_data_dir) {
            return;
        }
    }

    let (shell_tx, shell_rx) = tokio::sync::mpsc::unbounded_channel::<ShellCommand>();
    let _single_instance_guard = if !use_synthetic_corpus {
        let tx_ipc = shell_tx.clone();
        bind_single_instance(&resolved_data_dir, move || {
            let _ = tx_ipc.send(ShellCommand::ActivateWindow);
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
                prefs.hotkey_preset,
                prefs.hide_dock_icon,
            );
            if prefs.hide_dock_icon {
                cx.set_activation_policy(ActivationPolicy::Accessory);
            }
            macos_shell::capture_previous_frontmost_app();
        }

        cx.on_app_quit(|_cx| async {
            #[cfg(target_os = "macos")]
            macos_shell::teardown_shell_hooks();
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
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("dev.mynote.desktop".to_string()),
            window_decorations: Some(WindowDecorations::Client),
            window_min_size: Some(size(px(720.0), px(480.0))),
            use_display_p3: true,
            ..TitleBar::window_options()
        };

        if use_synthetic_corpus {
            gpui_kit::open_window(options, cx, move |window, cx| {
                apply_theme_preference(prefs.theme, window, cx);
                cx.new(|cx| WorkbenchView::with_default_pool(initial_corpus, window, cx))
            })
            .detach_and_log_err(cx);
            return;
        }

        let main_window_slot: Rc<RefCell<Option<AnyWindowHandle>>> = Rc::new(RefCell::new(None));
        let main_view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(RefCell::new(None));

        let win_slot_open = main_window_slot.clone();
        let view_slot_open = main_view_slot.clone();
        let data_dir_open = resolved_data_dir.clone();
        let initial_theme = prefs.theme;

        let open_task = gpui_kit::open_window(options, cx, move |window, cx| {
            apply_theme_preference(initial_theme, window, cx);
            window
                .observe_window_appearance(move |window, cx| {
                    let cur_prefs = DesktopPrefs::load();
                    if cur_prefs.theme == ThemePreference::System {
                        mynote_desktop::theme::apply_editorial_theme(
                            ThemePreference::System,
                            Some(window),
                            cx,
                        );
                    }
                })
                .detach();

            let view = cx.new(|cx| DaemonWorkbenchView::new_desktop(data_dir_open, true, window, cx));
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
        let initial_hide_dock = prefs.hide_dock_icon;
        cx.spawn(async move |cx| {
            if let Ok((win_handle, view)) = open_task.await {
                *win_slot_open.borrow_mut() = Some(win_handle);
                *view_slot_pump.borrow_mut() = Some(view);
                if !initial_hide_dock {
                    let _ = cx.update(|app| {
                        let _ = win_handle.update(app, |_, window, app| {
                            app.activate(true);
                            window.activate_window();
                        });
                    });
                }
            }

            let mut rx = shell_rx;
            while let Some(cmd) = rx.recv().await {
                let win_opt = *win_slot_pump.borrow();
                let view_opt = view_slot_pump.borrow().clone();
                let (Some(win_handle), Some(view)) = (win_opt, view_opt) else {
                    continue;
                };
                let _ = cx.update(|app| {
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
                                let mut p = DesktopPrefs::load();
                                p.hotkey_preset = preset;
                                p.save();
                                #[cfg(target_os = "macos")]
                                macos_shell::update_hotkey_preset(preset);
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
