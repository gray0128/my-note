//! CLI command execution.

use crate::cli::{
    build_cli, AddArgs, BlockCommand, BufCommand, Cli, Commands, DaemonArgs, DeviceCommand, FormatArgs,
    ImportCommand, KeyringCommand, LsArgs, RecoveryCommand, RestoreArgs, SearchArgs, SpaceCommand,
    SyncCommand, TrashCommand, VaultCommand, WatchArgs,
};
use crate::daemon::{run_daemon_foreground, DaemonConfig};
use crate::formatters::{format_block_content_with_host, format_content_with_host};
use crate::help::render_topic;
use crate::local_ipc::{
    subscribe_ipc, try_send_ipc, ApplyMeta, ApplyRequest, LocalIpcRequest, LocalIpcResponse,
    SubscribeControl, SubscribeFilters,
};
use crate::output::{emit_error, emit_json, emit_jsonl, CliMeta, OutputMode};
use crate::sync_client::{ensure_clip_key, render_terminal_qr, RelayClient};

#[path = "runner_clip.rs"]
mod runner_clip;
#[path = "runner_ext.rs"]
mod runner_ext;
use base64::Engine;
use clap::Parser;
use mynote_core::crypto::{decrypt_mnb1, encrypt_mnb1, RecoveryKeypair, VaultHeaderV1};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::ids::{BlockId, DeviceId, KeyId, OpId, Ulid, VkekKid};
use mynote_core::model::KeyMaterialKind;
use mynote_core::sync::StoreMutation;
use mynote_core::vault::{
    change_vault_passphrase, create_vault_header, detect_secret_pattern, unlock_vault_with_passphrase,
    unseal_vault_with_recovery, UnlockedVaultKeys,
};
use mynote_store::store::{DeleteReceipt, LocalStore, WriteReceipt};
use mynote_store::Tier2OpInput;
use std::collections::BTreeSet;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

fn run_async<F, T>(fut: F) -> Result<T, CoreError>
where
    F: std::future::Future<Output = Result<T, CoreError>>,
{
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| CoreError::new(ErrorCode::IntegrityError, format!("tokio runtime: {e}"), "Retry"))?;
    rt.block_on(fut)
}

pub(crate) fn try_daemon_apply(
    data_dir: &Path,
    meta: ApplyMeta,
    request: ApplyRequest,
    quiet: bool,
) -> Result<Option<LocalIpcResponse>, CoreError> {
    let resp = try_send_ipc(
        data_dir,
        &LocalIpcRequest::Apply { meta, request },
        Duration::from_secs(10),
    )?;
    let Some(r) = resp else {
        return Ok(None);
    };
    if !quiet {
        if let Some(ver) = &r.version {
            if ver != env!("CARGO_PKG_VERSION") {
                eprintln!(
                    "warning: running mynote daemon version ({ver}) differs from CLI ({}); restart daemon",
                    env!("CARGO_PKG_VERSION")
                );
            }
        }
    }
    if !r.ok {
        return Err(r.into_core_error());
    }
    Ok(Some(r))
}

/// Entrypoint accepting arbitrary argv (makes in-process testing ergonomic).
pub fn run_from<I, T>(args: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let raw_args: Vec<std::ffi::OsString> = args.into_iter().map(Into::into).collect();
    let wants_json = raw_args.iter().any(|a| a == "--json" || a == "--jsonl");
    let wants_quiet = raw_args.iter().any(|a| a == "--quiet" || a == "-q");
    let started = Instant::now();

    let cli = match Cli::try_parse_from(&raw_args) {
        Ok(parsed) => parsed,
        Err(err) => {
            use clap::error::ErrorKind;
            match err.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
                    let _ = err.print();
                    return 0;
                }
                _ => {
                    if wants_json {
                        let ce = CoreError::new(
                            ErrorCode::InvalidArgument,
                            err.to_string().trim().to_string(),
                            "Run 'mynote --help' or 'mynote <cmd> --help' for valid usage",
                        );
                        return emit_error(&ce, OutputMode::Json, empty_meta(started), wants_quiet);
                    } else {
                        let _ = err.print();
                        return ErrorCode::InvalidArgument.exit_code();
                    }
                }
            }
        }
    };

    let mode = if cli.json {
        OutputMode::Json
    } else if cli.jsonl {
        OutputMode::Jsonl
    } else {
        OutputMode::Human
    };

    execute(cli, mode, started)
}

pub(crate) fn empty_meta(started: Instant) -> CliMeta {
    CliMeta {
        local_op_count_pending: 0,
        sync_state: "unconfigured".to_string(),
        redacted_locked_count: 0,
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

pub(crate) fn store_meta(store: &LocalStore, started: Instant, redacted_override: Option<usize>) -> CliMeta {
    CliMeta {
        local_op_count_pending: store.pending_op_count(),
        sync_state: store.sync_state_label().to_string(),
        redacted_locked_count: redacted_override.unwrap_or_else(|| store.redacted_locked_count()),
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

pub fn resolve_data_dir(cli_override: Option<PathBuf>) -> PathBuf {
    mynote_ipc_client::resolve_data_dir(cli_override)
}

pub(crate) fn is_exec_plugin_subproc() -> bool {
    std::env::var(crate::exec_host::ENV_EXEC_PLUGIN_ID)
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
}

fn resolve_actor(cli_override: Option<String>) -> String {
    // When spawned inside a Level 1 `exec` plugin subprocess, ALWAYS stamp `actor = "plugin:<id>"`
    // regardless of any `--actor` CLI flag passed by the child script (`SEC-10`).
    if let Ok(exec_pid) = std::env::var(crate::exec_host::ENV_EXEC_PLUGIN_ID) {
        let trimmed = exec_pid.trim();
        if !trimmed.is_empty() {
            if let Ok(pid) = mynote_core::plugin::PluginId::parse(trimmed) {
                return pid.actor_tag();
            }
            return format!("plugin:{trimmed}");
        }
    }
    if let Some(a) = cli_override {
        return a;
    }
    if let Ok(env_a) = std::env::var("MYNOTE_ACTOR") {
        if !env_a.trim().is_empty() {
            return env_a;
        }
    }
    "human".to_string()
}

fn resolve_mcp_actor(cli_override: Option<&str>) -> String {
    if let Some(a) = cli_override {
        if !a.trim().is_empty() {
            return a.to_string();
        }
    }
    if let Ok(env_a) = std::env::var("MYNOTE_ACTOR") {
        if !env_a.trim().is_empty() {
            return env_a;
        }
    }
    "agent:mcp".to_string()
}

fn enforce_cli_exec_plugin_guard(cmd: &Commands) -> Result<(), CoreError> {
    let Ok(raw_pid) = std::env::var(crate::exec_host::ENV_EXEC_PLUGIN_ID) else {
        return Ok(());
    };
    let trimmed = raw_pid.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let pid = mynote_core::plugin::PluginId::parse(trimmed)?;
    let scopes_raw = std::env::var(crate::exec_host::ENV_EXEC_SCOPES).unwrap_or_default();
    let scopes = crate::exec_host::parse_scopes_env(&scopes_raw);

    use crate::cli::ClipCommand;
    use mynote_core::plugin::ExecScope;

    match cmd {
        Commands::Help { .. } | Commands::Version => Ok(()),
        Commands::Vault { .. } => Err(CoreError::new(
            ErrorCode::BlockLocked,
            format!("SEC-10 guard: exec plugin '{pid}' cannot invoke Vault commands"),
            "Exec plugins never access Tier 2 Vault keys or locked blocks",
        )),
        Commands::Add(_) => crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockInsert),
        Commands::Ls(_)
        | Commands::Search(_)
        | Commands::Buf {
            action: BufCommand::Ls,
        } => crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockRead),
        Commands::Block { action } => match action {
            BlockCommand::Get { .. } | BlockCommand::History { .. } => {
                crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockRead)
            }
            BlockCommand::Update { .. }
            | BlockCommand::Append { .. }
            | BlockCommand::Move { .. }
            | BlockCommand::Resolve { .. }
            | BlockCommand::Revert { .. }
            | BlockCommand::Delete { .. } => {
                crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockRead)?;
                crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockWrite)
            }
        },
        Commands::Format(args) => {
            if args.id.is_some() {
                crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockRead)?;
                crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockWrite)
            } else {
                Ok(())
            }
        }
        Commands::Clip { action } => match action {
            #[cfg(target_os = "linux")]
            ClipCommand::ServeWayland => Ok(()),
            #[cfg(target_os = "linux")]
            ClipCommand::WatchWayland | ClipCommand::WaylandOp { .. } => Err(CoreError::new(
                ErrorCode::PluginExecutionFailed,
                format!("exec plugin '{pid}' cannot invoke internal Wayland clipboard helpers"),
                "Only the desktop host may invoke internal clipboard helpers",
            )),
            ClipCommand::Pull { .. } | ClipCommand::History { .. } | ClipCommand::Stats => {
                crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::ClipRead)
            }
            ClipCommand::Push { .. }
            | ClipCommand::Prune { .. }
            | ClipCommand::Clear { .. }
            | ClipCommand::Undo => crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::ClipWrite),
            ClipCommand::Promote { .. } => {
                crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::ClipRead)?;
                crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockInsert)
            }
            ClipCommand::RotateKey { .. } | ClipCommand::Watch { .. } => Err(CoreError::new(
                ErrorCode::PluginExecutionFailed,
                format!("exec plugin '{pid}' cannot rotate ClipKey or reconfigure clipboard watch"),
                "Only human operators may rotate keys or change watch settings",
            )),
        },
        Commands::Trash {
            action: TrashCommand::Ls,
        } => crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockRead),
        Commands::Trash {
            action: TrashCommand::Restore { .. },
        } => crate::exec_host::enforce_exec_scope(&pid, &scopes, ExecScope::BlockWrite),
        Commands::Trash { .. } => Ok(()),
        other => Err(CoreError::new(
            ErrorCode::PluginExecutionFailed,
            format!("exec plugin '{pid}' is not permitted to invoke CLI command '{other:?}'"),
            "Return declarative PluginResult JSON on stdout instead of invoking privileged CLI subcommands",
        )),
    }
}

fn is_interactive_tty(non_interactive: bool) -> bool {
    !non_interactive && io::stdin().is_terminal() && io::stdout().is_terminal()
}

fn require_tty(non_interactive: bool, op_name: &str) -> Result<(), CoreError> {
    if !is_interactive_tty(non_interactive) {
        return Err(CoreError::new(
            ErrorCode::InteractionRequired,
            format!("'{op_name}' requires an interactive TTY confirmation"),
            "Run this command directly in an interactive terminal without --non-interactive",
        ));
    }
    Ok(())
}

fn ui_confirmation_error(action: &str) -> CoreError {
    CoreError::new(
        ErrorCode::UiConfirmationRequired,
        format!("'mynote trash {action}' can only be confirmed inside the desktop UI"),
        "Open the desktop UI ('mynote open') and confirm there",
    )
}

fn read_text_arg_or_stdin(arg: Option<String>) -> Result<(String, bool), CoreError> {
    if let Some(t) = arg {
        return Ok((t, false));
    }
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("failed to read UTF-8 content from stdin: {e}"),
            "Provide UTF-8 text as an argument or pipe it on stdin",
        )
    })?;
    Ok((buf, true))
}

fn rand_bytes_cli<const N: usize>() -> Result<[u8; N], CoreError> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("OS CSPRNG error: {e}"),
            "Check system entropy",
        )
    })?;
    Ok(b)
}

pub(crate) fn now_ms_cli() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1)
        .max(1)
}

pub(crate) fn load_active_credentials_or_err(
    store: &LocalStore,
    offline_msg: &str,
    offline_hint: &str,
) -> Result<mynote_store::DeviceCredentials, CoreError> {
    if store.is_device_revoked() {
        return Err(CoreError::new(
            ErrorCode::DeviceRevoked,
            "this device token has been revoked",
            "Local notes remain intact; re-pair or bootstrap a new device token to resume sync",
        ));
    }
    match store.load_credentials()? {
        Some(c) => Ok(c),
        None => Err(CoreError::new(ErrorCode::SyncOffline, offline_msg, offline_hint)),
    }
}

pub(crate) fn on_relay_err(store: &LocalStore, err: CoreError) -> CoreError {
    if err.code() == ErrorCode::DeviceRevoked {
        let _ = store.mark_device_revoked(now_ms_cli() as i64);
        let _ = try_send_ipc(
            store.data_dir(),
            &LocalIpcRequest::Poke { fast_flush: false },
            Duration::from_secs(2),
        );
    } else if err.code() == ErrorCode::ClientUpgradeRequired {
        let (min_v, lat_v) = crate::sync_client::extract_upgrade_versions_from_error(&err, None);
        let _ = store.record_remote_version_hints(min_v.as_deref(), lat_v.as_deref());
        let _ = store.mark_upgrade_required(min_v.as_deref());
        let _ = try_send_ipc(
            store.data_dir(),
            &LocalIpcRequest::Poke { fast_flush: false },
            Duration::from_secs(2),
        );
    }
    err
}

/// Compute the echo-suppressed Windows console input mode (`(mode | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT) & !ENABLE_ECHO_INPUT`).
pub const fn suppress_console_echo_mode(orig_mode: u32) -> u32 {
    const LINE_INPUT: u32 = 2;
    const PROCESSED_INPUT: u32 = 1;
    const ECHO_INPUT: u32 = 4;
    (orig_mode | LINE_INPUT | PROCESSED_INPUT) & !ECHO_INPUT
}

