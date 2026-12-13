//! Cross-platform desktop shell lifecycle, single-instance window activation, hotkey policy
//! (including Wayland fallback), and macOS / Windows / Linux delivery helpers (Stage D).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use sha2::{Digest, Sha256};

use crate::sync_engine::ExitGuard;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopOs {
    MacOs,
    Windows,
    Linux,
}

impl DesktopOs {
    pub fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            Self::Linux
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyCapability {
    /// Global OS shortcut available (macOS Cocoa hotkey / Windows RegisterHotKey / Linux X11).
    NativeGlobalShortcut {
        backend: &'static str,
        default_chord: &'static str,
    },
    /// Wayland session without compositor-independent global hotkey API: never crashes,
    /// preserves explicit `mynote-desktop --activate` command, desktop launcher, and tray entry.
    UnavailableWaylandFallback {
        activate_command: String,
        tray_supported: bool,
        compositor_hint: &'static str,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopPlatformPolicy {
    pub os: DesktopOs,
    pub is_wayland: bool,
    pub hotkey: HotkeyCapability,
    pub hide_keeps_process_resident: bool,
    pub supports_system_tray: bool,
    pub daemon_transport_kind: &'static str,
}

impl DesktopPlatformPolicy {
    pub fn detect_current() -> Self {
        let wayland_display = std::env::var("WAYLAND_DISPLAY").ok();
        let xdg_session = std::env::var("XDG_SESSION_TYPE").ok();
        Self::detect_from_env(
            DesktopOs::current(),
            wayland_display.as_deref(),
            xdg_session.as_deref(),
        )
    }

    pub fn detect_from_env(
        os: DesktopOs,
        wayland_display: Option<&str>,
        xdg_session_type: Option<&str>,
    ) -> Self {
        match os {
            DesktopOs::MacOs => Self {
                os,
                is_wayland: false,
                hotkey: HotkeyCapability::NativeGlobalShortcut {
                    backend: "macos-carbon-hotkey",
                    default_chord: "Option+Space",
                },
                hide_keeps_process_resident: true,
                supports_system_tray: true,
                daemon_transport_kind: "unix-domain-socket-0600",
            },
            DesktopOs::Windows => Self {
                os,
                is_wayland: false,
                hotkey: HotkeyCapability::NativeGlobalShortcut {
                    backend: "win32-register-hotkey",
                    default_chord: "Alt+Space",
                },
                hide_keeps_process_resident: true,
                supports_system_tray: true,
                daemon_transport_kind: "windows-named-pipe-owner-sddl",
            },
            DesktopOs::Linux => {
                let is_wayland = wayland_display
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
                    || xdg_session_type
                        .map(|s| s.eq_ignore_ascii_case("wayland"))
                        .unwrap_or(false);
                if is_wayland {
                    Self {
                        os,
                        is_wayland: true,
                        hotkey: HotkeyCapability::UnavailableWaylandFallback {
                            activate_command: "mynote-desktop --activate".to_string(),
                            tray_supported: true,
                            compositor_hint: "Wayland 无统一全局热键协议；请使用系统托盘、桌面启动器或在合成器（如 Hyprland/Sway）绑定 `mynote-desktop --activate`",
                        },
                        hide_keeps_process_resident: true,
                        supports_system_tray: true,
                        daemon_transport_kind: "unix-domain-socket-0600",
                    }
                } else {
                    Self {
                        os,
                        is_wayland: false,
                        hotkey: HotkeyCapability::NativeGlobalShortcut {
                            backend: "x11-xgrabkey",
                            default_chord: "Alt+Space",
                        },
                        hide_keeps_process_resident: true,
                        supports_system_tray: true,
                        daemon_transport_kind: "unix-domain-socket-0600",
                    }
                }
            }
        }
    }
}

/// Distinct window lifecycle decision distinguishing Hide (resident hot-wake) from Quit (process exit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifecycleDecision {
    /// Hide the main window after flushing Tier 1 drafts and executing the 4-step Vault atomic lock.
    HideWindowAndKeepResident,
    /// Safe to terminate process immediately.
    QuitAllowed,
    /// Block silent exit and prompt user to wait or explicitly discard unsaved work.
    QuitBlocked { guard: ExitGuard, message: String },
}

pub fn evaluate_window_close(quit_requested: bool, guard: ExitGuard) -> LifecycleDecision {
    if !quit_requested {
        return LifecycleDecision::HideWindowAndKeepResident;
    }
    match guard {
        ExitGuard::Clean => LifecycleDecision::QuitAllowed,
        ExitGuard::PendingInFlight { count } => LifecycleDecision::QuitBlocked {
            guard: ExitGuard::PendingInFlight { count },
            message: format!("仍有 {count} 个在途保存请求，请等待完成或明确放弃"),
        },
        ExitGuard::PendingSealedCommits { count } => LifecycleDecision::QuitBlocked {
            guard: ExitGuard::PendingSealedCommits { count },
            message: format!("仍有 {count} 份未送达本机 Daemon 的密文草稿，禁止静默退出"),
        },
        ExitGuard::UnsavedDrafts { ref block_ids } => {
            let n = block_ids.len();
            LifecycleDecision::QuitBlocked {
                guard,
                message: format!("仍有 {n} 个块存在未落盘草稿或未决冲突，禁止静默退出"),
            }
        }
    }
}

/// Deterministic cross-platform desktop single-instance activation endpoint.
pub fn activation_socket_path(data_dir: &Path) -> PathBuf {
    let candidate = data_dir.join("desktop-activate.sock");
    if candidate.as_os_str().len() < 96 {
        return candidate;
    }
    let mut hasher = Sha256::new();
    hasher.update(data_dir.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    PathBuf::from("/tmp").join(format!("mn-desk-{hex}.sock"))
}

/// Deterministic Windows single-instance named pipe endpoint matching Owner-SDDL naming convention.
pub fn windows_activation_pipe_name(data_dir: &Path) -> String {
    let digest = blake3::hash(data_dir.to_string_lossy().as_bytes());
    let hex: String = digest.as_bytes()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!(r"\\.\pipe\mynote-desktop-{hex}")
}

/// Generate Linux XDG `.desktop` launcher entry for Wayland/X11 explicit activation.
pub fn render_linux_desktop_entry(bin_path: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=my-note\n\
         Comment=Local-first E2EE scratchpad workbench\n\
         Exec={bin_path} --activate\n\
         Terminal=false\n\
         Categories=Utility;Office;TextEditor;\n\
         StartupNotify=true\n"
    )
}

/// Generate macOS LaunchAgent / upgrade handoff metadata descriptor.
pub fn render_macos_activation_spec(bin_path: &str) -> String {
    format!(
        "label=io.mynote.desktop\n\
         program={bin_path}\n\
         activate_arg=--activate\n\
         hide_keeps_resident=true\n\
         daemon_ipc=unix-domain-socket-0600\n"
    )
}

/// Single-instance activation server on Unix (`0600` UDS) so repeated invocations focus the
/// existing GPUI window instead of spawning duplicate processes.
#[cfg(unix)]
pub struct SingleInstanceActivator {
    socket_path: PathBuf,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

#[cfg(unix)]
impl SingleInstanceActivator {
    /// Try to activate an already-running desktop instance for `data_dir`.
    /// Returns `Ok(true)` if an existing instance acknowledged `ACTIVATE`, `Ok(false)` if none is running.
    pub fn try_activate_existing(data_dir: &Path) -> std::io::Result<bool> {
        use std::os::unix::net::UnixStream;
        let path = activation_socket_path(data_dir);
        let Ok(mut stream) = UnixStream::connect(&path) else {
            return Ok(false);
        };
        stream.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(std::time::Duration::from_secs(2)))?;
        stream.write_all(b"ACTIVATE\n")?;
        stream.flush()?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        Ok(n > 0 && line.trim() == "OK")
    }

    /// Bind the single-instance activation socket with strict `0600` permissions and invoke
    /// `on_activate` whenever a secondary launch requests window focus.
    pub fn bind<F>(data_dir: &Path, on_activate: F) -> std::io::Result<Self>
    where
        F: Fn() + Send + Sync + 'static,
    {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;

        let socket_path = activation_socket_path(data_dir);
        if let Some(parent) = socket_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let _ = std::fs::remove_file(&socket_path);
        let listener = UnixListener::bind(&socket_path)?;
        std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let cb = Arc::new(on_activate);
        let handle = thread::Builder::new()
            .name("gpui-single-instance".to_string())
            .spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                            let mut line = String::new();
                            let mut reader = BufReader::new(&stream);
                            if reader.read_line(&mut line).is_ok() && line.trim() == "ACTIVATE" {
                                cb();
                                let _ = stream.write_all(b"OK\n");
                                let _ = stream.flush();
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(std::time::Duration::from_millis(25));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn single-instance activation thread");

        Ok(Self {
            socket_path,
            stop,
            handle: Some(handle),
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

#[cfg(unix)]
impl Drop for SingleInstanceActivator {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}
