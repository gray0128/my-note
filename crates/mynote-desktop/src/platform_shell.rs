//! Cross-platform desktop shell lifecycle, single-instance window activation, hotkey policy
//! (including Wayland fallback), safe existing-daemon autostart, and OS delivery helpers.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyPreset {
    CtrlOptSpace,
    OptSpace,
    OptCmdN,
    CtrlOptN,
    Disabled,
}

impl HotkeyPreset {
    pub fn default_for_os() -> Self {
        Self::CtrlOptSpace
    }

    pub fn all_macos() -> [Self; 5] {
        [
            Self::CtrlOptSpace,
            Self::OptSpace,
            Self::OptCmdN,
            Self::CtrlOptN,
            Self::Disabled,
        ]
    }

    pub fn macos_label(self) -> &'static str {
        self.macos_label_for(crate::prefs::Locale::En)
    }

    pub fn macos_label_for(self, locale: crate::prefs::Locale) -> &'static str {
        match self {
            Self::CtrlOptSpace => "⌃⌥Space",
            Self::OptSpace => "⌥Space",
            Self::OptCmdN => "⌥⌘N",
            Self::CtrlOptN => "⌃⌥N",
            Self::Disabled => {
                if locale == crate::prefs::Locale::ZhCn {
                    "已关闭"
                } else {
                    "Off"
                }
            }
        }
    }
}

/// Commands dispatched from OS-level hooks (Carbon hotkey, NSStatusItem, UDS/Named Pipe activator)
/// across an async MPSC bus to the GPUI main thread without ever touching `AppCell` from callbacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellCommand {
    ActivateWindow,
    ToggleWindow,
    NewBlock,
    OpenClipboard,
    LockVault,
    SetHotkeyPreset(HotkeyPreset),
    SetHideDockIcon(bool),
    RequestQuit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyCapability {
    /// Global OS shortcut available (macOS Cocoa/Carbon hotkey / Windows RegisterHotKey / Linux X11).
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
                    default_chord: "Ctrl+Option+Space",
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
                    default_chord: "Ctrl+Alt+Space",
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
                            compositor_hint: "Wayland has no compositor-independent global hotkey protocol; use the system tray, desktop launcher, or bind `mynote-desktop --activate` in your compositor (e.g. Hyprland/Sway).",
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
    evaluate_window_close_localized(quit_requested, guard, crate::prefs::Locale::En)
}