/// Read a secret passphrase interactively from `/dev/tty` on Unix or `CONIN$` on Windows,
/// with terminal echo suppressed and guaranteed restoration on drop (`docs/interface-contracts.md`,
/// `docs/threat-model.md`, H15).
pub(crate) fn read_tty_secret(prompt: &str) -> Result<Zeroizing<String>, CoreError> {
    #[cfg(unix)]
    {
        use std::io::BufRead;
        struct EchoRestore(Option<std::fs::File>);
        impl Drop for EchoRestore {
            fn drop(&mut self) {
                if let Some(f) = self.0.as_ref().and_then(|f| f.try_clone().ok()) {
                    let _ = std::process::Command::new("stty")
                        .arg("echo")
                        .stdin(std::process::Stdio::from(f))
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                } else {
                    let _ = std::process::Command::new("stty")
                        .arg("echo")
                        .stdin(std::process::Stdio::inherit())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                }
            }
        }

        let disable_echo = |stdin_cfg: std::process::Stdio| -> Result<(), CoreError> {
            let status = std::process::Command::new("stty")
                .arg("-echo")
                .stdin(stdin_cfg)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map_err(|e| {
                    CoreError::new(
                        ErrorCode::InteractionRequired,
                        format!("failed to invoke stty -echo: {e}"),
                        "Run inside a real POSIX terminal where terminal echo can be disabled",
                    )
                })?;
            if !status.success() {
                return Err(CoreError::new(
                    ErrorCode::InteractionRequired,
                    "refusing to read secret because terminal echo could not be suppressed",
                    "Run inside a real interactive TTY",
                ));
            }
            Ok(())
        };

        if let Ok(tty) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
        {
            let clone_for_stty = tty.try_clone().map_err(|e| {
                CoreError::new(
                    ErrorCode::InteractionRequired,
                    format!("tty clone: {e}"),
                    "Retry in TTY",
                )
            })?;
            let restore_handle = tty.try_clone().ok();
            disable_echo(std::process::Stdio::from(clone_for_stty))?;
            let _guard = EchoRestore(restore_handle);
            let mut writer = tty.try_clone().map_err(|e| {
                CoreError::new(
                    ErrorCode::InteractionRequired,
                    format!("tty clone: {e}"),
                    "Retry in TTY",
                )
            })?;
            let _ = write!(writer, "{prompt}");
            let _ = writer.flush();
            let mut reader = io::BufReader::new(tty);
            let mut line = Zeroizing::new(String::new());
            reader.read_line(&mut line).map_err(|e| {
                CoreError::new(
                    ErrorCode::InteractionRequired,
                    format!("failed reading secret from /dev/tty: {e}"),
                    "Retry in an interactive terminal",
                )
            })?;
            let _ = writeln!(writer);
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]).to_string();
            return Ok(Zeroizing::new(trimmed));
        }
        // Fallback when running under an isolated PTY without controlling `/dev/tty`
        disable_echo(std::process::Stdio::inherit())?;
        let _guard = EchoRestore(None);
        let mut stderr = io::stderr().lock();
        let _ = write!(stderr, "{prompt}");
        let _ = stderr.flush();
        let mut line = Zeroizing::new(String::new());
        io::stdin().read_line(&mut line).map_err(|e| {
            CoreError::new(
                ErrorCode::InteractionRequired,
                format!("failed reading interactive secret: {e}"),
                "Retry in an interactive terminal",
            )
        })?;
        let _ = writeln!(stderr);
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]).to_string();
        Ok(Zeroizing::new(trimmed))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use std::ptr;
        use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, ReadConsoleW, SetConsoleMode, WriteConsoleW, ENABLE_ECHO_INPUT,
            ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
        };

        struct ConsoleModeRestore {
            handle: HANDLE,
            orig_mode: u32,
        }

        impl Drop for ConsoleModeRestore {
            fn drop(&mut self) {
                unsafe {
                    let _ = SetConsoleMode(self.handle, self.orig_mode);
                }
            }
        }

        let conin_name: Vec<u16> = "CONIN$".encode_utf16().chain(core::iter::once(0)).collect();
        let raw_in = unsafe {
            CreateFileW(
                conin_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        if raw_in.is_null() || raw_in == INVALID_HANDLE_VALUE {
            return Err(CoreError::new(
                ErrorCode::InteractionRequired,
                format!(
                    "cannot open Windows console input CONIN$: {}",
                    io::Error::last_os_error()
                ),
                "Run inside an interactive Windows Terminal / PowerShell / Console session",
            ));
        }
        // `conin` MUST be bound BEFORE `_mode_guard` so `_mode_guard::drop` restores console mode BEFORE closing `conin`.
        let conin = unsafe { OwnedHandle::from_raw_handle(raw_in) };
        let in_handle = conin.as_raw_handle() as HANDLE;

        let mut orig_mode = 0u32;
        if unsafe { GetConsoleMode(in_handle, &mut orig_mode) } == 0 {
            return Err(CoreError::new(
                ErrorCode::InteractionRequired,
                "CONIN$ does not support GetConsoleMode",
                "Run inside an interactive Windows console session",
            ));
        }

        let no_echo = (orig_mode | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT) & !ENABLE_ECHO_INPUT;
        debug_assert_eq!(no_echo, suppress_console_echo_mode(orig_mode));
        if unsafe { SetConsoleMode(in_handle, no_echo) } == 0 {
            return Err(CoreError::new(
                ErrorCode::InteractionRequired,
                "refusing to read secret because SetConsoleMode could not disable ENABLE_ECHO_INPUT",
                "Run inside an interactive Windows console session",
            ));
        }
        let _mode_guard = ConsoleModeRestore {
            handle: in_handle,
            orig_mode,
        };

        let conout_name: Vec<u16> = "CONOUT$".encode_utf16().chain(core::iter::once(0)).collect();
        let raw_out = unsafe {
            CreateFileW(
                conout_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        let conout = if !raw_out.is_null() && raw_out != INVALID_HANDLE_VALUE {
            Some(unsafe { OwnedHandle::from_raw_handle(raw_out) })
        } else {
            None
        };

        if let Some(ref out_h) = conout {
            let prompt_w: Vec<u16> = prompt.encode_utf16().collect();
            let mut written = 0u32;
            let _ = unsafe {
                WriteConsoleW(
                    out_h.as_raw_handle() as HANDLE,
                    prompt_w.as_ptr(),
                    prompt_w.len() as u32,
                    &mut written,
                    ptr::null(),
                )
            };
        } else {
            let mut stderr = io::stderr().lock();
            let _ = write!(stderr, "{prompt}");
            let _ = stderr.flush();
        }

        let mut accum = Zeroizing::new(Vec::<u16>::with_capacity(128));
        let mut chunk = Zeroizing::new(vec![0u16; 256]);
        loop {
            let mut chars_read = 0u32;
            let ok = unsafe {
                ReadConsoleW(
                    in_handle,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut chars_read,
                    ptr::null(),
                )
            };
            if ok == 0 {
                return Err(CoreError::new(
                    ErrorCode::InteractionRequired,
                    format!("ReadConsoleW(CONIN$) failed: {}", io::Error::last_os_error()),
                    "Retry in an interactive Windows console",
                ));
            }
            if chars_read == 0 {
                break;
            }
            let slice = &chunk[..chars_read as usize];
            if let Some(nl_pos) = slice.iter().position(|&c| c == b'\n' as u16 || c == b'\r' as u16) {
                accum.extend_from_slice(&slice[..nl_pos]);
                break;
            }
            accum.extend_from_slice(slice);
        }

        if let Some(ref out_h) = conout {
            let crlf: [u16; 2] = [b'\r' as u16, b'\n' as u16];
            let mut written = 0u32;
            let _ = unsafe {
                WriteConsoleW(
                    out_h.as_raw_handle() as HANDLE,
                    crlf.as_ptr(),
                    crlf.len() as u32,
                    &mut written,
                    ptr::null(),
                )
            };
        } else {
            let mut stderr = io::stderr().lock();
            let _ = writeln!(stderr);
        }

        let mut decoded = Zeroizing::new(String::from_utf16_lossy(&accum));
        while decoded.ends_with('\r') || decoded.ends_with('\n') {
            decoded.pop();
        }
        Ok(decoded)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = prompt;
        Err(CoreError::new(
            ErrorCode::InteractionRequired,
            "interactive terminal passphrase input is unsupported on this platform",
            "Run on macOS, Linux, or Windows",
        ))
    }
}

fn execute(cli: Cli, mode: OutputMode, started: Instant) -> i32 {
    let quiet = cli.quiet;
    let non_interactive = cli.non_interactive;
    let data_dir = resolve_data_dir(cli.data_dir);
    let explicit_actor = cli.actor.clone();
    let actor = resolve_actor(cli.actor);

    if let Err(scope_err) = enforce_cli_exec_plugin_guard(&cli.command) {
        return emit_error(&scope_err, mode, empty_meta(started), quiet);
    }

    // Handle commands that MUST NOT open or mutate the database first
    match &cli.command {
        Commands::Help { topic } => {
            return handle_help(topic.as_deref(), mode, started, quiet);
        }
        Commands::Version => {
            return handle_version(&data_dir, mode, started);
        }
        Commands::Trash {
            action: TrashCommand::Empty,
        } => {
            return emit_error(&ui_confirmation_error("empty"), mode, empty_meta(started), quiet);
        }
        Commands::Trash {
            action: TrashCommand::Expedite { .. },
        } => {
            return emit_error(
                &ui_confirmation_error("expedite"),
                mode,
                empty_meta(started),
                quiet,
            );
        }
        Commands::Trash {
            action: TrashCommand::Confirm { .. },
        } => {
            return emit_error(
                &ui_confirmation_error("confirm"),
                mode,
                empty_meta(started),
                quiet,
            );
        }
        Commands::Format(args) if args.id.is_none() => {
            return handle_format_stdin(args, &data_dir, mode, started, quiet);
        }
        Commands::Restore(args) => {
            return handle_restore(args, non_interactive, mode, started, quiet);
        }
        Commands::Vault { action } => {
            return handle_vault(&data_dir, action, &actor, non_interactive, mode, started, quiet);
        }
        Commands::Daemon(args) => {
            return handle_daemon(args, data_dir, mode, started, quiet);
        }
        Commands::Mcp => {
            let mcp_actor = resolve_mcp_actor(explicit_actor.as_deref());
            return crate::mcp::run_mcp_stdio(&data_dir, &mcp_actor);
        }
        Commands::Open(args) => {
            return handle_open(args, &data_dir, mode, started, quiet);
        }
        Commands::Watch(args) => {
            return handle_watch(args, &data_dir, mode, started, quiet);
        }
        Commands::Ext { action } => {
            return runner_ext::handle_ext(&data_dir, action, non_interactive, mode, started, quiet);
        }
        Commands::Device {
            action: DeviceCommand::Claim,
        } => {
            return handle_device_claim(&data_dir, non_interactive, mode, started, quiet);
        }
        #[cfg(target_os = "linux")]
        Commands::Clip {
            action: crate::cli::ClipCommand::ServeWayland,
        } => {
            return match crate::clipboard::run_serve_wayland_helper() {
                Ok(()) => 0,
                Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
            };
        }
        #[cfg(target_os = "linux")]
        Commands::Clip {
            action: crate::cli::ClipCommand::WatchWayland,
        } => {
            return match crate::clip_watch::run_watch_wayland_helper() {
                Ok(()) => 0,
                Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
            };
        }
        #[cfg(target_os = "linux")]
        Commands::Clip {
            action: crate::cli::ClipCommand::WaylandOp { op },
        } => {
            return match crate::clipboard::run_wayland_op_helper(op) {
                Ok(()) => 0,
                Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
            };
        }
        Commands::Device {
            action: DeviceCommand::Bootstrap { url, revoke_existing },
        } => {
            return handle_device_bootstrap(
                &data_dir,
                url,
                *revoke_existing,
                non_interactive,
                mode,
                started,
                quiet,
            );
        }
        Commands::Space {
            action:
                SpaceCommand::Recover {
                    space,
                    name,
                    revoke_existing,
                },
        } => {
            return handle_space_recover(
                &data_dir,
                space,
                name.as_deref(),
                *revoke_existing,
                non_interactive,
                mode,
                started,
                quiet,
            );
        }
        _ => {}
    }

    let mut store = match LocalStore::open(&data_dir) {
        Ok(s) => s,
        Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
    };

    if let Some(words) = &store.initial_recovery_words {
        if !quiet && mode == OutputMode::Human {
            let mut err_out = io::stderr().lock();
            let _ = writeln!(
                err_out,
                "Initialized new vault at {}. Record your 24-word recovery bundle safely:\n  {words}",
                data_dir.display()
            );
        }
    }

    let res = match cli.command {
        Commands::Add(args) => handle_add(&mut store, args, &actor, mode, started, quiet),
        Commands::Ls(args) => handle_ls(&store, args, mode, started),
        Commands::Search(args) => handle_search(&store, args, mode, started),
        Commands::Block { action } => {
            handle_block(&mut store, action, &actor, non_interactive, mode, started, quiet)
        }
        Commands::Buf { action } => handle_buf(&mut store, action, &actor, mode, started, quiet),
        Commands::Trash { action } => handle_trash(&mut store, action, &actor, mode, started, quiet),
        Commands::Format(args) => handle_format_block(&mut store, args, &actor, mode, started, quiet),
        Commands::Import { source } => handle_import(&mut store, source, &actor, mode, started, quiet),
        Commands::Sync { action } => handle_sync(&mut store, action, mode, started),
        Commands::Device { action } => handle_device(&mut store, action, non_interactive, mode, started),
        Commands::Space { action } => handle_space(&mut store, action, non_interactive, mode, started, quiet),
        Commands::Keyring { action } => handle_keyring(&mut store, action, non_interactive, mode, started),
        Commands::Recovery { action } => handle_recovery(&store, action, non_interactive, mode, started),
        Commands::Clip { action } => {
            runner_clip::handle_clip(&mut store, action, &actor, non_interactive, mode, started, quiet)
        }
        Commands::Help { .. }
        | Commands::Version
        | Commands::Restore(_)
        | Commands::Vault { .. }
        | Commands::Daemon(_)
        | Commands::Mcp
        | Commands::Open(_)
        | Commands::Watch(_)
        | Commands::Ext { .. } => {
            unreachable!("handled prior to opening store")
        }
    };

    match res {
        Ok(code) => code,
        Err(err) => emit_error(&err, mode, store_meta(&store, started, None), quiet),
    }
}

fn handle_daemon(
    args: &DaemonArgs,
    data_dir: PathBuf,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            let err = CoreError::new(ErrorCode::IntegrityError, format!("tokio runtime: {e}"), "Retry");
            return emit_error(&err, mode, empty_meta(started), quiet);
        }
    };
    let cfg = DaemonConfig {
        data_dir,
        port: args.port,
        enable_cloud_sync: !args.no_cloud_sync,
    };
    match rt.block_on(run_daemon_foreground(cfg)) {
        Ok(()) => 0,
        Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
    }
}

pub fn platform_upgrade_command(platform: &str) -> &'static str {
    match platform {
        "windows" => {
            r#"powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\upgrade.ps1""#
        }
        _ => "curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh",
    }
}

fn handle_version(data_dir: &Path, mode: OutputMode, started: Instant) -> i32 {
    let version = env!("CARGO_PKG_VERSION");
    let platform = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let ro = LocalStore::read_version_hints_if_initialized(data_dir, version);
    let daemon_version = try_send_ipc(data_dir, &LocalIpcRequest::Ping, Duration::from_secs(2))
        .ok()
        .flatten()
        .and_then(|r| r.version);
    let daemon_version_mismatch = daemon_version.as_deref().is_some_and(|dv| dv != version);
    let min_client_version = ro
        .remote_min_version
        .clone()
        .or_else(|| ro.upgrade_required_min_version.clone());
    let latest_client_version = ro.remote_latest_version.clone();
    let upgrade_required = ro.upgrade_required_min_version.is_some();
    let update_available = upgrade_required
        || latest_client_version
            .as_deref()
            .is_some_and(|lat| mynote_core::semver_cmp(lat, version) == Some(std::cmp::Ordering::Greater));
    let upgrade_command = platform_upgrade_command(platform);

    let meta = CliMeta {
        local_op_count_pending: ro.pending_ops,
        sync_state: ro.sync_state,
        redacted_locked_count: ro.redacted_locked_count,
        duration_ms: started.elapsed().as_millis() as u64,
    };

    match mode {
        OutputMode::Json | OutputMode::Jsonl => {
            emit_json(
                serde_json::json!({
                    "version": version,
                    "platform": platform,
                    "arch": arch,
                    "daemon_version": daemon_version,
                    "daemon_version_mismatch": daemon_version_mismatch,
                    "latest_client_version": latest_client_version,
                    "min_client_version": min_client_version,
                    "update_available": update_available,
                    "upgrade_required": upgrade_required,
                    "upgrade_command": upgrade_command,
                }),
                meta,
            );
        }
        OutputMode::Human => {
            println!("mynote {version} ({platform}/{arch})");
            match &daemon_version {
                Some(dv) if daemon_version_mismatch => {
                    println!("daemon: {dv} (version mismatch; restart daemon)");
                }
                Some(dv) => println!("daemon: {dv}"),
                None => println!("daemon: not running"),
            }
            if let Some(ref latest) = latest_client_version {
                println!("latest_client_version: {latest} (update_available={update_available})");
            }
            if let Some(ref min_v) = min_client_version {
                println!("min_client_version: {min_v} (upgrade_required={upgrade_required})");
            }
            if upgrade_required || update_available || daemon_version_mismatch {
                println!("upgrade: {upgrade_command}");
            }
        }
    }
    0
}

/// Locate an installed `mynote-desktop` native binary:
/// 1. Explicit `MYNOTE_DESKTOP_BIN` override (when set and non-empty);
/// 2. Sibling binary beside the currently running `mynote` executable;
/// 3. Executable on `PATH`;
/// 4. On macOS, `/Applications/MyNote.app` or `~/Applications/MyNote.app`.
pub fn resolve_desktop_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_DESKTOP_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            return p.is_file().then_some(p);
        }
    }
    let bin_name = if cfg!(windows) {
        "mynote-desktop.exe"
    } else {
        "mynote-desktop"
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let system_app = PathBuf::from("/Applications/MyNote.app/Contents/MacOS/MyNote");
        if system_app.is_file() {
            return Some(system_app);
        }
        if let Some(home) = std::env::var_os("HOME") {
            let user_app = PathBuf::from(home).join("Applications/MyNote.app/Contents/MacOS/MyNote");
            if user_app.is_file() {
                return Some(user_app);
            }
        }
    }
    None
}

fn spawn_desktop_client(desktop_bin: &Path, data_dir: &Path) -> Result<(), CoreError> {
    let mut cmd = std::process::Command::new(desktop_bin);
    cmd.arg("--daemon-dir")
        .arg(data_dir)
        .arg("--activate")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cmd.spawn().map(|_| ()).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "failed launching native desktop binary '{}': {e}",
                desktop_bin.display()
            ),
            "Retry with 'mynote open --web' or verify mynote-desktop installation",
        )
    })
}

fn handle_open(
    args: &crate::cli::OpenArgs,
    data_dir: &Path,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    let force_web = args.web
        || std::env::var("MYNOTE_OPEN_WEB")
            .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"))
            .unwrap_or(false);

    match try_send_ipc(data_dir, &LocalIpcRequest::OpenTicket, Duration::from_secs(3)) {
        Ok(Some(resp)) if resp.ok => {
            let url = resp.url.unwrap_or_default();
            let port = resp.port.unwrap_or(19876);
            let desktop_bin = if force_web { None } else { resolve_desktop_binary() };
            let launch_mode = if desktop_bin.is_some() {
                "desktop"
            } else if force_web {
                "web"
            } else {
                "web_fallback"
            };

            let no_browser = std::env::var("MYNOTE_NO_BROWSER").is_ok();
            if mode == OutputMode::Human && !no_browser {
                if let Some(bin) = &desktop_bin {
                    if let Err(err) = spawn_desktop_client(bin, data_dir) {
                        return emit_error(&err, mode, empty_meta(started), quiet);
                    }
                } else {
                    let _ = open_local_browser_url(&url);
                }
            }

            match mode {
                OutputMode::Json | OutputMode::Jsonl => emit_json(
                    serde_json::json!({
                        "status": "opened",
                        "mode": launch_mode,
                        "desktop_bin": desktop_bin.as_ref().map(|p| p.display().to_string()),
                        "url": url,
                        "port": port,
                    }),
                    empty_meta(started),
                ),
                OutputMode::Human => {
                    if no_browser {
                        println!("{url}");
                    } else if let Some(bin) = &desktop_bin {
                        println!("mynote-desktop ({})", bin.display());
                    } else {
                        println!("{url}");
                    }
                }
            }
            0
        }
        Ok(Some(resp)) => emit_error(&resp.into_core_error(), mode, empty_meta(started), quiet),
        Ok(None) => {
            let err = CoreError::new(
                ErrorCode::SyncOffline,
                "mynote daemon is not running",
                "Start the local daemon via 'mynote daemon' before running 'mynote open'",
            );
            emit_error(&err, mode, empty_meta(started), quiet)
        }
        Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
    }
}

fn handle_watch(args: &WatchArgs, data_dir: &Path, mode: OutputMode, started: Instant, quiet: bool) -> i32 {
    if mode != OutputMode::Jsonl {
        let err = CoreError::new(
            ErrorCode::InvalidArgument,
            "'mynote watch' streams continuous NDJSON events and requires --jsonl",
            "Run 'mynote watch --jsonl' (optionally with --buf <name_or_id>, --clip, --max-events <n>)",
        );
        return emit_error(&err, mode, empty_meta(started), quiet);
    }
    if args.max_events == Some(0) {
        let err = CoreError::new(
            ErrorCode::InvalidArgument,
            "--max-events must be at least 1",
            "Pass --max-events <n> (n >= 1) or omit --max-events to stream until interrupted",
        );
        return emit_error(&err, mode, empty_meta(started), quiet);
    }

    let filters = SubscribeFilters {
        buffer_id: args.buf.clone(),
        include_clip: args.clip,
    };
    let mut emitted = 0usize;
    let res = subscribe_ipc(data_dir, &filters, |ev| {
        let Ok(line) = serde_json::to_string(&ev) else {
            return SubscribeControl::Continue;
        };
        let mut out = io::stdout().lock();
        if writeln!(out, "{line}").is_err() || out.flush().is_err() {
            return SubscribeControl::Stop;
        }
        emitted += 1;
        if args.max_events.is_some_and(|max| emitted >= max) {
            SubscribeControl::Stop
        } else {
            SubscribeControl::Continue
        }
    });

    match res {
        Ok(()) => 0,
        Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
    }
}

/// Validate a `mynote open` ticket URL (`http://localhost:<port>...`, `SEC-05`) and encode it as
/// NUL-terminated UTF-16LE for Win32 `ShellExecuteW`. Rejects non-localhost hosts, non-`http`
/// schemes (`file:`, `cmd:`, UNC paths), NULs, and control characters so query parameters (`&`)
/// are passed literally to the registered HTTP handler without shell expansion.
pub fn validate_local_open_url(url: &str) -> Result<Vec<u16>, CoreError> {
    if url.is_empty() || url.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "refusing empty or control-character URL for browser launch",
            "Inspect local daemon open_ticket response",
        ));
    }
    let parsed = url::Url::parse(url).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid local UI URL '{url}': {e}"),
            "Expected http://localhost:<port>/...",
        )
    })?;
    if parsed.scheme() != "http" || parsed.host_str() != Some("localhost") || parsed.port().is_none() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("refusing non-localhost UI URL '{url}'"),
            "mynote open only launches http://localhost:<port>",
        ));
    }
    Ok(url.encode_utf16().chain(std::iter::once(0)).collect())
}

#[cfg(target_os = "windows")]
pub fn open_browser_win32(url: &str) -> Result<(), CoreError> {
    let url_utf16 = validate_local_open_url(url)?;
    let verb_open: [u16; 5] = [b'o' as u16, b'p' as u16, b'e' as u16, b'n' as u16, 0];
    let ret = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            verb_open.as_ptr(),
            url_utf16.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    if (ret as isize) <= 32 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!(
                "ShellExecuteW failed to launch default browser (code={})",
                ret as isize
            ),
            "Open the printed http://localhost:<port> URL manually in your browser",
        ));
    }
    Ok(())
}

fn open_local_browser_url(url: &str) -> Result<(), CoreError> {
    let _ = validate_local_open_url(url)?;
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        open_browser_win32(url)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        Ok(())
    }
}

fn handle_device_bootstrap(
    data_dir: &Path,
    url: &str,
    revoke_existing: bool,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    if let Err(err) = require_tty(non_interactive, "device bootstrap") {
        return emit_error(&err, mode, empty_meta(started), quiet);
    }
    let token = match std::env::var("MYNOTE_BOOTSTRAP_TOKEN") {
        Ok(v) if !v.trim().is_empty() => Zeroizing::new(v),
        _ => match read_tty_secret("Enter Cloudflare BOOTSTRAP_TOKEN: ") {
            Ok(t) => t,
            Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
        },
    };
    if token.trim().is_empty() {
        let err = CoreError::new(
            ErrorCode::InvalidArgument,
            "BOOTSTRAP_TOKEN cannot be empty",
            "Provide the secret set via 'wrangler secret put BOOTSTRAP_TOKEN'",
        );
        return emit_error(&err, mode, empty_meta(started), quiet);
    }
    let dev_name = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "desktop".to_string());

    let db_exists = data_dir.join("mynote.db").exists();
    if db_exists {
        let mut store = match LocalStore::open(data_dir) {
            Ok(s) => s,
            Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
        };
        let receipt = match run_async(RelayClient::bootstrap_device(
            url,
            &token,
            &store,
            &dev_name,
            revoke_existing,
        )) {
            Ok(r) => r,
            Err(err) => return emit_error(&err, mode, store_meta(&store, started, None), quiet),
        };
        if let Ok(Some(creds)) = store.load_credentials() {
            if let Ok(client) = RelayClient::from_credentials(&creds) {
                let _ = run_async(client.run_sync_round(&mut store, false));
            }
        }
        let _ = try_send_ipc(
            store.data_dir(),
            &LocalIpcRequest::Poke { fast_flush: true },
            Duration::from_secs(2),
        );
        match mode {
            OutputMode::Json | OutputMode::Jsonl => {
                emit_json(&receipt, store_meta(&store, started, None));
            }
            OutputMode::Human => println!(
                "bootstrapped device {} (scope={}, epoch={}) -> {}",
                receipt.device_id, receipt.scope, receipt.epoch, receipt.sync_url
            ),
        }
        return 0;
    }

    // Empty data_dir: register with relay and probe GET /v1/keys BEFORE creating LocalStore
    // so Disaster Recovery Path #1 detects an existing remote keyring instead of minting a conflicting gen=1 keyring!
    let mut rnd = [0u8; 10];
    if let Err(e) = getrandom::fill(&mut rnd) {
        let err = CoreError::new(
            ErrorCode::IntegrityError,
            format!("OS CSPRNG error: {e}"),
            "Check system entropy",
        );
        return emit_error(&err, mode, empty_meta(started), quiet);
    }
    let preset_device_id = DeviceId::from_random_bytes(rnd);
    let (receipt, creds) = match run_async(RelayClient::bootstrap_register(
        url,
        &token,
        &preset_device_id,
        &dev_name,
        revoke_existing,
    )) {
        Ok(v) => v,
        Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
    };
    let client = match RelayClient::from_credentials(&creds) {
        Ok(c) => c,
        Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
    };
    let (_records, _marks, remote_keyring, _vh) = match run_async(client.fetch_remote_keys()) {
        Ok(k) => k,
        Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
    };

    let (store, recovery_required) = if let Some((kr_gen, kr_blob)) = remote_keyring {
        let s = match LocalStore::open_for_recovery_bootstrap(
            data_dir,
            preset_device_id,
            &creds.sync_url,
            &creds.device_token,
            &creds.scope,
            kr_gen,
            &kr_blob,
        ) {
            Ok(s) => s,
            Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
        };
        (s, true)
    } else {
        let mut s = match LocalStore::open_with_device_id(data_dir, Some(preset_device_id)) {
            Ok(s) => s,
            Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
        };
        if let Some(words) = &s.initial_recovery_words {
            if !quiet && mode == OutputMode::Human {
                let mut err_out = io::stderr().lock();
                let _ = writeln!(
                    err_out,
                    "Initialized new vault at {}. Record your 24-word recovery bundle safely:\n  {words}",
                    data_dir.display()
                );
            }
        }
        if let Err(err) = s.save_credentials(&creds) {
            return emit_error(&err, mode, store_meta(&s, started, None), quiet);
        }
        let _ = run_async(client.run_sync_round(&mut s, false));
        (s, false)
    };

    let _ = try_send_ipc(
        store.data_dir(),
        &LocalIpcRequest::Poke { fast_flush: true },
        Duration::from_secs(2),
    );
    match mode {
        OutputMode::Json | OutputMode::Jsonl => {
            emit_json(
                serde_json::json!({
                    "device_id": receipt.device_id,
                    "scope": receipt.scope,
                    "epoch": receipt.epoch,
                    "sync_url": receipt.sync_url,
                    "recovery_required": recovery_required,
                }),
                store_meta(&store, started, None),
            );
        }
        OutputMode::Human => {
            println!(
                "bootstrapped device {} (scope={}, epoch={}) -> {}",
                receipt.device_id, receipt.scope, receipt.epoch, receipt.sync_url
            );
            if recovery_required {
                println!(
                    "Existing cloud vault detected. Run 'mynote keyring unlock' with your 24-word recovery bundle to unseal SMKs and restore your notes."
                );
            }
        }
    }
    0
}

fn handle_device_claim(
    data_dir: &Path,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    if let Err(err) = require_tty(non_interactive, "device claim") {
        return emit_error(&err, mode, empty_meta(started), quiet);
    }
    let code = match read_tty_secret("Paste pairing/refresh code (mynote-pair:v1:...): ") {
        Ok(c) => c,
        Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
    };
    let receipt = match run_async(RelayClient::claim_pairing_code(&code, data_dir)) {
        Ok(r) => r,
        Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
    };
    let daemon_poked = matches!(
        try_send_ipc(
            data_dir,
            &LocalIpcRequest::Poke { fast_flush: true },
            Duration::from_secs(2),
        ),
        Ok(Some(ref r)) if r.ok
    );
    if daemon_poked {
        let _ = try_send_ipc(
            data_dir,
            &LocalIpcRequest::SyncNow { wait: true },
            Duration::from_secs(15),
        );
    } else if let Ok(mut store) = LocalStore::open(data_dir) {
        if let Ok(Some(creds)) = store.load_credentials() {
            if let Ok(client) = RelayClient::from_credentials(&creds) {
                let _ = run_async(client.run_sync_round(&mut store, creds.scope != "read-write"));
            }
        }
    }
    match mode {
        OutputMode::Json | OutputMode::Jsonl => emit_json(&receipt, empty_meta(started)),
        OutputMode::Human => println!(
            "claimed {} for device {} (scope={}, smk_generations={})",
            receipt.kind, receipt.device_id, receipt.scope, receipt.smk_generations
        ),
    }
    0
}

fn handle_help(topic: Option<&str>, mode: OutputMode, started: Instant, quiet: bool) -> i32 {
    let Some(t) = topic else {
        let mut cmd = build_cli();
        let _ = cmd.print_help();
        println!();
        return 0;
    };
    if let Some(doc) = render_topic(t) {
        if mode == OutputMode::Json {
            emit_json(
                serde_json::json!({ "topic": t, "content": doc }),
                empty_meta(started),
            );
        } else {
            print!("{doc}");
        }
        return 0;
    }
    let mut cmd = build_cli();
    if let Some(sub) = cmd.find_subcommand_mut(t) {
        let _ = sub.print_help();
        println!();
        return 0;
    }
    let err = CoreError::new(
        ErrorCode::InvalidArgument,
        format!("unknown help topic or command '{t}'"),
        "Available topics: agent, formatting, conflict, locking, upgrade (or any subcommand name)",
    );
    emit_error(&err, mode, empty_meta(started), quiet)
}