pub fn evaluate_window_close_localized(
    quit_requested: bool,
    guard: ExitGuard,
    locale: crate::prefs::Locale,
) -> LifecycleDecision {
    if !quit_requested {
        return LifecycleDecision::HideWindowAndKeepResident;
    }
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    match guard {
        ExitGuard::Clean => LifecycleDecision::QuitAllowed,
        ExitGuard::PendingInFlight { count } => LifecycleDecision::QuitBlocked {
            guard: ExitGuard::PendingInFlight { count },
            message: if is_zh {
                format!("仍有 {count} 个在途保存请求，请等待完成或明确放弃")
            } else {
                format!("{count} save request(s) still in flight; wait for completion or discard explicitly")
            },
        },
        ExitGuard::PendingSealedCommits { count } => LifecycleDecision::QuitBlocked {
            guard: ExitGuard::PendingSealedCommits { count },
            message: if is_zh {
                format!("仍有 {count} 份未送达本机服务的密文草稿，禁止静默退出")
            } else {
                format!("{count} encrypted draft(s) have not yet reached the local service; silent quit is blocked")
            },
        },
        ExitGuard::UnsavedDrafts { ref block_ids } => {
            let n = block_ids.len();
            LifecycleDecision::QuitBlocked {
                guard,
                message: if is_zh {
                    format!("仍有 {n} 个块存在未落盘草稿或未决冲突，禁止静默退出")
                } else {
                    format!("{n} block(s) have unsaved drafts or unresolved conflicts; silent quit is blocked")
                },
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
         Icon=dev.mynote.desktop\n\
         StartupWMClass=dev.mynote.desktop\n\
         Terminal=false\n\
         Categories=Utility;Office;TextEditor;\n\
         StartupNotify=true\n"
    )
}

/// Generate macOS LaunchAgent / upgrade handoff metadata descriptor.
pub fn render_macos_activation_spec(bin_path: &str) -> String {
    format!(
        "label=dev.mynote.desktop\n\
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
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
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
                            // On macOS/BSD, accepted sockets inherit O_NONBLOCK from a nonblocking
                            // listener; restore blocking mode so read_line honors read_timeout
                            // instead of failing immediately with WouldBlock.
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                            let mut line = String::new();
                            let mut reader = BufReader::new(&stream);
                            if reader.read_line(&mut line).is_ok() && line.trim() == "ACTIVATE" {
                                cb();
                                let _ = stream.write_all(b"OK\n");
                                let _ = stream.flush();
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(25));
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

/// Cross-platform helper: try waking an already-running `mynote-desktop` for `data_dir`.
pub fn try_activate_existing_any(data_dir: &Path) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        SingleInstanceActivator::try_activate_existing(data_dir)
    }
    #[cfg(windows)]
    {
        use std::fs::OpenOptions;
        use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
        let pipe_name = windows_activation_pipe_name(data_dir);
        let pipe_w: Vec<u16> = pipe_name.encode_utf16().chain(core::iter::once(0)).collect();
        let ready = unsafe { WaitNamedPipeW(pipe_w.as_ptr(), 150) };
        if ready == 0 {
            return Ok(false);
        }
        let Ok(mut pipe) = OpenOptions::new().read(true).write(true).open(&pipe_name) else {
            return Ok(false);
        };
        pipe.write_all(b"ACTIVATE\n")?;
        pipe.flush()?;
        let mut reader = BufReader::new(pipe);
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        Ok(n > 0 && line.trim() == "OK")
    }
}

#[cfg(windows)]
pub struct WindowsSingleInstanceActivator {
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl WindowsSingleInstanceActivator {
    pub fn bind<F>(data_dir: &Path, on_activate: F) -> std::io::Result<Self>
    where
        F: Fn() + Send + Sync + 'static,
    {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows_sys::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_BYTE, PIPE_WAIT,
        };

        let pipe_name = windows_activation_pipe_name(data_dir);
        let pipe_w: Vec<u16> = pipe_name.encode_utf16().chain(core::iter::once(0)).collect();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let cb = Arc::new(on_activate);

        let first_handle = unsafe {
            CreateNamedPipeW(
                pipe_w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                512,
                512,
                50,
                std::ptr::null(),
            )
        };
        if first_handle == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }

        let raw_first = first_handle as usize;
        let handle = thread::Builder::new()
            .name("gpui-win-single-instance".to_string())
            .spawn(move || {
                let mut current = raw_first as windows_sys::Win32::Foundation::HANDLE;
                while !stop_bg.load(Ordering::Relaxed) {
                    if current == INVALID_HANDLE_VALUE {
                        current = unsafe {
                            CreateNamedPipeW(
                                pipe_w.as_ptr(),
                                PIPE_ACCESS_DUPLEX,
                                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                                1,
                                512,
                                512,
                                50,
                                std::ptr::null(),
                            )
                        };
                        if current == INVALID_HANDLE_VALUE {
                            thread::sleep(Duration::from_millis(50));
                            continue;
                        }
                    }
                    let connected = unsafe { ConnectNamedPipe(current, std::ptr::null_mut()) } != 0
                        || std::io::Error::last_os_error().raw_os_error()
                            == Some(ERROR_PIPE_CONNECTED as i32);
                    if connected && !stop_bg.load(Ordering::Relaxed) {
                        let mut file = unsafe { std::fs::File::from_raw_handle(current as *mut _) };
                        let mut reader = BufReader::new(&file);
                        let mut line = String::new();
                        if reader.read_line(&mut line).is_ok() && line.trim() == "ACTIVATE" {
                            cb();
                            let _ = file.write_all(b"OK\n");
                            let _ = file.flush();
                        }
                        drop(file);
                        current = INVALID_HANDLE_VALUE;
                    } else {
                        unsafe {
                            CloseHandle(current);
                        }
                        current = INVALID_HANDLE_VALUE;
                    }
                }
                if current != INVALID_HANDLE_VALUE {
                    unsafe {
                        CloseHandle(current);
                    }
                }
            })
            .expect("spawn windows single-instance thread");

        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
}

#[cfg(windows)]
impl Drop for WindowsSingleInstanceActivator {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.handle.take();
    }
}

pub enum SingleInstanceGuard {
    #[cfg(unix)]
    Unix(SingleInstanceActivator),
    #[cfg(windows)]
    Windows(WindowsSingleInstanceActivator),
}

pub fn bind_single_instance<F>(data_dir: &Path, on_activate: F) -> std::io::Result<SingleInstanceGuard>
where
    F: Fn() + Send + Sync + 'static,
{
    #[cfg(unix)]
    {
        SingleInstanceActivator::bind(data_dir, on_activate).map(SingleInstanceGuard::Unix)
    }
    #[cfg(windows)]
    {
        WindowsSingleInstanceActivator::bind(data_dir, on_activate).map(SingleInstanceGuard::Windows)
    }
}

/// Locate the `mynote` CLI binary for auto-starting an ALREADY-INITIALIZED local daemon.
pub fn resolve_mynote_cli_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let bin_name = if cfg!(windows) { "mynote.exe" } else { "mynote" };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    for fixed in [
        "/opt/homebrew/bin/mynote",
        "/usr/local/bin/mynote",
        "/usr/bin/mynote",
    ] {
        let p = PathBuf::from(fixed);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(bin_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonAutostartOutcome {
    AlreadyRunning,
    SpawnedAndReady,
    FreshUninitialized,
    DaemonBinaryNotFound,
    SpawnFailed(String),
}

/// Safely ensure the local daemon is running WITHOUT ever creating an orphan `mynote.db` on fresh machines:
/// - If `ping(data_dir)` already succeeds, returns `AlreadyRunning`.
/// - If `<data_dir>/mynote.db` does NOT exist yet, returns `FreshUninitialized` without spawning anything.
/// - Only when `mynote.db` ALREADY exists and the daemon is stopped, spawns `mynote daemon --data-dir <dir>`
///   detached and waits briefly for `ping` readiness.
pub fn ensure_existing_daemon_running(data_dir: &Path) -> DaemonAutostartOutcome {
    if crate::local_ipc_client::ping(data_dir).is_ok() {
        return DaemonAutostartOutcome::AlreadyRunning;
    }
    if !data_dir.join("mynote.db").is_file() {
        return DaemonAutostartOutcome::FreshUninitialized;
    }
    let Some(cli_bin) = resolve_mynote_cli_binary() else {
        return DaemonAutostartOutcome::DaemonBinaryNotFound;
    };

    let mut cmd = Command::new(&cli_bin);
    cmd.arg("--data-dir")
        .arg(data_dir)
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }

    if let Err(err) = cmd.spawn() {
        return DaemonAutostartOutcome::SpawnFailed(err.to_string());
    }

    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        if crate::local_ipc_client::ping(data_dir).is_ok() {
            return DaemonAutostartOutcome::SpawnedAndReady;
        }
        thread::sleep(Duration::from_millis(50));
    }
    DaemonAutostartOutcome::SpawnFailed(
        "Local service startup timed out; check logs or run `mynote daemon` manually".to_string(),
    )
}