fn handle_add(
    store: &mut LocalStore,
    args: AddArgs,
    actor: &str,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<i32, CoreError> {
    let (raw_text, _) = read_text_arg_or_stdin(args.text)?;
    let mut effective_lang = args
        .lang
        .clone()
        .unwrap_or_else(|| mynote_store::store::sniff_language(&raw_text));
    let mut effective_actor = actor.to_string();
    let final_text = if args.format {
        let host = crate::wasm_host::WasmPluginHost::with_data_dir(store.data_dir().to_path_buf());
        let outcome = format_content_with_host(&raw_text, &effective_lang, None, &host)?;
        if let Some(pid) = outcome.plugin_id {
            effective_actor = pid.actor_tag();
        }
        if args.lang.is_none() {
            if let Some(nl) = outcome.new_lang.filter(|s| !s.trim().is_empty()) {
                effective_lang = nl;
            }
        }
        outcome.formatted
    } else {
        raw_text
    };

    let create_buf_if_missing = is_exec_plugin_subproc();

    if let Some(resp) = try_daemon_apply(
        store.data_dir(),
        ApplyMeta {
            actor: effective_actor.clone(),
            idempotency_key: args.idempotency_key.clone(),
            allow_empty: true,
            force: false,
        },
        ApplyRequest::AddBlock {
            buffer: args.buf.clone(),
            content: final_text.clone(),
            lang: Some(effective_lang.clone()),
            after_id: args.after.clone(),
            create_named_buffer_if_missing: create_buf_if_missing,
        },
        quiet,
    )? {
        if let Some(data) = resp.data {
            let receipt: WriteReceipt = serde_json::from_value(data).map_err(|e| {
                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode daemon receipt")
            })?;
            emit_write_receipt(&receipt, store, mode, started);
            if !quiet && mode == OutputMode::Human {
                if let Some(kind) = detect_secret_pattern(&final_text) {
                    let _ = writeln!(
                        io::stderr(),
                        "note: detected possible secret ({kind}); run 'mynote vault lock {}' to protect it in Tier 2 Vault",
                        receipt.block_id
                    );
                }
            }
            return Ok(0);
        }
    }

    let target_buf = if create_buf_if_missing {
        let is_replay = match args.idempotency_key.as_deref() {
            Some(ik) => store.has_idempotency_key(ik)?,
            None => false,
        };
        if is_replay {
            args.buf.clone()
        } else {
            let (buf_id, _) = store.resolve_or_create_plugin_buffer(&args.buf, &effective_actor)?;
            buf_id.to_string()
        }
    } else {
        args.buf.clone()
    };

    let receipt = store.add_block(
        &target_buf,
        &final_text,
        Some(&effective_lang),
        args.after.as_deref(),
        &effective_actor,
        args.idempotency_key.as_deref(),
    )?;

    emit_write_receipt(&receipt, store, mode, started);
    if !quiet && mode == OutputMode::Human {
        if let Some(kind) = detect_secret_pattern(&final_text) {
            let _ = writeln!(
                io::stderr(),
                "note: detected possible secret ({kind}); run 'mynote vault lock {}' to protect it in Tier 2 Vault",
                receipt.block_id
            );
        }
    }
    Ok(0)
}

fn handle_ls(store: &LocalStore, args: LsArgs, mode: OutputMode, started: Instant) -> Result<i32, CoreError> {
    let items = store.list_blocks(args.buf.as_deref(), args.limit)?;
    let redacted = items.iter().filter(|b| b.redacted).count();
    match mode {
        OutputMode::Json => emit_json(&items, store_meta(store, started, Some(redacted))),
        OutputMode::Jsonl => emit_jsonl(&items),
        OutputMode::Human => {
            if items.is_empty() {
                println!("(no active blocks)");
            } else {
                for item in &items {
                    let badge = if item.is_locked {
                        format!(
                            "[LOCKED{}]",
                            item.public_hint
                                .as_deref()
                                .map(|h| format!(" hint: {h}"))
                                .unwrap_or_default()
                        )
                    } else if item.has_conflict {
                        format!("[CONFLICT {} leaves]", item.head_op_ids.len())
                    } else {
                        String::new()
                    };
                    let preview = item.preview.as_deref().unwrap_or("<redacted>").replace('\n', " ");
                    println!(
                        "{}  {:10} {:10} {} {}",
                        item.id, item.buffer_name, item.lang, badge, preview
                    );
                }
            }
        }
    }
    Ok(0)
}

fn handle_search(
    store: &LocalStore,
    args: SearchArgs,
    mode: OutputMode,
    started: Instant,
) -> Result<i32, CoreError> {
    let items = store.search_blocks(&args.query, args.buf.as_deref(), args.limit)?;
    match mode {
        OutputMode::Json => emit_json(&items, store_meta(store, started, Some(0))),
        OutputMode::Jsonl => emit_jsonl(&items),
        OutputMode::Human => {
            if items.is_empty() {
                println!("(no matching unlocked blocks)");
            } else {
                for item in &items {
                    let preview = item.preview.as_deref().unwrap_or("").replace('\n', " ");
                    println!(
                        "{}  {:10} {:10} {}",
                        item.id, item.buffer_name, item.lang, preview
                    );
                }
            }
        }
    }
    Ok(0)
}

#[allow(clippy::too_many_arguments)]
fn handle_block(
    store: &mut LocalStore,
    action: BlockCommand,
    actor: &str,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<i32, CoreError> {
    match action {
        BlockCommand::Get {
            id,
            raw,
            max_chars,
            decrypt,
        } => {
            if decrypt {
                // `docs/interface-contracts.md`: --decrypt in non-TTY returns BLOCK_LOCKED (exit 5)
                if non_interactive || !io::stdin().is_terminal() {
                    return Err(CoreError::new(
                        ErrorCode::BlockLocked,
                        "cannot decrypt a locked block in non-TTY mode",
                        "Unlock interactively in a real terminal or desktop UI",
                    ));
                }
                let mut detail = store.get_block_for_daemon(&id)?;
                if detail.is_locked {
                    let vault = unlock_local_vault_interactive(store)?;
                    let blk_id = BlockId::parse(&detail.id)?;
                    let b64 = base64::engine::general_purpose::STANDARD;
                    let mut display_pt: Option<String> = None;
                    for ver in &mut detail.versions {
                        if ver.is_locked {
                            let (Some(kid_s), Some(mnb1_b64), Some(mnw1_b64)) = (
                                ver.key_id.as_deref(),
                                ver.mnb1_b64.as_deref(),
                                ver.mnw1_b64.as_deref(),
                            ) else {
                                continue;
                            };
                            let kid = KeyId::parse(kid_s)?;
                            let oid = OpId::parse(&ver.op_id)?;
                            let mnb1 = b64.decode(mnb1_b64).map_err(|e| {
                                CoreError::new(
                                    ErrorCode::IntegrityError,
                                    format!("bad mnb1: {e}"),
                                    "Check store",
                                )
                            })?;
                            let mnw1 = b64.decode(mnw1_b64).map_err(|e| {
                                CoreError::new(
                                    ErrorCode::IntegrityError,
                                    format!("bad mnw1: {e}"),
                                    "Check store",
                                )
                            })?;
                            let bdek = vault.unwrap_bdek(kid, blk_id, &mnw1)?;
                            let pt = decrypt_mnb1(blk_id.as_bytes(), oid, kid, &bdek, &mnb1)?;
                            if ver.is_display {
                                display_pt = Some(pt.clone());
                            }
                            ver.content = Some(pt);
                            ver.mnb1_b64 = None;
                            ver.mnw1_b64 = None;
                        }
                    }
                    drop(vault);
                    detail.redacted = false;
                    detail.content =
                        display_pt.or_else(|| detail.versions.first().and_then(|v| v.content.clone()));
                    if detail.content.is_none() {
                        return Err(CoreError::new(
                            ErrorCode::KeyMissing,
                            format!(
                                "unable to decrypt locked block '{id}'; key material missing or shredded"
                            ),
                            "Run 'mynote sync pull' or check key status",
                        ));
                    }
                }
                if raw {
                    let content = detail.content.as_deref().ok_or_else(|| {
                        CoreError::new(
                            ErrorCode::KeyMissing,
                            format!("block '{id}' has no readable plaintext content"),
                            "Run 'mynote sync pull' or unlock Vault",
                        )
                    })?;
                    let out_str = apply_max_chars(content, max_chars);
                    let mut stdout = io::stdout().lock();
                    let _ = stdout.write_all(out_str.as_bytes());
                    let _ = stdout.flush();
                    return Ok(0);
                }
                if let Some(limit) = max_chars {
                    if let Some(c) = &detail.content {
                        detail.content = Some(apply_max_chars(c, Some(limit)));
                    }
                }
                match mode {
                    OutputMode::Json | OutputMode::Jsonl => {
                        emit_json(&detail, store_meta(store, started, None));
                    }
                    OutputMode::Human => {
                        if let Some(c) = &detail.content {
                            println!("{c}");
                        }
                    }
                }
                return Ok(0);
            }

            let mut detail = store.get_block(&id)?;

            if raw {
                if detail.is_locked {
                    // `docs/interface-contracts.md` & G10: stdout MUST be empty, exit 5
                    if mode == OutputMode::Json {
                        return Err(CoreError::new(
                            ErrorCode::BlockLocked,
                            format!("block '{id}' is locked (Tier 2 Vault)"),
                            "Locked block plaintext cannot be emitted in raw non-TTY mode",
                        ));
                    }
                    return Ok(ErrorCode::BlockLocked.exit_code());
                }
                if detail.versions.len() > 1 && !quiet {
                    let _ = writeln!(io::stderr(), "block has {} versions", detail.versions.len());
                }
                let content = detail.content.unwrap_or_default();
                let out_str = apply_max_chars(&content, max_chars);
                let mut stdout = io::stdout().lock();
                let _ = stdout.write_all(out_str.as_bytes());
                let _ = stdout.flush();
                return Ok(0);
            }

            if detail.is_locked {
                // Non-TTY human/default access to a locked block returns BLOCK_LOCKED (exit 5) with ZERO plaintext (`G10`),
                // while `--json` returns either redacted metadata OR if the user only inspects metadata without --raw:
                // G10:
                // - `block get <id> --json` returns redacted DTO (`content: null`, `versions[*].content: null`, `redacted: true`)
                //   UNLESS `--decrypt` was requested (exit 5).
                // - `block get <id>` (human) or `--raw` on a locked block exits 5 (`BLOCK_LOCKED`) with zero plaintext!
                if mode == OutputMode::Human {
                    return Err(CoreError::new(
                        ErrorCode::BlockLocked,
                        format!("block '{id}' is locked (Tier 2 Vault)"),
                        "Inspect redacted metadata with '--json' or unlock in the desktop UI",
                    ));
                }
            }

            if let Some(limit) = max_chars {
                if let Some(ref mut c) = detail.content {
                    *c = apply_max_chars(c, Some(limit));
                }
                for v in &mut detail.versions {
                    if let Some(ref mut c) = v.content {
                        *c = apply_max_chars(c, Some(limit));
                    }
                }
            }

            let redacted = usize::from(detail.redacted);
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&detail, store_meta(store, started, Some(redacted)));
                }
                OutputMode::Human => {
                    println!(
                        "block {}  buf={}  lang={}  heads={}",
                        detail.id,
                        detail.buffer_id,
                        detail.lang,
                        detail.head_op_ids.join(",")
                    );
                    if detail.has_conflict {
                        println!(
                            "warning: {} concurrent versions (showing display version first)",
                            detail.versions.len()
                        );
                    }
                    if let Some(c) = &detail.content {
                        println!("---\n{c}");
                    }
                }
            }
            Ok(0)
        }

        BlockCommand::Update {
            id,
            text,
            expected_heads,
            force,
            allow_empty,
        } => {
            if force {
                require_tty(non_interactive, "block update --force")?;
            } else if expected_heads.is_empty() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "missing required --expected-head <op_id>",
                    format!(
                        "Run 'mynote block get {id} --json' to fetch head_op_ids, then pass --expected-head"
                    ),
                ));
            }
            let (content, from_stdin) = read_text_arg_or_stdin(text)?;
            check_empty_stdin_fuse(store, &id, &content, from_stdin, allow_empty, non_interactive)?;
            if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty,
                    force,
                },
                ApplyRequest::UpdateBlock {
                    id: id.clone(),
                    content: content.clone(),
                    expected_heads: expected_heads.clone(),
                    lang: None,
                },
                quiet,
            )? {
                if let Some(data) = resp.data {
                    let receipt: WriteReceipt = serde_json::from_value(data).map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode daemon receipt")
                    })?;
                    emit_write_receipt(&receipt, store, mode, started);
                    return Ok(0);
                }
            }
            let receipt = store.update_block(&id, &content, &expected_heads, force, actor)?;
            emit_write_receipt(&receipt, store, mode, started);
            Ok(0)
        }

        BlockCommand::Append {
            id,
            text,
            expected_heads,
        } => {
            let (suffix, _) = read_text_arg_or_stdin(text)?;
            if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::AppendBlock {
                    id: id.clone(),
                    text: suffix.clone(),
                    expected_heads: expected_heads.clone(),
                },
                quiet,
            )? {
                if let Some(data) = resp.data {
                    let receipt: WriteReceipt = serde_json::from_value(data).map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode daemon receipt")
                    })?;
                    emit_write_receipt(&receipt, store, mode, started);
                    return Ok(0);
                }
            }
            let exp_opt = if expected_heads.is_empty() {
                None
            } else {
                Some(expected_heads.as_slice())
            };
            let receipt = store.append_block(&id, &suffix, exp_opt, actor)?;
            emit_write_receipt(&receipt, store, mode, started);
            Ok(0)
        }

        BlockCommand::Move {
            id,
            to_buf,
            after,
            before,
            lang,
        } => {
            if to_buf.is_none() && after.is_none() && before.is_none() && lang.is_none() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "specify at least one of --to-buf, --after, --before, or --lang",
                    "Run 'mynote block move --help' for examples",
                ));
            }
            if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::MoveBlock {
                    id: id.clone(),
                    to_buf: to_buf.clone(),
                    after_id: after.clone(),
                    before_id: before.clone(),
                    lang: lang.clone(),
                },
                quiet,
            )? {
                if let Some(data) = resp.data {
                    let receipt: WriteReceipt = serde_json::from_value(data).map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode daemon receipt")
                    })?;
                    emit_write_receipt(&receipt, store, mode, started);
                    return Ok(0);
                }
            }
            let receipt = store.move_block(
                &id,
                to_buf.as_deref(),
                after.as_deref(),
                before.as_deref(),
                lang.as_deref(),
                actor,
            )?;
            emit_write_receipt(&receipt, store, mode, started);
            Ok(0)
        }

        BlockCommand::Resolve {
            id,
            text,
            expected_heads,
            keep,
            force,
            allow_empty,
        } => {
            if force {
                require_tty(non_interactive, "block resolve --force")?;
            } else if expected_heads.is_empty() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "missing required --expected-head <op_id> (must list all current leaves)",
                    format!("Run 'mynote block get {id} --json' and pass every head_op_id"),
                ));
            }

            let content = if let Some(ref keep_op) = keep {
                let detail = store.get_block(&id)?;
                if detail.is_locked {
                    return Err(CoreError::new(
                        ErrorCode::BlockLocked,
                        format!("block '{id}' is locked; resolve in desktop UI after unlocking"),
                        "Unlock the block in desktop UI to merge locked versions",
                    ));
                }
                let ver = detail
                    .versions
                    .iter()
                    .find(|v| v.op_id == *keep_op)
                    .ok_or_else(|| {
                        CoreError::new(
                            ErrorCode::NotFound,
                            format!("leaf op_id '{keep_op}' not found on block '{id}'"),
                            format!("Run 'mynote block get {id} --json' to list active leaf op_ids"),
                        )
                    })?;
                ver.content.clone().ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::BlockLocked,
                        format!("version '{keep_op}' has no available plaintext"),
                        "Unlock the block in desktop UI",
                    )
                })?
            } else {
                let (c, from_stdin) = read_text_arg_or_stdin(text)?;
                check_empty_stdin_fuse(store, &id, &c, from_stdin, allow_empty, non_interactive)?;
                c
            };

            if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty,
                    force,
                },
                ApplyRequest::ResolveBlock {
                    id: id.clone(),
                    expected_heads: expected_heads.clone(),
                    content: if keep.is_some() {
                        None
                    } else {
                        Some(content.clone())
                    },
                    keep_op_id: keep.clone(),
                },
                quiet,
            )? {
                if let Some(data) = resp.data {
                    let receipt: WriteReceipt = serde_json::from_value(data).map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode daemon receipt")
                    })?;
                    emit_write_receipt(&receipt, store, mode, started);
                    return Ok(0);
                }
            }

            let receipt = store.update_block(&id, &content, &expected_heads, force, actor)?;
            emit_write_receipt(&receipt, store, mode, started);
            Ok(0)
        }

        BlockCommand::History { id, limit } => {
            let entries = store.block_history(&id, limit)?;
            match mode {
                OutputMode::Json => emit_json(&entries, store_meta(store, started, None)),
                OutputMode::Jsonl => emit_jsonl(&entries),
                OutputMode::Human => {
                    for e in &entries {
                        let badge = if e.shredded {
                            " [SHREDDED]"
                        } else if e.is_locked {
                            " [LOCKED]"
                        } else if !e.has_content {
                            " [META]"
                        } else {
                            ""
                        };
                        println!(
                            "{}  {}  {}  actor={}  available={}{badge}",
                            e.op_id, e.op_type, e.hlc, e.actor, e.content_available
                        );
                    }
                }
            }
            Ok(0)
        }

        BlockCommand::Revert {
            id,
            to_op,
            undo_actor,
            dry_run,
        } => {
            if to_op.is_none() && undo_actor.is_none() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "specify either --to-op <op_id> or --undo-actor <actor>",
                    format!("Run 'mynote block history {id} --json' to list historical ops"),
                ));
            }
            if to_op.is_some() && undo_actor.is_some() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "specify either --to-op or --undo-actor, not both",
                    "Pass only one revert selector",
                ));
            }
            if dry_run {
                let preview = store.preview_revert_block(&id, to_op.as_deref(), undo_actor.as_deref())?;
                match mode {
                    OutputMode::Json | OutputMode::Jsonl => {
                        emit_json(&preview, store_meta(store, started, None));
                    }
                    OutputMode::Human => {
                        println!(
                            "dry-run: would revert block {} to op {} (type={}, actor={}, hlc={}, skipped_actor_ops={})",
                            preview.block_id,
                            preview.target_op_id,
                            preview.target_op_type,
                            preview.target_actor,
                            preview.target_hlc,
                            preview.skipped_actor_ops
                        );
                        if preview.is_locked {
                            println!("preview: <locked Tier 2 content>");
                        } else if let Some(text) = &preview.preview {
                            println!("---\n{text}");
                        }
                    }
                }
                return Ok(0);
            }
            if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::RevertBlock {
                    id: id.clone(),
                    to_op: to_op.clone(),
                    undo_actor: undo_actor.clone(),
                },
                quiet,
            )? {
                if let Some(data) = resp.data {
                    let receipt: WriteReceipt = serde_json::from_value(data).map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode daemon receipt")
                    })?;
                    emit_write_receipt(&receipt, store, mode, started);
                    return Ok(0);
                }
            }
            let resolved = store.resolve_revert_target(&id, to_op.as_deref(), undo_actor.as_deref())?;
            let receipt = store.revert_block(&id, &resolved.target.op_id, actor)?;
            emit_write_receipt(&receipt, store, mode, started);
            Ok(0)
        }

        BlockCommand::Delete {
            id,
            expected_heads,
            dry_run,
        } => {
            let exp_opt = if expected_heads.is_empty() {
                None
            } else {
                Some(expected_heads.as_slice())
            };
            if dry_run {
                let detail = store.get_block(&id)?;
                if let Some(exp) = exp_opt {
                    let exp_set: BTreeSet<String> = exp.iter().cloned().collect();
                    let act_set: BTreeSet<String> = detail.head_op_ids.iter().cloned().collect();
                    if exp_set != act_set {
                        return Err(CoreError::new(
                            ErrorCode::HeadMismatch,
                            format!("block {id} heads changed concurrently"),
                            format!("Run 'mynote block get {id} --json' and retry"),
                        )
                        .with_details(serde_json::json!({
                            "expected_heads": exp,
                            "actual_heads": detail.head_op_ids,
                        })));
                    }
                }
                let preview = serde_json::json!({
                    "dry_run": true,
                    "block_id": detail.id,
                    "buffer_id": detail.buffer_id,
                    "head_op_ids": detail.head_op_ids,
                    "in_trash": true,
                    "shred_not_before_ms": serde_json::Value::Null,
                    "shred_state": "pending_sync",
                });
                match mode {
                    OutputMode::Json | OutputMode::Jsonl => {
                        emit_json(preview, store_meta(store, started, None));
                    }
                    OutputMode::Human => {
                        println!("dry-run: would move block {} to recycle bin", detail.id);
                    }
                }
                return Ok(0);
            }

            if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::DeleteBlock {
                    id: id.clone(),
                    expected_heads: expected_heads.clone(),
                    dry_run: false,
                },
                quiet,
            )? {
                if let Some(data) = resp.data {
                    let receipt: DeleteReceipt = serde_json::from_value(data).map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode delete receipt")
                    })?;
                    emit_delete_receipt(&receipt, store, mode, started);
                    return Ok(0);
                }
            }

            let receipt = store.delete_block(&id, exp_opt, actor)?;
            emit_delete_receipt(&receipt, store, mode, started);
            Ok(0)
        }
    }
}

fn check_empty_stdin_fuse(
    store: &LocalStore,
    id: &str,
    new_content: &str,
    from_stdin: bool,
    allow_empty: bool,
    non_interactive: bool,
) -> Result<(), CoreError> {
    if !new_content.is_empty() || allow_empty {
        return Ok(());
    }
    let non_tty = non_interactive || !io::stdin().is_terminal();
    if from_stdin && non_tty {
        let detail = store.get_block(id)?;
        if detail.is_locked {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                format!("block '{id}' is locked (Tier 2 Vault)"),
                "Unlock the block interactively before updating",
            ));
        }
        let currently_non_empty = detail.content.as_deref().is_some_and(|c| !c.is_empty());
        if currently_non_empty {
            return Err(CoreError::new(
                ErrorCode::EmptyStdinRefused,
                "refusing to overwrite non-empty block with 0-byte non-interactive stdin",
                format!(
                    "Pass --allow-empty to clear content, or use 'mynote block delete {id}' (moves it to trash)"
                ),
            ));
        }
    }
    Ok(())
}

fn apply_max_chars(text: &str, max_chars: Option<usize>) -> String {
    match max_chars {
        Some(limit) => text.chars().take(limit).collect(),
        None => text.to_string(),
    }
}

fn handle_buf(
    store: &mut LocalStore,
    action: BufCommand,
    actor: &str,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<i32, CoreError> {
    match action {
        BufCommand::Ls => {
            let bufs = store.list_buffers()?;
            match mode {
                OutputMode::Json => emit_json(&bufs, store_meta(store, started, None)),
                OutputMode::Jsonl => emit_jsonl(&bufs),
                OutputMode::Human => {
                    for b in &bufs {
                        println!("{}  {}  (pos={})", b.id, b.name, b.position);
                    }
                }
            }
        }
        BufCommand::Create { name, after } => {
            let buf: mynote_store::store::BufferDto = if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::CreateBuffer {
                    name: name.clone(),
                    after: after.clone(),
                },
                quiet,
            )? {
                serde_json::from_value(resp.data.unwrap_or_default()).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode buffer dto")
                })?
            } else {
                store.create_buffer(&name, after.as_deref(), actor)?
            };
            match mode {
                OutputMode::Json | OutputMode::Jsonl => emit_json(&buf, store_meta(store, started, None)),
                OutputMode::Human => println!("created buffer {} ({})", buf.name, buf.id),
            }
        }
        BufCommand::Rename { buf, new_name } => {
            let updated: mynote_store::store::BufferDto = if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::RenameBuffer {
                    buf: buf.clone(),
                    new_name: new_name.clone(),
                },
                quiet,
            )? {
                serde_json::from_value(resp.data.unwrap_or_default()).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode buffer dto")
                })?
            } else {
                store.rename_buffer(&buf, &new_name, actor)?
            };
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&updated, store_meta(store, started, None));
                }
                OutputMode::Human => println!("renamed buffer {} -> {}", updated.id, updated.name),
            }
        }
        BufCommand::Move { buf, after, before } => {
            let moved: mynote_store::store::BufferDto = if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::MoveBuffer {
                    buf: buf.clone(),
                    after: after.clone(),
                    before: before.clone(),
                },
                quiet,
            )? {
                serde_json::from_value(resp.data.unwrap_or_default()).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode buffer dto")
                })?
            } else {
                store.move_buffer(&buf, after.as_deref(), before.as_deref(), actor)?
            };
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&moved, store_meta(store, started, None));
                }
                OutputMode::Human => {
                    println!(
                        "moved buffer {} ({}) to pos={}",
                        moved.name, moved.id, moved.position
                    );
                }
            }
        }
        BufCommand::Delete { buf } => {
            let deleted: mynote_store::store::BufferDto = if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::DeleteBuffer { buf: buf.clone() },
                quiet,
            )? {
                serde_json::from_value(resp.data.unwrap_or_default()).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode buffer dto")
                })?
            } else {
                store.delete_buffer(&buf, actor)?
            };
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&deleted, store_meta(store, started, None));
                }
                OutputMode::Human => {
                    println!("moved buffer {} ({}) to recycle bin", deleted.name, deleted.id)
                }
            }
        }
    }
    Ok(0)
}

fn handle_trash(
    store: &mut LocalStore,
    action: TrashCommand,
    actor: &str,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<i32, CoreError> {
    match action {
        TrashCommand::Ls => {
            let items = store.list_trash()?;
            let redacted = items.iter().filter(|i| i.is_locked).count();
            match mode {
                OutputMode::Json => emit_json(&items, store_meta(store, started, Some(redacted))),
                OutputMode::Jsonl => emit_jsonl(&items),
                OutputMode::Human => {
                    if items.is_empty() {
                        println!("(recycle bin is empty)");
                    } else {
                        for item in &items {
                            println!(
                                "{}  {:10} state={}  deleted_at_ms={}  {}",
                                item.id,
                                item.buffer_name,
                                item.shred_state,
                                item.deleted_at_ms,
                                item.preview.as_deref().unwrap_or("<redacted>").replace('\n', " ")
                            );
                        }
                    }
                }
            }
        }
        TrashCommand::Restore { id, dry_run } => {
            if dry_run {
                let trash = store.list_trash()?;
                let found = trash.into_iter().find(|t| t.id == id).ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::NotFound,
                        format!("block '{id}' is not in the recycle bin"),
                        "Run 'mynote trash ls --json' to list restorable blocks",
                    )
                })?;
                let preview = serde_json::json!({
                    "dry_run": true,
                    "block_id": found.id,
                    "buffer_id": found.buffer_id,
                    "shred_state": found.shred_state,
                });
                match mode {
                    OutputMode::Json | OutputMode::Jsonl => {
                        emit_json(preview, store_meta(store, started, None));
                    }
                    OutputMode::Human => {
                        println!(
                            "dry-run: would restore block {} to buffer {}",
                            found.id, found.buffer_name
                        );
                    }
                }
                return Ok(0);
            }
            if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::RestoreTrash { id: id.clone() },
                quiet,
            )? {
                if let Some(data) = resp.data {
                    let receipt: WriteReceipt = serde_json::from_value(data).map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode restore receipt")
                    })?;
                    emit_write_receipt(&receipt, store, mode, started);
                    return Ok(0);
                }
            }
            let receipt = store.restore_trash(&id, actor)?;
            emit_write_receipt(&receipt, store, mode, started);
        }
        TrashCommand::Empty | TrashCommand::Expedite { .. } | TrashCommand::Confirm { .. } => {
            unreachable!("handled before opening store")
        }
    }
    Ok(0)
}

fn handle_format_stdin(
    args: &FormatArgs,
    data_dir: &Path,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    let mut input = String::new();
    if let Err(e) = io::stdin().read_to_string(&mut input) {
        let ce = CoreError::new(
            ErrorCode::InvalidArgument,
            format!("failed to read stdin: {e}"),
            "Pipe UTF-8 content into 'mynote format --lang <lang>'",
        );
        return emit_error(&ce, mode, empty_meta(started), quiet);
    }
    let lang = args.lang.as_deref().unwrap_or("json");
    let host = crate::wasm_host::WasmPluginHost::with_data_dir(data_dir.to_path_buf());
    match format_content_with_host(&input, lang, args.action.as_deref(), &host).map(|o| o.formatted) {
        Ok(formatted) => {
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(
                        serde_json::json!({ "lang": lang, "formatted": formatted }),
                        empty_meta(started),
                    );
                }
                OutputMode::Human => {
                    let mut out = io::stdout().lock();
                    let _ = out.write_all(formatted.as_bytes());
                    let _ = out.flush();
                }
            }
            0
        }
        Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
    }
}

fn handle_format_block(
    store: &mut LocalStore,
    args: FormatArgs,
    actor: &str,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<i32, CoreError> {
    let id = args.id.expect("id checked by caller");
    let detail = store.get_block(&id)?;
    if detail.is_locked {
        return Err(CoreError::new(
            ErrorCode::BlockLocked,
            format!("block '{id}' is locked; unlocked Tier 2 blocks must be formatted in WASM UI"),
            "Never send locked blocks to CLI/external formatters",
        ));
    }
    if args.expected_heads.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "missing required --expected-head <op_id> when formatting a block in-place",
            format!("Run 'mynote block get {id} --json' and pass --expected-head"),
        ));
    }
    if detail.has_conflict {
        return Err(CoreError::new(
            ErrorCode::ConflictPresent,
            format!("block '{id}' has {} concurrent versions", detail.versions.len()),
            format!(
                "Inspect with 'mynote block get {id} --json', then merge via 'mynote block update {id} --expected-head ...'"
            ),
        ));
    }
    let exp_set: BTreeSet<String> = args.expected_heads.iter().cloned().collect();
    let act_set: BTreeSet<String> = detail.head_op_ids.iter().cloned().collect();
    if exp_set != act_set {
        return Err(CoreError::new(
            ErrorCode::HeadMismatch,
            format!("block {id} heads changed concurrently"),
            format!("Run 'mynote block get {id} --json' and retry"),
        )
        .with_details(serde_json::json!({
            "expected_heads": args.expected_heads,
            "actual_heads": detail.head_op_ids,
        })));
    }

    let current = detail.content.ok_or_else(|| {
        CoreError::new(
            ErrorCode::KeyMissing,
            format!("block '{id}' content is unreadable; refusing to format unavailable body"),
            "Sync missing keys or unlock keyring before formatting this block",
        )
    })?;
    let lang = args.lang.as_deref().unwrap_or(&detail.lang);
    let host = crate::wasm_host::WasmPluginHost::with_data_dir(store.data_dir().to_path_buf());
    let outcome = format_block_content_with_host(
        &current,
        lang,
        args.action.as_deref(),
        &id,
        &detail.buffer_id,
        &host,
    )?;
    let effective_actor = outcome
        .plugin_id
        .as_ref()
        .map(|pid| pid.actor_tag())
        .unwrap_or_else(|| actor.to_string());
    let lang_update = outcome
        .new_lang
        .filter(|l| !l.trim().is_empty() && l.as_str() != detail.lang);
    let formatted = outcome.formatted;
    if let Some(resp) = try_daemon_apply(
        store.data_dir(),
        ApplyMeta {
            actor: effective_actor.clone(),
            idempotency_key: None,
            allow_empty: true,
            force: false,
        },
        ApplyRequest::UpdateBlock {
            id: id.clone(),
            content: formatted.clone(),
            expected_heads: args.expected_heads.clone(),
            lang: lang_update.clone(),
        },
        quiet,
    )? {
        if let Some(data) = resp.data {
            let receipt: WriteReceipt = serde_json::from_value(data).map_err(|e| {
                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode daemon receipt")
            })?;
            emit_write_receipt(&receipt, store, mode, started);
            return Ok(0);
        }
    }
    let receipt = store.update_block(&id, &formatted, &args.expected_heads, false, &effective_actor)?;
    if let Some(ref l) = lang_update {
        store.move_block(&id, None, None, None, Some(l), &effective_actor)?;
    }
    emit_write_receipt(&receipt, store, mode, started);
    Ok(0)
}

fn handle_import(
    store: &mut LocalStore,
    source: ImportCommand,
    actor: &str,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<i32, CoreError> {
    match source {
        ImportCommand::Heynote { path, buf, dry_run } => {
            let summary: mynote_store::store::ImportSummaryDto = if !dry_run {
                if let Some(resp) = try_daemon_apply(
                    store.data_dir(),
                    ApplyMeta {
                        actor: actor.to_string(),
                        idempotency_key: None,
                        allow_empty: true,
                        force: false,
                    },
                    ApplyRequest::ImportHeynote {
                        path: path.to_string_lossy().to_string(),
                        buf: buf.clone(),
                        dry_run,
                    },
                    quiet,
                )? {
                    serde_json::from_value(resp.data.unwrap_or_default()).map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode import summary")
                    })?
                } else {
                    store.import_heynote(&path, buf.as_deref(), dry_run, actor)?
                }
            } else {
                store.import_heynote(&path, buf.as_deref(), dry_run, actor)?
            };
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&summary, store_meta(store, started, None));
                }
                OutputMode::Human => {
                    println!(
                        "{}imported {} blocks across {} buffer(s)",
                        if summary.dry_run { "[dry-run] " } else { "" },
                        summary.blocks_imported,
                        summary.buffers_imported
                    );
                    if !summary.duplicate_sources.is_empty() {
                        eprintln!(
                            "warning: previously imported source file(s): {}",
                            summary.duplicate_sources.join(", ")
                        );
                    }
                }
            }
            Ok(0)
        }
    }
}

fn handle_sync(
    store: &mut LocalStore,
    action: SyncCommand,
    mode: OutputMode,
    started: Instant,
) -> Result<i32, CoreError> {
    match action {
        SyncCommand::Status => {
            let status = store.sync_status()?;
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&status, store_meta(store, started, None));
                }
                OutputMode::Human => {
                    println!(
                        "sync_state={}  pending_ops={}  last_seq={}  trash={}  key_self_check_ok={}",
                        status.sync_state,
                        status.pending_ops,
                        status.last_seq,
                        status.trash.count,
                        status.key_self_check.ok
                    );
                }
            }
            Ok(0)
        }
        SyncCommand::Push | SyncCommand::Pull => {
            // If Daemon is running, trigger Single-Flight sync through Daemon so SQLite keeps one writer.
            if let Some(resp) = try_send_ipc(
                store.data_dir(),
                &LocalIpcRequest::SyncNow { wait: true },
                Duration::from_secs(30),
            )? {
                if !resp.ok {
                    return Err(resp.into_core_error());
                }
                let data = serde_json::json!({
                    "head_seq": resp.head_seq.unwrap_or(0),
                    "sync_state": resp.sync_state.unwrap_or_else(|| "idle".to_string()),
                    "pending_ops": resp.pending_ops.unwrap_or(0),
                });
                match mode {
                    OutputMode::Json | OutputMode::Jsonl => {
                        emit_json(data, store_meta(store, started, None));
                    }
                    OutputMode::Human => println!(
                        "sync ok (via daemon): head_seq={}  pending_ops={}",
                        resp.head_seq.unwrap_or(0),
                        resp.pending_ops.unwrap_or(0)
                    ),
                }
                return Ok(0);
            }

            let creds = load_active_credentials_or_err(
                store,
                "sync relay is offline or not configured on this device",
                "Local writes are safely persisted; configure Cloudflare relay via 'mynote device bootstrap' or retry once online",
            )?;
            let client = RelayClient::from_credentials(&creds)?;
            let read_only = creds.scope != "read-write" || matches!(action, SyncCommand::Pull);
            let report =
                run_async(client.run_sync_round(store, read_only)).map_err(|e| on_relay_err(store, e))?;
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&report, store_meta(store, started, None));
                }
                OutputMode::Human => println!(
                    "sync ok: head_seq={}  pulled={}  pushed={}  keys_synced={}",
                    report.head_seq, report.pulled_ops, report.pushed_ops, report.keys_synced
                ),
            }
            Ok(0)
        }
    }
}

fn load_local_vault_header(store: &LocalStore) -> Result<(i64, VaultHeaderV1), CoreError> {
    let dto = store.get_vault_header()?.ok_or_else(|| {
        CoreError::new(
            ErrorCode::NotFound,
            "Tier 2 Vault is not initialized yet",
            "Run 'mynote vault init' in an interactive terminal or initialize Vault in the desktop UI",
        )
    })?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(&dto.blob_b64)
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("corrupt vault_header: {e}"),
                "Check store",
            )
        })?;
    let hdr: VaultHeaderV1 = rmp_serde::from_slice(&raw).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("invalid VaultHeaderV1 MessagePack: {e}"),
            "Check store",
        )
    })?;
    Ok((dto.gen, hdr))
}

fn unlock_local_vault_interactive(store: &LocalStore) -> Result<UnlockedVaultKeys, CoreError> {
    let (_gen, hdr) = load_local_vault_header(store)?;
    let pass = read_tty_secret("Enter Vault passphrase: ")?;
    unlock_vault_with_passphrase(pass.as_bytes(), &hdr)
}

#[allow(clippy::too_many_arguments)]
fn handle_vault(
    data_dir: &Path,
    action: &VaultCommand,
    actor: &str,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    if let Err(err) = require_tty(non_interactive, "vault") {
        return emit_error(&err, mode, empty_meta(started), quiet);
    }
    let mut store = match LocalStore::open(data_dir) {
        Ok(s) => s,
        Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
    };
    if let Some(words) = &store.initial_recovery_words {
        if !quiet && mode == OutputMode::Human {
            let mut err_out = io::stderr().lock();
            let _ = writeln!(
                err_out,
                "Initialized new vault at {}. Record your 24-word recovery bundle safely:\n  {words}",
                data_dir.display()
            );
        }
    }
    let res = handle_vault_inner(&mut store, action, actor, mode, started, quiet);
    match res {
        Ok(code) => code,
        Err(err) => emit_error(&err, mode, store_meta(&store, started, None), quiet),
    }
}

fn handle_vault_inner(
    store: &mut LocalStore,
    action: &VaultCommand,
    actor: &str,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<i32, CoreError> {
    let b64 = base64::engine::general_purpose::STANDARD;
    match action {
        VaultCommand::Init => {
            if store.get_vault_header()?.is_some() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "Tier 2 Vault is already initialized",
                    "Use 'mynote vault passwd' to change your Vault passphrase",
                ));
            }
            let p1 = read_tty_secret("Set new Vault passphrase: ")?;
            if p1.is_empty() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "Vault passphrase cannot be empty",
                    "Choose a strong non-empty passphrase",
                ));
            }
            let p2 = read_tty_secret("Confirm Vault passphrase: ")?;
            if p1.as_str() != p2.as_str() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "passphrases do not match",
                    "Re-run 'mynote vault init'",
                ));
            }
            let recovery_pk = store.recovery_pk()?;
            let now = now_ms_cli();
            let vkek_kid = VkekKid::from_ulid(Ulid::from_parts(now, rand_bytes_cli::<10>()?));
            let vkek = Zeroizing::new(rand_bytes_cli::<32>()?);
            let hdr = create_vault_header(
                p1.as_bytes(),
                &recovery_pk,
                vkek_kid,
                &vkek,
                rand_bytes_cli::<16>()?,
                rand_bytes_cli::<24>()?,
                rand_bytes_cli::<32>()?,
                rand_bytes_cli::<24>()?,
                now as i64,
            )?;
            drop(vkek);
            let blob = rmp_serde::to_vec_named(&hdr).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("encode VaultHeaderV1: {e}"),
                    "Retry",
                )
            })?;
            let blob_b64 = b64.encode(&blob);
            // Align vault_header gen with WASM (`hdr.updated_at_ms`) so CLI and Web UI stay monotonic.
            let header_gen = hdr.updated_at_ms;
            let dto = if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::PutVaultHeader {
                    gen: header_gen,
                    blob_b64: blob_b64.clone(),
                },
                quiet,
            )? {
                serde_json::from_value(resp.data.unwrap_or_default()).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode vault header")
                })?
            } else {
                store.put_vault_header(header_gen, &blob)?
            };
            match mode {
                OutputMode::Json | OutputMode::Jsonl => emit_json(&dto, store_meta(store, started, None)),
                OutputMode::Human => println!(
                    "Tier 2 Vault initialized (gen={}, vkek_kid={}; recoverable via your existing 24-word recovery bundle).",
                    dto.gen, hdr.vkek_kid
                ),
            }
            Ok(0)
        }
        VaultCommand::Passwd { recover } => {
            let (cur_gen, cur_hdr) = load_local_vault_header(store)?;
            let unlocked = if *recover {
                let words = read_tty_secret("Enter 24-word recovery bundle: ")?;
                let kp = RecoveryKeypair::from_mnemonic_words(&words)?;
                unseal_vault_with_recovery(&kp, &cur_hdr)?
            } else {
                let old_pass = read_tty_secret("Enter current Vault passphrase: ")?;
                unlock_vault_with_passphrase(old_pass.as_bytes(), &cur_hdr)?
            };
            let new1 = read_tty_secret("Enter new Vault passphrase: ")?;
            if new1.is_empty() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "new Vault passphrase cannot be empty",
                    "Choose a strong non-empty passphrase",
                ));
            }
            let new2 = read_tty_secret("Confirm new Vault passphrase: ")?;
            if new1.as_str() != new2.as_str() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "new passphrases do not match",
                    "Re-run 'mynote vault passwd'",
                ));
            }
            let mut prev_nonces = Vec::with_capacity(cur_hdr.retired.len());
            for _ in 0..cur_hdr.retired.len() {
                prev_nonces.push(rand_bytes_cli::<24>()?);
            }
            let new_hdr = change_vault_passphrase(
                &cur_hdr,
                &unlocked,
                new1.as_bytes(),
                rand_bytes_cli::<16>()?,
                rand_bytes_cli::<24>()?,
                &prev_nonces,
                now_ms_cli() as i64,
            )?;
            drop(unlocked);
            let blob = rmp_serde::to_vec_named(&new_hdr).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("encode VaultHeaderV1: {e}"),
                    "Retry",
                )
            })?;
            let next_gen = new_hdr.updated_at_ms.max(cur_gen + 1);
            let dto = if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::PutVaultHeader {
                    gen: next_gen,
                    blob_b64: b64.encode(&blob),
                },
                quiet,
            )? {
                serde_json::from_value(resp.data.unwrap_or_default()).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode vault header")
                })?
            } else {
                store.put_vault_header(next_gen, &blob)?
            };
            match mode {
                OutputMode::Json | OutputMode::Jsonl => emit_json(&dto, store_meta(store, started, None)),
                OutputMode::Human => println!("Vault passphrase updated (gen={}).", dto.gen),
            }
            Ok(0)
        }
        VaultCommand::Lock {
            id,
            hint,
            expected_heads,
        } => {
            let detail = store.get_block(id)?;
            if detail.is_locked {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("block '{id}' is already locked"),
                    "No action needed",
                ));
            }
            if detail.has_conflict {
                return Err(CoreError::new(
                    ErrorCode::ConflictPresent,
                    format!("block '{id}' has concurrent conflicting versions"),
                    "Resolve the conflict first (e.g. 'mynote block resolve') before locking",
                ));
            }
            let plaintext = detail.content.ok_or_else(|| {
                CoreError::new(
                    ErrorCode::KeyMissing,
                    format!("block '{id}' is unreadable; refusing to encrypt empty placeholder (C5)"),
                    "Sync missing keys or inspect block integrity before locking",
                )
            })?;
            let heads = if expected_heads.is_empty() {
                detail.head_op_ids.clone()
            } else {
                expected_heads.clone()
            };
            let vault = unlock_local_vault_interactive(store)?;
            let blk_id = BlockId::parse(&detail.id)?;
            let now = now_ms_cli();
            let op_id = OpId::from_ulid(Ulid::from_parts(now, rand_bytes_cli::<10>()?));
            let key_id = KeyId::from_ulid(Ulid::from_parts(now, rand_bytes_cli::<10>()?));
            let bdek = Zeroizing::new(rand_bytes_cli::<32>()?);
            let mnb1 = encrypt_mnb1(
                blk_id.as_bytes(),
                op_id,
                key_id,
                &bdek,
                &plaintext,
                rand_bytes_cli::<24>()?,
            )?;
            let mnw1 = vault.wrap_bdek(key_id, blk_id, &bdek, rand_bytes_cli::<24>()?)?;
            drop(vault);

            let receipt = if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::LockBlockTier2 {
                    id: detail.id.clone(),
                    op_id: op_id.to_string(),
                    key_id: key_id.to_string(),
                    mnb1_b64: b64.encode(&mnb1),
                    mnw1_b64: b64.encode(&mnw1),
                    expected_heads: heads.clone(),
                    public_hint: hint.clone(),
                },
                quiet,
            )? {
                serde_json::from_value(resp.data.unwrap_or_default()).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode lock receipt")
                })?
            } else {
                store.lock_block_tier2(
                    &detail.id,
                    Tier2OpInput {
                        op_id: &op_id.to_string(),
                        key_id: &key_id.to_string(),
                        mnb1: &mnb1,
                        mnw1: Some(&mnw1),
                    },
                    &heads,
                    None,
                    hint.as_deref(),
                    mynote_core::vault::T_GRACE_DEFAULT_MS,
                    actor,
                )?
            };
            emit_write_receipt(&receipt, store, mode, started);
            Ok(0)
        }
        VaultCommand::Unlock {
            id,
            shred_old_key,
            expected_heads,
        } => {
            let detail = store.get_block_for_daemon(id)?;
            if !detail.is_locked {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("block '{id}' is already unlocked (Tier 1)"),
                    "No action needed",
                ));
            }
            if detail.has_conflict {
                return Err(CoreError::new(
                    ErrorCode::ConflictPresent,
                    format!("block '{id}' has concurrent conflicting versions"),
                    "Resolve the conflict in desktop UI before unlocking so concurrent branches are preserved",
                ));
            }
            let heads = if expected_heads.is_empty() {
                detail.head_op_ids.clone()
            } else {
                expected_heads.clone()
            };
            let display_ver = detail
                .versions
                .iter()
                .find(|v| v.is_display && v.is_locked)
                .or_else(|| detail.versions.iter().find(|v| v.is_locked))
                .ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::KeyMissing,
                        "no locked ciphertext leaf found to decrypt",
                        "Inspect block versions",
                    )
                })?;
            let (Some(kid_s), Some(mnb1_b64), Some(mnw1_b64)) = (
                display_ver.key_id.as_deref(),
                display_ver.mnb1_b64.as_deref(),
                display_ver.mnw1_b64.as_deref(),
            ) else {
                return Err(CoreError::new(
                    ErrorCode::KeyMissing,
                    "locked leaf missing key material",
                    "Sync keys first",
                ));
            };
            let vault = unlock_local_vault_interactive(store)?;
            let blk_id = BlockId::parse(&detail.id)?;
            let kid = KeyId::parse(kid_s)?;
            let oid = OpId::parse(&display_ver.op_id)?;
            let mnb1 = b64.decode(mnb1_b64).map_err(|e| {
                CoreError::new(ErrorCode::IntegrityError, format!("bad mnb1: {e}"), "Check store")
            })?;
            let mnw1 = b64.decode(mnw1_b64).map_err(|e| {
                CoreError::new(ErrorCode::IntegrityError, format!("bad mnw1: {e}"), "Check store")
            })?;
            let bdek = vault.unwrap_bdek(kid, blk_id, &mnw1)?;
            let plaintext = decrypt_mnb1(blk_id.as_bytes(), oid, kid, &bdek, &mnb1)?;
            drop(vault);

            let receipt = if let Some(resp) = try_daemon_apply(
                store.data_dir(),
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::UnlockBlockTier1 {
                    id: detail.id.clone(),
                    plaintext_content: plaintext.clone(),
                    expected_heads: heads.clone(),
                    shred_old_key: *shred_old_key,
                },
                quiet,
            )? {
                serde_json::from_value(resp.data.unwrap_or_default()).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode unlock receipt")
                })?
            } else {
                store.unlock_block_tier1(&detail.id, &heads, &plaintext, None, *shred_old_key, actor)?
            };
            emit_write_receipt(&receipt, store, mode, started);
            Ok(0)
        }
    }
}

fn handle_device(
    store: &mut LocalStore,
    action: DeviceCommand,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
) -> Result<i32, CoreError> {
    match action {
        DeviceCommand::Bootstrap { .. } => unreachable!("handled prior to opening store"),
        DeviceCommand::Add { name, scope } => {
            require_tty(non_interactive, "device add")?;
            if mode != OutputMode::Human {
                return Err(CoreError::new(
                    ErrorCode::InteractionRequired,
                    "pairing codes contain K_pair and are never emitted into --json/--jsonl output",
                    "Run 'mynote device add' in an interactive terminal without --json",
                ));
            }
            let parsed_scope = scope.parse::<mynote_core::model::DeviceScope>()?;
            let creds = load_active_credentials_or_err(
                store,
                "sync relay is not configured on this device",
                "Run 'mynote device bootstrap --url <https://...>' first",
            )?;
            let client = RelayClient::from_credentials(&creds)?;
            let clip_key_opt = match parsed_scope {
                mynote_core::model::DeviceScope::ClipWrite | mynote_core::model::DeviceScope::ReadClip => {
                    let (ck, key, _gen) =
                        run_async(ensure_clip_key(store, &client)).map_err(|e| on_relay_err(store, e))?;
                    Some((ck, key))
                }
                mynote_core::model::DeviceScope::ReadWrite => {
                    store.unwrap_local_clip_key()?.map(|(ck, key, _)| (ck, key))
                }
                mynote_core::model::DeviceScope::Read => None,
            };
            let smks = match parsed_scope {
                mynote_core::model::DeviceScope::ClipWrite => Vec::new(),
                _ => store.current_smks_for_pairing(),
            };
            let ticket =
                run_async(client.create_pairing_ticket(&name, parsed_scope.as_str(), smks, clip_key_opt))
                    .map_err(|e| on_relay_err(store, e))?;
            println!(
                "One-time pairing ticket created for device {} (scope={}, valid 10 min):",
                ticket.device_id, ticket.scope
            );
            println!("\n{}\n", render_terminal_qr(&ticket.pairing_code));
            println!("Pairing code:\n  {}\n", ticket.pairing_code);
            match parsed_scope {
                mynote_core::model::DeviceScope::ClipWrite => {
                    println!("Paste or scan the code in your iOS Shortcuts / Scriptable clip-only helper (no SMK included).");
                }
                mynote_core::model::DeviceScope::ReadClip => {
                    println!(
                        "Scan or paste the code in the mobile PWA to pair read-only notes + clipboard sync."
                    );
                }
                _ => {
                    println!("Run 'mynote device claim' on the target device and paste the code above.");
                }
            }
            Ok(0)
        }
        DeviceCommand::Refresh { device_id } => {
            let dev_id = DeviceId::parse(&device_id)?;
            require_tty(non_interactive, "device refresh")?;
            if mode != OutputMode::Human {
                return Err(CoreError::new(
                    ErrorCode::InteractionRequired,
                    "refresh pairing codes contain K_pair and are never emitted into --json/--jsonl output",
                    "Run 'mynote device refresh <device_id>' in an interactive terminal without --json",
                ));
            }
            let creds = load_active_credentials_or_err(
                store,
                "sync relay is not configured on this device",
                "Run 'mynote device bootstrap --url <https://...>' first",
            )?;
            let client = RelayClient::from_credentials(&creds)?;
            let target_scope = run_async(client.list_devices())
                .map_err(|e| on_relay_err(store, e))?
                .into_iter()
                .find(|d| d.device_id == dev_id.as_str())
                .map(|d| d.scope)
                .unwrap_or_else(|| "read-write".to_string());
            let clip_key_opt = match target_scope.as_str() {
                "clip-write" | "read+clip" | "read-write" => {
                    let (ck, key, _gen) =
                        run_async(ensure_clip_key(store, &client)).map_err(|e| on_relay_err(store, e))?;
                    Some((ck, key))
                }
                "read" => None,
                _ => store.unwrap_local_clip_key()?.map(|(ck, key, _)| (ck, key)),
            };
            let smks = if target_scope == "clip-write" {
                Vec::new()
            } else {
                store.current_smks_for_pairing()
            };
            let ticket = run_async(client.create_refresh_ticket_with_clip(
                dev_id.as_str(),
                &target_scope,
                smks,
                clip_key_opt,
            ))
            .map_err(|e| on_relay_err(store, e))?;
            println!(
                "One-time key refresh ticket created for device {} (scope={}, valid 10 min):",
                ticket.device_id, target_scope
            );
            println!("\n{}\n", render_terminal_qr(&ticket.pairing_code));
            println!("Refresh code:\n  {}\n", ticket.pairing_code);
            println!(
                "Run 'mynote device claim' (or paste in mobile PWA Keys) on device {}.",
                ticket.device_id
            );
            Ok(0)
        }
        DeviceCommand::Claim => unreachable!("handled prior to opening store"),
        DeviceCommand::Ls => {
            let creds = load_active_credentials_or_err(
                store,
                "sync relay is offline or not configured",
                "Run 'mynote device bootstrap --url <https://...>' once Cloudflare relay is deployed",
            )?;
            let client = RelayClient::from_credentials(&creds)?;
            let mut resp = run_async(client.list_devices_with_quota()).map_err(|e| on_relay_err(store, e))?;
            let current_id = store.device_id().as_str();
            for d in &mut resp.devices {
                if d.device_id == current_id {
                    d.is_current = true;
                }
            }
            match mode {
                OutputMode::Json => emit_json(&resp, store_meta(store, started, None)),
                OutputMode::Jsonl => emit_jsonl(&resp.devices),
                OutputMode::Human => {
                    for d in &resp.devices {
                        let cur = if d.is_current { "*" } else { " " };
                        let online_tag = if d.online { "online" } else { "offline" };
                        println!(
                            "{cur} {}  {:14} {:10} {:13} {:7} last_seq={}",
                            d.device_id, d.device_name, d.scope, d.status, online_tag, d.last_pulled_seq
                        );
                    }
                    if let Some(ref q) = resp.space_quota {
                        let max_dev = q
                            .max_devices
                            .map(|m| m.to_string())
                            .unwrap_or_else(|| "unlimited".to_string());
                        println!(
                            "space_quota: active_devices={}/{}  ops_bytes={}  clip_bytes={}",
                            q.active_devices, max_dev, q.ops_bytes_used, q.clip_bytes_used
                        );
                    }
                }
            }
            Ok(0)
        }
        DeviceCommand::Revoke {
            device_id,
            confirm_self,
        } => {
            let dev_id = DeviceId::parse(&device_id)?;
            let creds = load_active_credentials_or_err(
                store,
                "sync relay is offline or not configured",
                "Run 'mynote device bootstrap --url <https://...>' first",
            )?;
            let client = RelayClient::from_credentials(&creds)?;
            let target_info = run_async(client.list_devices())
                .ok()
                .and_then(|devs| devs.into_iter().find(|d| d.device_id == dev_id.as_str()));
            let revoked_scope = target_info.as_ref().map(|d| d.scope.clone());
            let receipt = run_async(client.revoke_device_with_options(dev_id.as_str(), confirm_self))
                .map_err(|e| on_relay_err(store, e))?;
            if !receipt.cancelled_pending_claim && dev_id.as_str() == store.device_id().as_str() {
                let _ =
                    store.mark_device_revoked(receipt.revoked_at_ms.unwrap_or_else(|| now_ms_cli() as i64));
                let _ = try_send_ipc(
                    store.data_dir(),
                    &LocalIpcRequest::Poke { fast_flush: false },
                    Duration::from_secs(2),
                );
            }
            let (recommended_followup, hint) = if receipt.cancelled_pending_claim {
                (
                    "none",
                    "Cancelled unclaimed pairing ticket; no key rotation needed unless the pairing code was exposed",
                )
            } else {
                match revoked_scope.as_deref() {
                    Some("clip-write") => (
                        "clip_rotate",
                        "Run 'mynote clip rotate-key' to rotate ClipKey and wipe cloud clipboard history",
                    ),
                    Some("read") => (
                        "keyring_rotate",
                        "Run 'mynote keyring rotate' to prevent the revoked device from decrypting future notes",
                    ),
                    Some("read+clip") | Some("read-write") | None | Some(_) => (
                        "both",
                        "Run 'mynote keyring rotate' and 'mynote clip rotate-key' to rotate SMK and ClipKey if compromised",
                    ),
                }
            };
            let data = serde_json::json!({
                "device_id": receipt.device_id,
                "cancelled_pending_claim": receipt.cancelled_pending_claim,
                "revoked_at_ms": receipt.revoked_at_ms,
                "recommended_followup": recommended_followup,
                "hint": hint,
            });
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(data, store_meta(store, started, None));
                }
                OutputMode::Human => {
                    if receipt.cancelled_pending_claim {
                        println!("cancelled unclaimed pairing ticket for {}", receipt.device_id);
                    } else {
                        println!(
                            "revoked device {} at {}",
                            receipt.device_id,
                            receipt.revoked_at_ms.unwrap_or(0)
                        );
                    }
                    println!("hint: {hint}");
                }
            }
            Ok(0)
        }
    }
}

fn handle_keyring(
    store: &mut LocalStore,
    action: KeyringCommand,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
) -> Result<i32, CoreError> {
    match action {
        KeyringCommand::Rotate => {
            require_tty(non_interactive, "keyring rotate")?;
            let creds = load_active_credentials_or_err(
                store,
                "keyring rotate requires cloud sync connectivity to publish the new SMK generation",
                "Configure cloud sync via 'mynote device bootstrap' and re-run 'mynote keyring rotate'",
            )?;
            let client = RelayClient::from_credentials(&creds)?;
            // Pre-flight relay reachability BEFORE mutating local keys or SMK generations.
            let _ = run_async(client.fetch_remote_keys()).map_err(|e| on_relay_err(store, e))?;
            let (new_gen, new_kid) = store.rotate_smk()?;
            // Push updated block_keys + RecoveryKeyringV1 immediately to the relay
            let report =
                run_async(client.run_sync_round(store, false)).map_err(|e| on_relay_err(store, e))?;
            let _ = try_send_ipc(
                store.data_dir(),
                &LocalIpcRequest::Poke { fast_flush: true },
                Duration::from_secs(2),
            );
            let data = serde_json::json!({
                "ok": true,
                "active_smk_kid": new_kid.to_string(),
                "keyring_gen": new_gen,
                "keys_synced": report.keys_synced,
                "hint": "Run 'mynote recovery drill' to verify your 24-word recovery bundle unseals the new SMK generation",
            });
            match mode {
                OutputMode::Json | OutputMode::Jsonl => emit_json(data, store_meta(store, started, None)),
                OutputMode::Human => {
                    println!(
                        "rotated SMK to {new_kid} (keyring_gen={new_gen}, keys_synced={})",
                        report.keys_synced
                    );
                    println!("hint: run 'mynote recovery drill' to verify offline recovery; run 'mynote device refresh <id>' or 'mynote keyring unlock' on other trusted devices");
                }
            }
            Ok(0)
        }
        KeyringCommand::Unlock => {
            require_tty(non_interactive, "keyring unlock")?;
            let words = read_tty_secret("Enter 24-word recovery bundle: ")?;
            // Pull latest remote keyring before unsealing so rotated generations are included immediately.
            let maybe_creds = store.load_credentials().ok().flatten();
            if let Some(creds) = &maybe_creds {
                if let Ok(client) = RelayClient::from_credentials(creds) {
                    if let Ok((_recs, _marks, Some((gen, blob)), _vh)) = run_async(client.fetch_remote_keys())
                    {
                        let now_ms = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_millis() as i64)
                            .unwrap_or(1);
                        let _ = store.apply_store_mutations(&[StoreMutation::UpsertKeyMaterial {
                            kind: KeyMaterialKind::Keyring,
                            gen: gen as i64,
                            blob,
                            updated_at_ms: now_ms,
                        }]);
                    }
                }
            }
            let gens = store.unlock_keyring_with_words(&words)?;
            if let Some(creds) = &maybe_creds {
                if let Ok(client) = RelayClient::from_credentials(creds) {
                    let _ = run_async(client.run_sync_round(store, creds.scope != "read-write"));
                }
            }
            let _ = try_send_ipc(
                store.data_dir(),
                &LocalIpcRequest::Poke { fast_flush: true },
                Duration::from_secs(2),
            );
            let data = serde_json::json!({ "ok": true, "unsealed_generations": gens });
            match mode {
                OutputMode::Json | OutputMode::Jsonl => emit_json(data, store_meta(store, started, None)),
                OutputMode::Human => println!("unsealed {gens} SMK generation(s) into local store"),
            }
            Ok(0)
        }
    }
}

fn handle_recovery(
    store: &LocalStore,
    action: RecoveryCommand,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
) -> Result<i32, CoreError> {
    match action {
        RecoveryCommand::Show => {
            require_tty(non_interactive, "recovery show")?;
            // Recovery words are NEVER written into --json output
            if mode != OutputMode::Human {
                return Err(CoreError::new(
                    ErrorCode::InteractionRequired,
                    "recovery bundle words are never emitted into --json/--jsonl output",
                    "Run 'mynote recovery show' in an interactive terminal without --json",
                ));
            }
            if let Some(words) = &store.initial_recovery_words {
                println!("24-word recovery bundle (record offline now):\n  {words}");
                Ok(0)
            } else {
                Err(CoreError::new(
                    ErrorCode::NotFound,
                    "recovery bundle is only shown during initial bootstrap session and is not stored on disk",
                    "Verify your recorded bundle with 'mynote recovery drill'",
                ))
            }
        }
        RecoveryCommand::Drill => {
            require_tty(non_interactive, "recovery drill")?;
            let words = read_tty_secret("Enter 24-word recovery bundle for offline drill: ")?;
            let res = store.recovery_drill(&words)?;
            match mode {
                OutputMode::Json | OutputMode::Jsonl => emit_json(&res, store_meta(store, started, None)),
                OutputMode::Human => println!(
                    "recovery drill OK: unsealed {} SMK generation(s) (includes_vkek={})",
                    res.keyring_generations, res.includes_vkek
                ),
            }
            Ok(0)
        }
    }
}

fn default_cli_device_name(explicit: Option<&str>) -> Result<String, CoreError> {
    if let Some(raw) = explicit {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 64 {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "device --name must be 1..=64 characters",
                "Provide a non-empty device name up to 64 characters",
            ));
        }
        return Ok(trimmed.to_string());
    }
    let fallback = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "desktop".to_string());
    let trimmed = fallback.trim();
    if trimmed.is_empty() {
        Ok("desktop".to_string())
    } else {
        Ok(trimmed.chars().take(64).collect())
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_space_recover(
    data_dir: &Path,
    space_locator_raw: &str,
    name_opt: Option<&str>,
    revoke_existing: bool,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    let run = || -> Result<(LocalStore, serde_json::Value), CoreError> {
        require_tty(non_interactive, "space recover")?;
        let locator = mynote_core::space::decode_space_locator(space_locator_raw)?;
        let dev_name = default_cli_device_name(name_opt)?;

        // Pre-flight check on target data_dir BEFORE mutating server challenge/devices!
        let db_path = data_dir.join("mynote.db");
        let smk_path = data_dir.join("smk_keyring.local.json");
        if db_path.exists() || smk_path.exists() {
            let is_fresh_unclaimed = db_path.exists()
                && smk_path.exists()
                && LocalStore::open(data_dir)
                    .map(|s| s.is_unclaimed_fresh())
                    .unwrap_or(false);
            if !is_fresh_unclaimed {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "target data directory '{}' already contains local data; refusing space recovery overwrite",
                        data_dir.display()
                    ),
                    "Pass an empty --data-dir for 'mynote space recover'",
                ));
            }
        }

        let words = read_tty_secret("Enter 24-word recovery bundle: ")?;
        let kp = RecoveryKeypair::from_mnemonic_words(&words)?;
        let signer = mynote_core::space::SpaceOwnerSigner::from_mnemonic_words(&words)?;
        drop(words);

        let preset_device_id = DeviceId::from_random_bytes(rand_bytes_cli::<10>()?);
        let space_enum = mynote_core::space::SpaceId::Invited(locator.space_id.clone());
        let raw_token = Zeroizing::new(rand_bytes_cli::<32>()?);
        let device_token = mynote_core::space::format_device_token(&space_enum, &raw_token);
        let token_hash = crate::sync_client::sha256_hex(&device_token);

        let (boot, remote_keyring, remote_vh, remote_clip) = run_async(async {
            let chal = RelayClient::request_space_recover_challenge(&locator.u, &locator.space_id).await?;
            let sig = signer.sign_recover_challenge(
                locator.space_id.as_str(),
                &chal.challenge_id,
                &chal.challenge_nonce_hex,
                preset_device_id.as_str(),
                &token_hash,
                revoke_existing,
            );
            let boot = RelayClient::recover_space_bootstrap(
                &locator.u,
                &locator.space_id,
                &chal.challenge_id,
                &preset_device_id,
                &dev_name,
                &token_hash,
                revoke_existing,
                &sig,
            )
            .await?;
            let client = RelayClient::new(&boot.sync_url, Some(device_token.clone()))?;
            let (_records, _marks, remote_kr, remote_vh) = client.fetch_remote_keys().await?;
            let remote_clip = client.fetch_remote_clip_key().await?;
            Ok((boot, remote_kr, remote_vh, remote_clip))
        })?;
        drop(signer);

        let (kr_gen, kr_blob, unsealed_smks, current_smk_kid) = match remote_keyring {
            Some((gen, blob)) => {
                let kr: mynote_core::crypto::RecoveryKeyringV1 =
                    rmp_serde::from_slice(&blob).map_err(|e| {
                        CoreError::new(
                            ErrorCode::IntegrityError,
                            format!("corrupt remote RecoveryKeyringV1: {e}"),
                            "Check relay key_material",
                        )
                    })?;
                let unsealed = kp.unseal_all_smks(&kr)?;
                (gen, blob, unsealed, kr.current_smk_kid)
            }
            None => {
                let now = now_ms_cli();
                let smk1_kid =
                    mynote_core::ids::SmkKid::from_ulid(Ulid::from_parts(now, rand_bytes_cli::<10>()?));
                let smk1 = Zeroizing::new(rand_bytes_cli::<32>()?);
                let sealed1 = mynote_core::crypto::seal_mnrs(
                    &kp.recovery_pk,
                    mynote_core::crypto::MNRS_KIND_SMK,
                    smk1_kid.as_bytes(),
                    &smk1,
                    rand_bytes_cli::<32>()?,
                    rand_bytes_cli::<24>()?,
                )?;
                let kr = mynote_core::crypto::RecoveryKeyringV1 {
                    v: 1,
                    recovery_kid: kp.recovery_kid,
                    recovery_pk: kp.recovery_pk,
                    keyring_gen: 1,
                    current_smk_kid: smk1_kid,
                    smk_entries: vec![sealed1],
                };
                let blob = rmp_serde::to_vec_named(&kr).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "encode keyring")
                })?;
                (1u32, blob, vec![(smk1_kid, smk1)], smk1_kid)
            }
        };

        let canonical_locator = mynote_core::space::encode_space_locator(&boot.sync_url, &locator.space_id)?;
        let owner_pk_hex = kp.owner_pk_hex();
        let vh_ref = remote_vh.as_ref().map(|(g, b)| (*g, b.as_slice()));
        let ck_ref = remote_clip.as_ref().map(|(g, b)| (*g, b.as_slice()));

        let mut store = LocalStore::open_for_space_recovery(
            data_dir,
            mynote_store::SpaceRecoveryInitInput {
                device_id: preset_device_id,
                space_id: &boot.space_id,
                space_locator: &canonical_locator,
                owner_pk_hex: &owner_pk_hex,
                sync_url: &boot.sync_url,
                device_token: &device_token,
                keyring_gen: kr_gen,
                keyring_blob: &kr_blob,
                vault_header: vh_ref,
                clip_key_material: ck_ref,
                unsealed_smks: &unsealed_smks,
                current_smk_kid,
            },
        )?;

        let client = RelayClient::new(&boot.sync_url, Some(device_token))?;
        let sync_report = run_async(client.run_sync_round(&mut store, false))?;
        let _ = try_send_ipc(
            store.data_dir(),
            &LocalIpcRequest::Poke { fast_flush: true },
            Duration::from_secs(2),
        );
        let out = serde_json::json!({
            "space_id": boot.space_id,
            "space_locator": canonical_locator,
            "device_id": boot.device_id,
            "scope": boot.scope,
            "epoch": boot.epoch,
            "sync_url": boot.sync_url,
            "unsealed_generations": unsealed_smks.len(),
            "pulled_ops": sync_report.pulled_ops,
            "head_seq": sync_report.head_seq,
        });
        Ok((store, out))
    };

    match run() {
        Ok((store, data)) => {
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&data, store_meta(&store, started, None));
                }
                OutputMode::Human => {
                    println!(
                        "recovered space {} on device {} (pulled={} ops, head_seq={}) -> {}",
                        data["space_id"].as_str().unwrap_or_default(),
                        data["device_id"].as_str().unwrap_or_default(),
                        data["pulled_ops"].as_u64().unwrap_or(0),
                        data["head_seq"].as_i64().unwrap_or(0),
                        data["sync_url"].as_str().unwrap_or_default(),
                    );
                }
            }
            0
        }
        Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
    }
}

fn handle_space(
    store: &mut LocalStore,
    action: SpaceCommand,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<i32, CoreError> {
    match action {
        SpaceCommand::Recover { .. } => unreachable!("handled prior to opening store"),
        SpaceCommand::Create { invite_code, name } => {
            require_tty(non_interactive, "space create")?;
            if store.get_local_meta("sync_url").is_some()
                || store.is_device_revoked()
                || store.load_credentials()?.is_some()
            {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "this local vault is already bound to a cloud sync space",
                    "Run 'mynote space info' to inspect the current space, or pass a fresh --data-dir",
                ));
            }
            let dev_name = default_cli_device_name(name.as_deref())?;
            let invite = match invite_code
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                Some(c) => Zeroizing::new(c),
                None => read_tty_secret("Paste space invite code (mynote-invite:v1:...): ")?,
            };
            let owner_pk_hex = match store.space_owner_pk_hex() {
                Some(pk) => pk,
                None => {
                    let words =
                        read_tty_secret("Enter 24-word recovery bundle once to derive space_owner_pk: ")?;
                    store.recovery_drill(&words)?;
                    store.space_owner_pk_hex().ok_or_else(|| {
                        CoreError::new(
                            ErrorCode::KeyMissing,
                            "failed to derive space_owner_pk",
                            "Run 'mynote recovery drill'",
                        )
                    })?
                }
            };
            let (receipt, creds) = run_async(RelayClient::create_space(
                &invite,
                store.device_id(),
                &dev_name,
                &owner_pk_hex,
            ))?;
            store.bind_invited_space(&receipt.space_id, &receipt.space_locator, &creds)?;

            let daemon_poked = matches!(
                try_send_ipc(
                    store.data_dir(),
                    &LocalIpcRequest::Poke { fast_flush: true },
                    Duration::from_secs(2),
                ),
                Ok(Some(ref r)) if r.ok
            );
            let (pushed_ops, keys_synced) = if daemon_poked {
                let sync_resp = try_send_ipc(
                    store.data_dir(),
                    &LocalIpcRequest::SyncNow { wait: true },
                    Duration::from_secs(20),
                )?;
                if let Some(r) = sync_resp {
                    if !r.ok {
                        return Err(r.into_core_error());
                    }
                }
                (0usize, true)
            } else {
                let client = RelayClient::from_credentials(&creds)?;
                let report =
                    run_async(client.run_sync_round(store, false)).map_err(|e| on_relay_err(store, e))?;
                (report.pushed_ops, report.keys_synced)
            };

            let data = serde_json::json!({
                "space_id": receipt.space_id,
                "space_locator": receipt.space_locator,
                "device_id": receipt.device_id,
                "scope": receipt.scope,
                "epoch": receipt.epoch,
                "sync_url": receipt.sync_url,
                "pushed_ops": pushed_ops,
                "keys_synced": keys_synced,
                "space_quota": receipt.space_quota,
            });
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&data, store_meta(store, started, None));
                }
                OutputMode::Human => {
                    println!(
                        "created space {} on device {} -> {}",
                        receipt.space_id, receipt.device_id, receipt.sync_url
                    );
                    println!(
                        "\nSpace Locator (non-secret; store alongside your 24-word recovery bundle):\n  {}",
                        receipt.space_locator
                    );
                }
            }
            let _ = quiet;
            Ok(0)
        }
        SpaceCommand::Info => {
            let space_id = store.space_id();
            let space_locator = store.space_locator();
            let sync_url = store
                .get_local_meta("sync_url")
                .or_else(|| store.get_local_meta("last_sync_url"));
            let has_owner_pk = store.space_owner_pk_hex().is_some();
            let mut space_quota = None;
            if !store.is_device_revoked() {
                if let Ok(Some(creds)) = store.load_credentials() {
                    if creds.scope == "read-write" {
                        if let Ok(client) = RelayClient::from_credentials(&creds) {
                            match run_async(client.list_devices_with_quota()) {
                                Ok(resp) => space_quota = resp.space_quota,
                                Err(e) => {
                                    let _ = on_relay_err(store, e);
                                }
                            }
                        }
                    }
                }
            }
            let sync_state = store.sync_state_label().to_string();
            let data = serde_json::json!({
                "space_id": space_id,
                "space_locator": space_locator,
                "sync_url": sync_url,
                "sync_state": sync_state,
                "has_owner_pk": has_owner_pk,
                "space_quota": space_quota,
            });
            match mode {
                OutputMode::Json | OutputMode::Jsonl => {
                    emit_json(&data, store_meta(store, started, None));
                }
                OutputMode::Human => {
                    println!(
                        "space_id={}  sync_state={}  has_owner_pk={}  sync_url={}",
                        space_id,
                        sync_state,
                        has_owner_pk,
                        sync_url.as_deref().unwrap_or("(unconfigured)")
                    );
                    if let Some(ref loc) = space_locator {
                        println!("space_locator: {loc}");
                    }
                    if let Some(ref q) = space_quota {
                        let max_dev = q
                            .max_devices
                            .map(|m| m.to_string())
                            .unwrap_or_else(|| "unlimited".to_string());
                        println!(
                            "space_quota: active_devices={}/{}  ops_bytes={}  clip_bytes={}",
                            q.active_devices, max_dev, q.ops_bytes_used, q.clip_bytes_used
                        );
                    }
                }
            }
            Ok(0)
        }
    }
}

fn handle_restore(
    args: &RestoreArgs,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    if let Err(err) = require_tty(non_interactive, "restore --from-archive") {
        return emit_error(&err, mode, empty_meta(started), quiet);
    }
    let words = match read_tty_secret("Enter 24-word recovery bundle: ") {
        Ok(w) => w,
        Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
    };
    match LocalStore::restore_from_archive_dir_with_space(
        &args.from_archive,
        &words,
        &args.to,
        args.dry_run,
        args.space_id.as_deref(),
        Some(args.key_snapshot.as_str()),
    ) {
        Ok(summary) => {
            match mode {
                OutputMode::Json | OutputMode::Jsonl => emit_json(&summary, empty_meta(started)),
                OutputMode::Human => println!(
                    "restored {} block(s) ({} shredded skipped) from {} archive segment(s) into {}",
                    summary.restored_blocks,
                    summary.skipped_shredded,
                    summary.archive_segments,
                    summary.data_dir
                ),
            }
            0
        }
        Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
    }
}

fn emit_write_receipt(receipt: &WriteReceipt, store: &LocalStore, mode: OutputMode, started: Instant) {
    match mode {
        OutputMode::Json | OutputMode::Jsonl => emit_json(receipt, store_meta(store, started, None)),
        OutputMode::Human => println!(
            "block={}  op={}  buffer={}{}",
            receipt.block_id,
            receipt.op_id,
            receipt.buffer_id,
            if receipt.idempotent_replay == Some(true) {
                "  (idempotent replay)"
            } else {
                ""
            }
        ),
    }
}

fn emit_delete_receipt(receipt: &DeleteReceipt, store: &LocalStore, mode: OutputMode, started: Instant) {
    match mode {
        OutputMode::Json | OutputMode::Jsonl => emit_json(receipt, store_meta(store, started, None)),
        OutputMode::Human => println!(
            "moved block {} to recycle bin (shred_state={}; restore via 'mynote trash restore {}')",
            receipt.block_id, receipt.shred_state, receipt.block_id
        ),
    }
}
