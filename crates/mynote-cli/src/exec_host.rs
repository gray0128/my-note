//! Level 1 external subprocess plugin host (`oneshot` & persistent `worker` modes),
//! `CrossOsEntry` direct binary resolution, `formatters.toml` unified compatibility,
//! `ExecScope` capability enforcement, and `reactor` rolling rate limiter (`M5-P4`, D10).
//!

use crate::formatters::{normalize_crlf, validate_executable_target, SubprocessError};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::plugin::{
    validate_plugin_rel_path, CrossOsEntry, ExecLauncher, ExecMode, ExecScope, PluginId, PluginManifestV1,
    PluginResult, PluginRuntime, PluginSlot, MAX_EXEC_TIMEOUT_MS, PLUGIN_WASM_ABI_VERSION,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const DEFAULT_REACTOR_MAX_PER_MIN: usize = 30;
pub const DEFAULT_REACTOR_WINDOW_MS: u64 = 60_000;

pub const ENV_EXEC_PLUGIN_ID: &str = "MYNOTE_EXEC_PLUGIN_ID";
pub const ENV_EXEC_SCOPES: &str = "MYNOTE_EXEC_SCOPES";
pub const ENV_MYNOTE_BIN: &str = "MYNOTE_BIN";
pub const ENV_MYNOTE_DEVICE_ID: &str = "MYNOTE_DEVICE_ID";

const MAX_STDERR_TAIL_BYTES: usize = 4_096;
const MAX_WORKER_LINE_BYTES: usize = 16 * 1024 * 1024;

const MANIFEST_HINT: &str =
    "Inspect plugin.toml entry configuration (direct executable or python/node/pwsh launcher; no .bat/.cmd)";
const RESOURCE_HINT: &str =
    "Original block was left unmodified; inspect plugin timeout_ms or reactor event burst rate";
const EXEC_HINT: &str =
    "Original block was left unmodified; inspect plugin stderr, exit code, and declared ExecScope permissions";

fn invalid_manifest(msg: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::PluginInvalidManifest, msg, MANIFEST_HINT)
}

fn resource_exceeded(msg: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::PluginResourceExceeded, msg, RESOURCE_HINT)
}

fn execution_failed(msg: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::PluginExecutionFailed, msg, EXEC_HINT)
}

/// Legacy `formatters.toml` entry compiled into a unified oneshot `Transform` descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledLegacyFormatter {
    pub lang: String,
    pub program: String,
    pub args: Vec<String>,
    pub timeout_ms: u64,
    pub env_passthrough: Vec<String>,
}

/// Resolved direct executable + argv ready for OS process creation (never `cmd.exe` or `.bat`/`.cmd`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedExecCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

#[derive(Serialize)]
struct ExecRequestEnvelope<'a> {
    v: u32,
    plugin_id: &'a str,
    slot: PluginSlot,
    action: &'a str,
    content: &'a str,
    lang: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    block_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    buffer_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<&'a serde_json::Value>,
    args: &'a BTreeMap<String, serde_json::Value>,
}

/// Input parameters for invoking an installed Level 1 `exec` plugin.
pub struct ExecInvokeParams<'a> {
    pub slot: PluginSlot,
    pub action: &'a str,
    pub content: &'a str,
    pub lang: &'a str,
    pub block_id: Option<&'a str>,
    pub buffer_id: Option<&'a str>,
    pub is_locked: bool,
    pub requires_clip_read: bool,
    pub requires_clip_write: bool,
    pub event: Option<&'a serde_json::Value>,
    pub merged_args: &'a BTreeMap<String, serde_json::Value>,
    pub data_dir: Option<&'a Path>,
    pub device_id: Option<&'a str>,
}

/// Outcome of a Level 1 `exec` plugin invocation.
#[derive(Clone, Debug)]
pub struct ExecInvokeOutcome {
    pub result: PluginResult,
    pub pid: u32,
    pub reused_worker: bool,
}

/// Strip Windows extended-length verbatim path prefix (`\\?\`) after canonicalization so external
/// interpreters (`python.exe`, `node.exe`, `pwsh.exe`) receive standard Win32 paths.
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

/// Verify that `rel_path` resolves strictly inside `plugin_dir` (rejecting `..`, missing files,
/// symlink escapes outside `plugin_dir`, and `.bat`/`.cmd`/`cmd.exe`).
pub fn resolve_contained_plugin_file(
    plugin_dir: &Path,
    field: &str,
    rel_path: &str,
) -> Result<(PathBuf, PathBuf), CoreError> {
    validate_plugin_rel_path(field, rel_path)?;
    let canon_dir = fs::canonicalize(plugin_dir).map_err(|e| {
        invalid_manifest(format!(
            "cannot canonicalize plugin directory '{}': {e}",
            plugin_dir.display()
        ))
    })?;
    let candidate = plugin_dir.join(rel_path);
    if !candidate.exists() {
        return Err(invalid_manifest(format!(
            "plugin entry '{}' not found inside '{}'",
            rel_path,
            plugin_dir.display()
        )));
    }
    let canon_file = fs::canonicalize(&candidate).map_err(|e| {
        invalid_manifest(format!(
            "cannot canonicalize plugin entry '{}': {e}",
            candidate.display()
        ))
    })?;
    if !canon_file.starts_with(&canon_dir) || !canon_file.is_file() {
        return Err(invalid_manifest(format!(
            "plugin entry '{}' escapes plugin directory boundary",
            rel_path
        )));
    }
    Ok((
        strip_verbatim_prefix(&canon_dir),
        strip_verbatim_prefix(&canon_file),
    ))
}

#[cfg(unix)]
fn is_unix_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(windows))]
fn resolve_unix_binary_on_path(candidates: &[&str]) -> Result<PathBuf, SubprocessError> {
    for &cand in candidates {
        validate_executable_target(cand)?;
        let p = Path::new(cand);
        if p.components().count() > 1 || p.is_absolute() {
            #[cfg(unix)]
            if is_unix_executable(p) {
                return Ok(p.to_path_buf());
            }
            #[cfg(not(unix))]
            if p.is_file() {
                return Ok(p.to_path_buf());
            }
            continue;
        }
        let path_var = std::env::var_os("PATH").unwrap_or_default();
        for dir in std::env::split_paths(&path_var) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let full = dir.join(cand);
            #[cfg(unix)]
            if is_unix_executable(&full) {
                return Ok(full);
            }
            #[cfg(not(unix))]
            if full.is_file() {
                return Ok(full);
            }
        }
    }
    Err(SubprocessError::ExecutableNotFound(
        candidates.first().copied().unwrap_or("").to_string(),
    ))
}

#[cfg(windows)]
fn resolve_windows_launcher_binary(candidates: &[&str]) -> Result<PathBuf, SubprocessError> {
    let mut last_err = SubprocessError::EmptyExecutable;
    for &cand in candidates {
        match crate::formatters::resolve_safe_windows_executable(cand) {
            Ok(p) => return Ok(p),
            Err(err @ SubprocessError::BatchScriptForbidden(_)) => return Err(err),
            Err(err) => last_err = err,
        }
    }
    Err(last_err)
}

fn is_python_interpreter_flag(arg: &str) -> bool {
    matches!(arg, "-u" | "-B" | "-E" | "-I" | "-O" | "-OO" | "-s" | "-S" | "-q")
}

/// Statically verify `CrossOsEntry` paths inside `plugin_dir` (used during `mynote ext ls` / discovery
/// without requiring optional external runtimes like Node or PowerShell to be installed yet).
pub fn validate_exec_entry_files(plugin_dir: &Path, entry: &CrossOsEntry) -> Result<(), CoreError> {
    match entry {
        CrossOsEntry::Launcher { launcher, script, .. } => {
            let (_cwd, script_path) = resolve_contained_plugin_file(plugin_dir, "entry.script", script)?;
            if *launcher == ExecLauncher::Native {
                validate_native_binary_file(&script_path)?;
            }
        }
        CrossOsEntry::PerOs { unix, windows, .. } => {
            #[cfg(windows)]
            {
                let _ = unix;
                let (_cwd, win_path) = resolve_contained_plugin_file(plugin_dir, "entry.windows", windows)?;
                validate_native_binary_file(&win_path)?;
            }
            #[cfg(not(windows))]
            {
                let _ = windows;
                let (_cwd, unix_path) = resolve_contained_plugin_file(plugin_dir, "entry.unix", unix)?;
                validate_native_binary_file(&unix_path)?;
            }
        }
    }
    Ok(())
}

fn validate_native_binary_file(path: &Path) -> Result<(), CoreError> {
    validate_executable_target(&path.to_string_lossy())
        .map_err(|e| invalid_manifest(format!("invalid native plugin executable: {e}")))?;
    #[cfg(windows)]
    {
        crate::formatters::resolve_safe_windows_executable(&path.to_string_lossy())
            .map_err(|e| invalid_manifest(format!("invalid Windows native plugin executable: {e}")))?;
    }
    #[cfg(unix)]
    {
        if !is_unix_executable(path) {
            return Err(invalid_manifest(format!(
                "native plugin binary '{}' is not marked executable (chmod +x required)",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Resolve a `CrossOsEntry` into a direct OS binary + argument vector.
/// Never invokes `cmd.exe`, `/bin/sh`, or `.bat`/`.cmd` wrappers.
pub fn resolve_cross_os_entry(
    plugin_dir: &Path,
    entry: &CrossOsEntry,
) -> Result<ResolvedExecCommand, CoreError> {
    match entry {
        CrossOsEntry::Launcher {
            launcher,
            script,
            args,
        } => {
            let (cwd, script_path) = resolve_contained_plugin_file(plugin_dir, "entry.script", script)?;
            let script_str = script_path.to_string_lossy().to_string();
            match launcher {
                ExecLauncher::Python => {
                    #[cfg(windows)]
                    let program = resolve_windows_launcher_binary(&["python", "python3"])
                        .map_err(|e| map_launcher_error("python", e))?;
                    #[cfg(not(windows))]
                    let program = resolve_unix_binary_on_path(&["python3", "python"])
                        .map_err(|e| map_launcher_error("python3", e))?;

                    let mut final_args = Vec::with_capacity(args.len() + 2);
                    let mut split_idx = 0usize;
                    while split_idx < args.len() && is_python_interpreter_flag(&args[split_idx]) {
                        final_args.push(args[split_idx].clone());
                        split_idx += 1;
                    }
                    if !final_args.iter().any(|a| a == "-u") {
                        final_args.insert(0, "-u".to_string());
                    }
                    final_args.push(script_str);
                    final_args.extend_from_slice(&args[split_idx..]);
                    Ok(ResolvedExecCommand {
                        program,
                        args: final_args,
                        cwd,
                    })
                }
                ExecLauncher::Node => {
                    #[cfg(windows)]
                    let program = resolve_windows_launcher_binary(&["node"])
                        .map_err(|e| map_launcher_error("node", e))?;
                    #[cfg(not(windows))]
                    let program =
                        resolve_unix_binary_on_path(&["node"]).map_err(|e| map_launcher_error("node", e))?;

                    let mut final_args = Vec::with_capacity(args.len() + 1);
                    final_args.push(script_str);
                    final_args.extend(args.iter().cloned());
                    Ok(ResolvedExecCommand {
                        program,
                        args: final_args,
                        cwd,
                    })
                }
                ExecLauncher::Pwsh => {
                    #[cfg(windows)]
                    let program = resolve_windows_launcher_binary(&["pwsh", "powershell"])
                        .map_err(|e| map_launcher_error("pwsh/powershell", e))?;
                    #[cfg(not(windows))]
                    let program =
                        resolve_unix_binary_on_path(&["pwsh"]).map_err(|e| map_launcher_error("pwsh", e))?;

                    let mut final_args = vec![
                        "-NoLogo".to_string(),
                        "-NoProfile".to_string(),
                        "-NonInteractive".to_string(),
                        "-ExecutionPolicy".to_string(),
                        "Bypass".to_string(),
                        "-File".to_string(),
                        script_str,
                    ];
                    final_args.extend(args.iter().cloned());
                    Ok(ResolvedExecCommand {
                        program,
                        args: final_args,
                        cwd,
                    })
                }
                ExecLauncher::Native => {
                    validate_native_binary_file(&script_path)?;
                    Ok(ResolvedExecCommand {
                        program: script_path,
                        args: args.clone(),
                        cwd,
                    })
                }
            }
        }
        CrossOsEntry::PerOs { unix, windows, args } => {
            #[cfg(windows)]
            let (cwd, bin_path) = {
                let _ = unix;
                let pair = resolve_contained_plugin_file(plugin_dir, "entry.windows", windows)?;
                validate_native_binary_file(&pair.1)?;
                pair
            };
            #[cfg(not(windows))]
            let (cwd, bin_path) = {
                let _ = windows;
                let pair = resolve_contained_plugin_file(plugin_dir, "entry.unix", unix)?;
                validate_native_binary_file(&pair.1)?;
                pair
            };
            Ok(ResolvedExecCommand {
                program: bin_path,
                args: args.clone(),
                cwd,
            })
        }
    }
}

fn map_launcher_error(launcher: &str, err: SubprocessError) -> CoreError {
    match err {
        SubprocessError::BatchScriptForbidden(msg) | SubprocessError::InvalidTarget(msg) => {
            invalid_manifest(msg)
        }
        other => execution_failed(format!(
            "failed to resolve '{launcher}' interpreter binary on PATH: {other}"
        )),
    }
}

/// Enforce that an `exec` plugin manifest declares `required` in `scopes`.
pub fn enforce_exec_scope(
    plugin_id: &PluginId,
    declared: &[ExecScope],
    required: ExecScope,
) -> Result<(), CoreError> {
    if declared.contains(&required) {
        Ok(())
    } else {
        Err(CoreError::new(
            ErrorCode::PluginExecutionFailed,
            format!(
                "exec plugin '{}' lacks required scope '{}' (declared: [{}])",
                plugin_id,
                required.as_colon_str(),
                declared
                    .iter()
                    .map(|s| s.as_colon_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            format!(
                "Add {:?} to 'scopes' in plugin.toml if you trust '{}' with this capability",
                required.as_colon_str(),
                plugin_id
            ),
        ))
    }
}

/// Enforce input-side security gates BEFORE spawning or writing to any OS child process (`SEC-10` ②):
/// 1. `is_locked == true` -> `423 BLOCK_LOCKED` (exit `5`) with `0` subprocess spawns;
/// 2. Reading a stored block (`block_id.is_some()`) -> requires `ExecScope::BlockRead`;
/// 3. Reading clipboard events/items -> requires `ExecScope::ClipRead`;
/// 4. Explicit clipboard write trigger -> requires `ExecScope::ClipWrite`.
pub fn enforce_exec_input_gates(
    plugin_id: &PluginId,
    declared_scopes: &[ExecScope],
    params: &ExecInvokeParams<'_>,
) -> Result<(), CoreError> {
    if params.is_locked {
        return Err(CoreError::new(
            ErrorCode::BlockLocked,
            format!(
                "SEC-10 guard: exec plugin '{}' cannot access locked Tier 2 Vault blocks",
                plugin_id
            ),
            "Locked blocks only execute Tier 2-capable zero-import WASM plugins inside the dedicated mynote-desktop wasmi worker thread",
        ));
    }
    if params.block_id.is_some() {
        enforce_exec_scope(plugin_id, declared_scopes, ExecScope::BlockRead)?;
    }
    if params.requires_clip_read {
        enforce_exec_scope(plugin_id, declared_scopes, ExecScope::ClipRead)?;
    }
    if params.requires_clip_write {
        enforce_exec_scope(plugin_id, declared_scopes, ExecScope::ClipWrite)?;
    }
    Ok(())
}

/// Enforce output-side `ExecScope` gates on `PluginResult` BEFORE applying any database mutation:
/// - `ReplaceContent` on a stored block (`has_target_block == true`) -> requires `ExecScope::BlockWrite`;
/// - `InsertBlock` -> requires `ExecScope::BlockInsert`.
pub fn enforce_exec_output_gates(
    plugin_id: &PluginId,
    declared_scopes: &[ExecScope],
    has_target_block: bool,
    result: &PluginResult,
) -> Result<(), CoreError> {
    match result {
        PluginResult::ReplaceContent { .. } if has_target_block => {
            enforce_exec_scope(plugin_id, declared_scopes, ExecScope::BlockWrite)
        }
        PluginResult::InsertBlock { .. } => {
            enforce_exec_scope(plugin_id, declared_scopes, ExecScope::BlockInsert)
        }
        _ => Ok(()),
    }
}

pub fn format_scopes_env(scopes: &[ExecScope]) -> String {
    scopes.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(",")
}

pub fn parse_scopes_env(raw: &str) -> Vec<ExecScope> {
    raw.split(',')
        .filter_map(|part| {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                None
            } else {
                ExecScope::parse_flexible(trimmed)
            }
        })
        .collect()
}

/// Resolve the absolute `MYNOTE_BIN` path injected into `exec` plugin subprocesses:
/// 1. Explicit non-empty `MYNOTE_BIN` override (validated via `validate_executable_target`, preserved verbatim);
/// 2. `std::env::current_exe()` when its filename is `mynote` / `mynote.exe` (stripping Windows `\\?\`);
/// 3. Parent/sibling `mynote` (`mynote.exe` on Windows) when running inside a Cargo test binary (`target/debug/deps/...`).
pub fn resolve_mynote_bin() -> Result<PathBuf, CoreError> {
    let env_override = std::env::var(ENV_MYNOTE_BIN).ok();
    let current_exe = std::env::current_exe().ok();
    resolve_mynote_bin_with(env_override.as_deref(), current_exe.as_deref())
}

pub fn resolve_mynote_bin_with(
    env_override: Option<&str>,
    current_exe: Option<&Path>,
) -> Result<PathBuf, CoreError> {
    if let Some(raw) = env_override {
        if !raw.is_empty() {
            validate_executable_target(raw)
                .map_err(|e| invalid_manifest(format!("invalid {ENV_MYNOTE_BIN} override: {e}")))?;
            return Ok(PathBuf::from(raw));
        }
    }

    let exe_raw = current_exe.ok_or_else(|| {
        execution_failed("cannot determine std::env::current_exe() for MYNOTE_BIN; set MYNOTE_BIN explicitly")
    })?;
    let canon = fs::canonicalize(exe_raw).unwrap_or_else(|_| exe_raw.to_path_buf());
    let exe = strip_verbatim_prefix(&canon);

    let exe_str = exe.to_string_lossy();
    let file_name_lower = exe_str.rsplit(['/', '\\']).next().map(|n| n.to_ascii_lowercase());
    let (parent_is_deps, parent_is_test_out) = {
        let mut parts = exe_str.rsplit(['/', '\\']);
        let _leaf = parts.next();
        let parent_seg = parts.next().unwrap_or("");
        (
            parent_seg.eq_ignore_ascii_case("deps"),
            parent_seg.eq_ignore_ascii_case("out"),
        )
    };

    if matches!(file_name_lower.as_deref(), Some("mynote" | "mynote.exe"))
        && !parent_is_deps
        && !parent_is_test_out
    {
        validate_executable_target(&exe_str)
            .map_err(|e| invalid_manifest(format!("invalid current_exe MYNOTE_BIN: {e}")))?;
        return Ok(exe);
    }

    let prefer_exe_ext = cfg!(windows) || file_name_lower.as_deref().is_some_and(|n| n.ends_with(".exe"));
    let bin_names: &[&str] = if prefer_exe_ext {
        &["mynote.exe", "mynote"]
    } else {
        &["mynote"]
    };

    // Walk up to 6 ancestor directories so both classic Cargo (`target/debug/deps/<test>`)
    // and Rust 1.100+ `build-dir` layouts (`target/debug/build/<pkg>/<hash>/out/<test>`)
    // deterministically locate `target/debug/mynote` (`mynote.exe`).
    let mut candidate_dirs: Vec<&Path> = Vec::with_capacity(6);
    if parent_is_deps {
        if let Some(grandparent) = exe.parent().and_then(|p| p.parent()) {
            candidate_dirs.push(grandparent);
        }
    }
    for anc in exe.ancestors().skip(1).take(6) {
        if !anc.as_os_str().is_empty() && !candidate_dirs.contains(&anc) {
            candidate_dirs.push(anc);
        }
    }

    for dir in &candidate_dirs {
        for &bin_name in bin_names {
            let cand = dir.join(bin_name);
            #[cfg(unix)]
            let exists_exec = is_unix_executable(&cand);
            #[cfg(not(unix))]
            let exists_exec = cand.is_file();
            if exists_exec {
                let resolved = strip_verbatim_prefix(&fs::canonicalize(&cand).unwrap_or(cand));
                validate_executable_target(&resolved.to_string_lossy())
                    .map_err(|e| invalid_manifest(format!("invalid resolved MYNOTE_BIN: {e}")))?;
                return Ok(resolved);
            }
        }
    }

    if let Ok(cargo_bin_raw) = std::env::var("CARGO_BIN_EXE_mynote") {
        let cargo_bin = Path::new(cargo_bin_raw.trim());
        if !cargo_bin_raw.trim().is_empty() && cargo_bin.is_file() {
            let resolved = strip_verbatim_prefix(
                &fs::canonicalize(cargo_bin).unwrap_or_else(|_| cargo_bin.to_path_buf()),
            );
            validate_executable_target(&resolved.to_string_lossy())
                .map_err(|e| invalid_manifest(format!("invalid CARGO_BIN_EXE_mynote: {e}")))?;
            return Ok(resolved);
        }
    }

    if matches!(file_name_lower.as_deref(), Some("mynote" | "mynote.exe")) {
        validate_executable_target(&exe.to_string_lossy())
            .map_err(|e| invalid_manifest(format!("invalid current_exe MYNOTE_BIN: {e}")))?;
        return Ok(exe);
    }

    let fallback_dir = candidate_dirs.first().copied().unwrap_or_else(|| Path::new("."));
    let fallback = strip_verbatim_prefix(&fallback_dir.join(bin_names[0]));
    validate_executable_target(&fallback.to_string_lossy())
        .map_err(|e| invalid_manifest(format!("invalid fallback MYNOTE_BIN: {e}")))?;
    Ok(fallback)
}

pub fn build_injected_plugin_env(
    plugin_id: &PluginId,
    scopes: &[ExecScope],
    data_dir: Option<&Path>,
    device_id: Option<&str>,
) -> Result<Vec<(String, String)>, CoreError> {
    let mynote_bin = resolve_mynote_bin()?;
    let mut env = vec![
        ("PYTHONUNBUFFERED".to_string(), "1".to_string()),
        ("PYTHONUTF8".to_string(), "1".to_string()),
        ("PYTHONIOENCODING".to_string(), "utf-8".to_string()),
        (ENV_EXEC_PLUGIN_ID.to_string(), plugin_id.to_string()),
        ("MYNOTE_ACTOR".to_string(), plugin_id.actor_tag()),
        (ENV_EXEC_SCOPES.to_string(), format_scopes_env(scopes)),
        (
            ENV_MYNOTE_BIN.to_string(),
            mynote_bin.to_string_lossy().to_string(),
        ),
    ];
    let effective_dir: Option<PathBuf> = if let Some(dir) = data_dir {
        Some(dir.to_path_buf())
    } else {
        std::env::var("MYNOTE_DATA_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
    };
    if let Some(ref dir) = effective_dir {
        env.push(("MYNOTE_DATA_DIR".to_string(), dir.to_string_lossy().to_string()));
    }
    let resolved_device_id: Option<String> = device_id
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .or_else(|| {
            effective_dir
                .as_deref()
                .and_then(mynote_store::LocalStore::read_device_id_if_initialized)
                .map(|d| d.to_string())
        });
    if let Some(dev_id) = resolved_device_id {
        env.push((ENV_MYNOTE_DEVICE_ID.to_string(), dev_id));
    }
    Ok(env)
}

// ---------------------------------------------------------------------------
// Cross-platform OS child process wrapper (Unix PGID + Windows Job Object)
// ---------------------------------------------------------------------------

type SpawnedProcessIo = (
    OsProcessHandle,
    Box<dyn Write + Send>,
    Box<dyn Read + Send>,
    Box<dyn Read + Send>,
);

struct OsProcessHandle {
    pid: u32,
    #[cfg(not(windows))]
    child: std::process::Child,
    #[cfg(windows)]
    child: crate::formatters::HardenedChild,
}

impl OsProcessHandle {
    fn spawn(
        program: &Path,
        args: &[String],
        cwd: Option<&Path>,
        passthrough_env: &[String],
        injected_env: &[(String, String)],
    ) -> Result<SpawnedProcessIo, SubprocessError> {
        validate_executable_target(&program.to_string_lossy())?;

        #[cfg(not(windows))]
        {
            use std::process::{Command, Stdio};
            let mut cmd = Command::new(program);
            cmd.args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .env_clear();
            if let Some(dir) = cwd {
                cmd.current_dir(dir);
            }
            if let Ok(path_val) = std::env::var("PATH") {
                cmd.env("PATH", path_val);
            }
            cmd.env("LC_ALL", "C.UTF-8");
            for key in passthrough_env {
                if let Ok(val) = std::env::var(key) {
                    cmd.env(key, val);
                }
            }
            for (k, v) in injected_env {
                cmd.env(k, v);
            }
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                cmd.process_group(0);
            }
            let mut child = cmd
                .spawn()
                .map_err(|_| SubprocessError::ExecutableNotFound(program.display().to_string()))?;
            let pid = child.id();
            let sin = Box::new(child.stdin.take().unwrap()) as Box<dyn Write + Send>;
            let sout = Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>;
            let serr = Box::new(child.stderr.take().unwrap()) as Box<dyn Read + Send>;
            Ok((Self { pid, child }, sin, sout, serr))
        }

        #[cfg(windows)]
        {
            let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let pass_refs: Vec<&str> = passthrough_env.iter().map(String::as_str).collect();
            let mut child = crate::formatters::spawn_hardened_windows_child_with_opts(
                &program.to_string_lossy(),
                &arg_refs,
                &pass_refs,
                injected_env,
                cwd,
            )?;
            let pid = child.pid;
            let sin = Box::new(child.stdin.take().unwrap()) as Box<dyn Write + Send>;
            let sout = Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>;
            let serr = Box::new(child.stderr.take().unwrap()) as Box<dyn Read + Send>;
            Ok((Self { pid, child }, sin, sout, serr))
        }
    }

    fn is_alive(&mut self) -> bool {
        #[cfg(not(windows))]
        {
            matches!(self.child.try_wait(), Ok(None))
        }
        #[cfg(windows)]
        {
            crate::formatters::is_process_handle_alive(&self.child.process)
        }
    }

    /// Wait up to `timeout` for clean process exit; returns `Ok(Some(exit_code))` on exit,
    /// `Ok(None)` on timeout.
    fn wait_timeout(&mut self, timeout: Duration) -> Result<Option<i32>, SubprocessError> {
        #[cfg(not(windows))]
        {
            let deadline = Instant::now() + timeout;
            loop {
                match self.child.try_wait() {
                    Ok(Some(status)) => return Ok(Some(status.code().unwrap_or(-1))),
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            return Ok(None);
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => {
                        return Err(SubprocessError::Win32Error {
                            step: "try_wait",
                            code: e.raw_os_error().unwrap_or(-1),
                            message: e.to_string(),
                        });
                    }
                }
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
            use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};

            let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
            let rc = unsafe { WaitForSingleObject(self.child.process.as_raw_handle() as HANDLE, ms) };
            if rc == WAIT_TIMEOUT {
                return Ok(None);
            }
            if rc != WAIT_OBJECT_0 {
                let err = io::Error::last_os_error();
                return Err(SubprocessError::Win32Error {
                    step: "WaitForSingleObject",
                    code: err.raw_os_error().unwrap_or(-1),
                    message: err.to_string(),
                });
            }
            let mut code = 0u32;
            let ok = unsafe { GetExitCodeProcess(self.child.process.as_raw_handle() as HANDLE, &mut code) };
            if ok == 0 {
                let err = io::Error::last_os_error();
                return Err(SubprocessError::Win32Error {
                    step: "GetExitCodeProcess",
                    code: err.raw_os_error().unwrap_or(-1),
                    message: err.to_string(),
                });
            }
            Ok(Some(code as i32))
        }
    }

    /// Kill the entire OS process tree (Unix `-pgid` `SIGKILL` / Windows `KILL_ON_JOB_CLOSE`) and reap.
    fn kill_tree_and_reap(self) {
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            const SIGKILL: i32 = 9;
            if let Ok(pgid) = i32::try_from(self.pid) {
                if pgid > 1 {
                    unsafe {
                        let _ = kill(-pgid, SIGKILL);
                    }
                }
            }
            let mut child = self.child;
            let _ = child.kill();
            let _ = child.wait();
        }
        #[cfg(all(not(unix), not(windows)))]
        {
            let mut child = self.child;
            let _ = child.kill();
            let _ = child.wait();
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Foundation::HANDLE;
            use windows_sys::Win32::System::Threading::WaitForSingleObject;

            let proc_raw = self.child.process.as_raw_handle() as HANDLE;
            // Dropping `job` closes the Job Object handle and triggers kernel teardown of all descendants.
            drop(self.child.job);
            let _ = unsafe { WaitForSingleObject(proc_raw, 2_000) };
        }
    }
}

/// Cross-platform observer handle for verifying worker/grandchild liveness and clean reaping in tests.
pub struct ProcessObserver {
    #[cfg(not(windows))]
    pid: u32,
    #[cfg(windows)]
    handle: std::os::windows::io::OwnedHandle,
}

impl ProcessObserver {
    pub fn open(pid: u32) -> io::Result<Self> {
        #[cfg(not(windows))]
        {
            if pid == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "pid cannot be 0"));
            }
            Ok(Self { pid })
        }
        #[cfg(windows)]
        {
            let handle = crate::formatters::open_process_observer(pid)?;
            Ok(Self { handle })
        }
    }

    pub fn is_alive(&self) -> bool {
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            let Ok(p) = i32::try_from(self.pid) else {
                return false;
            };
            if p <= 0 {
                return false;
            }
            unsafe { kill(p, 0) == 0 }
        }
        #[cfg(all(not(unix), not(windows)))]
        {
            let _ = self.pid;
            false
        }
        #[cfg(windows)]
        {
            crate::formatters::is_process_handle_alive(&self.handle)
        }
    }

    pub fn wait_terminated(&self, timeout: Duration) -> bool {
        #[cfg(not(windows))]
        {
            let deadline = Instant::now() + timeout;
            while Instant::now() < deadline {
                if !self.is_alive() {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
            }
            !self.is_alive()
        }
        #[cfg(windows)]
        {
            crate::formatters::wait_process_terminated(&self.handle, timeout).is_ok()
        }
    }
}

#[derive(Clone, Debug)]
struct RawOneshotOutput {
    pid: u32,
    exit_code: i32,
    stdout: String,
    stderr: String,
}

fn run_oneshot_raw(
    program: &Path,
    args: &[String],
    cwd: Option<&Path>,
    stdin_utf8: &str,
    passthrough_env: &[String],
    injected_env: &[(String, String)],
    timeout: Duration,
) -> Result<RawOneshotOutput, SubprocessError> {
    let (mut proc_handle, mut sin, mut sout, mut serr) =
        OsProcessHandle::spawn(program, args, cwd, passthrough_env, injected_env)?;
    let pid = proc_handle.pid;

    let input_bytes = stdin_utf8.as_bytes().to_vec();
    thread::spawn(move || {
        let _ = sin.write_all(&input_bytes);
        let _ = sin.flush();
    });

    let out_join = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = sout.read_to_end(&mut buf);
        buf
    });

    let err_join = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = serr.read_to_end(&mut buf);
        buf
    });

    match proc_handle.wait_timeout(timeout)? {
        None => {
            proc_handle.kill_tree_and_reap();
            let _ = out_join.join();
            let _ = err_join.join();
            Err(SubprocessError::TimedOut {
                timeout_ms: timeout.as_millis() as u64,
                child_pid: pid,
            })
        }
        Some(exit_code) => {
            let stdout_bytes = out_join.join().unwrap_or_default();
            let stderr_bytes = err_join.join().unwrap_or_default();
            let stdout_raw =
                String::from_utf8(stdout_bytes).map_err(|_| SubprocessError::InvalidUtf8Output)?;
            let stderr = normalize_crlf(&String::from_utf8_lossy(&stderr_bytes));
            Ok(RawOneshotOutput {
                pid,
                exit_code,
                stdout: normalize_crlf(&stdout_raw),
                stderr,
            })
        }
    }
}

/// Execute a legacy `formatters.toml` entry through the unified hardened oneshot runner while
/// preserving 100% backward-compatible `FORMAT_SYNTAX_ERROR` (exit `7`) semantics.
pub fn run_legacy_formatter_oneshot(
    spec: &CompiledLegacyFormatter,
    input: &str,
) -> Result<String, CoreError> {
    let timeout = Duration::from_millis(spec.timeout_ms.max(50));
    let prog_str = &spec.program;

    #[cfg(windows)]
    let prog_path = crate::formatters::resolve_safe_windows_executable(prog_str).map_err(|err| match err {
        SubprocessError::BatchScriptForbidden(ref msg) => CoreError::new(
            ErrorCode::FormatSyntaxError,
            format!("refusing unsafe Windows batch formatter '{prog_str}': {msg}"),
            "Configure a direct .exe binary (such as python.exe, node.exe, or pwsh.exe) in formatters.toml instead of .bat/.cmd",
        ),
        other => CoreError::new(
            ErrorCode::FormatSyntaxError,
            format!("failed to run external formatter '{prog_str}': {other}"),
            "Verify the formatter .exe binary exists on PATH in %LOCALAPPDATA%\\mynote\\formatters.toml",
        ),
    })?;

    #[cfg(not(windows))]
    let prog_path = {
        validate_executable_target(prog_str).map_err(|e| {
            CoreError::new(
                ErrorCode::FormatSyntaxError,
                format!("refusing invalid formatter '{prog_str}': {e}"),
                "Specify a valid executable in ~/.config/mynote/formatters.toml",
            )
        })?;
        PathBuf::from(prog_str)
    };

    let out = run_oneshot_raw(
        &prog_path,
        &spec.args,
        None,
        input,
        &spec.env_passthrough,
        &[],
        timeout,
    )
    .map_err(|err| match err {
        SubprocessError::BatchScriptForbidden(ref msg) => CoreError::new(
            ErrorCode::FormatSyntaxError,
            format!("refusing unsafe batch formatter '{prog_str}': {msg}"),
            "Configure a direct binary instead of .bat/.cmd in formatters.toml",
        ),
        SubprocessError::TimedOut { timeout_ms, .. } => CoreError::new(
            ErrorCode::FormatSyntaxError,
            format!("external formatter '{prog_str}' timed out after {timeout_ms} ms"),
            "Original block left untouched; check input or increase timeout_ms",
        ),
        SubprocessError::InvalidUtf8Output => CoreError::new(
            ErrorCode::FormatSyntaxError,
            format!("external formatter '{prog_str}' emitted non-UTF-8 output"),
            "Original block left untouched",
        ),
        other => CoreError::new(
            ErrorCode::FormatSyntaxError,
            format!("failed to spawn external formatter '{prog_str}': {other}"),
            "Verify the formatter binary exists on PATH in formatters.toml",
        ),
    })?;

    if out.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::FormatSyntaxError,
            format!(
                "external formatter '{prog_str}' exited with code {}: {}",
                out.exit_code,
                out.stderr.trim()
            ),
            "Fix input syntax; original block was NOT modified",
        ));
    }

    if !input.is_empty() && out.stdout.is_empty() {
        return Err(CoreError::new(
            ErrorCode::FormatSyntaxError,
            format!("external formatter '{prog_str}' returned 0 bytes for non-empty input"),
            "Refusing to overwrite block with empty output; inspect formatter configuration",
        ));
    }

    Ok(out.stdout)
}

// ---------------------------------------------------------------------------
// Persistent NDJSON Worker Pool (`ExecMode::Worker { idle_ttl_ms }`)
// ---------------------------------------------------------------------------

struct RunningWorker {
    pid: u32,
    fingerprint: [u8; 32],
    proc_handle: OsProcessHandle,
    stdin: Box<dyn Write + Send>,
    line_rx: mpsc::Receiver<Result<String, String>>,
    stderr_tail: Arc<Mutex<String>>,
    last_active: Instant,
    idle_ttl: Duration,
}

impl RunningWorker {
    fn spawn(
        cmd: &ResolvedExecCommand,
        fingerprint: [u8; 32],
        passthrough_env: &[String],
        injected_env: &[(String, String)],
        idle_ttl: Duration,
    ) -> Result<Self, CoreError> {
        let (proc_handle, stdin, sout, mut serr) = OsProcessHandle::spawn(
            &cmd.program,
            &cmd.args,
            Some(&cmd.cwd),
            passthrough_env,
            injected_env,
        )
        .map_err(|e| {
            execution_failed(format!(
                "failed to spawn exec worker '{}': {e}",
                cmd.program.display()
            ))
        })?;
        let pid = proc_handle.pid;

        let (line_tx, line_rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(sout);
            loop {
                let mut raw = Vec::new();
                let mut bounded = (&mut reader).take((MAX_WORKER_LINE_BYTES + 1) as u64);
                match bounded.read_until(b'\n', &mut raw) {
                    Ok(0) => break,
                    Ok(n) if n > MAX_WORKER_LINE_BYTES => {
                        let _ = line_tx.send(Err(format!(
                            "worker response line exceeded {} MiB limit",
                            MAX_WORKER_LINE_BYTES / (1024 * 1024)
                        )));
                        break;
                    }
                    Ok(_) => match String::from_utf8(raw) {
                        Ok(line) => {
                            if line_tx.send(Ok(normalize_crlf(&line))).is_err() {
                                break;
                            }
                        }
                        Err(_) => {
                            let _ = line_tx.send(Err("worker emitted non-UTF-8 stdout line".to_string()));
                            break;
                        }
                    },
                    Err(e) => {
                        let _ = line_tx.send(Err(format!("worker stdout read error: {e}")));
                        break;
                    }
                }
            }
        });

        let stderr_tail = Arc::new(Mutex::new(String::new()));
        let stderr_clone = stderr_tail.clone();
        thread::spawn(move || {
            let mut chunk = [0u8; 1024];
            while let Ok(n) = serr.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let text = normalize_crlf(&String::from_utf8_lossy(&chunk[..n]));
                let mut guard = stderr_clone.lock().unwrap();
                guard.push_str(&text);
                if guard.len() > MAX_STDERR_TAIL_BYTES {
                    let excess = guard.len() - MAX_STDERR_TAIL_BYTES;
                    let mut cut = excess;
                    while cut < guard.len() && !guard.is_char_boundary(cut) {
                        cut += 1;
                    }
                    guard.drain(..cut);
                }
            }
        });

        Ok(Self {
            pid,
            fingerprint,
            proc_handle,
            stdin,
            line_rx,
            stderr_tail,
            last_active: Instant::now(),
            idle_ttl,
        })
    }

    fn kill_and_reap(self) {
        drop(self.stdin);
        self.proc_handle.kill_tree_and_reap();
    }
}

struct WorkerSlot {
    worker: Option<RunningWorker>,
}

struct WorkerPoolState {
    slots: HashMap<String, Arc<Mutex<WorkerSlot>>>,
    shutting_down: bool,
}

// ---------------------------------------------------------------------------
// Reactor Rolling Rate Limiter (`SEC-10` ④)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactorPluginStats {
    pub invocations: usize,
    pub rate_limited: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error_code: Option<ErrorCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error_message: Option<String>,
}

struct ReactorBucket {
    timestamps: VecDeque<Instant>,
    stats: ReactorPluginStats,
}

pub struct ReactorRateLimiter {
    max_per_window: usize,
    window: Duration,
    buckets: Mutex<HashMap<String, ReactorBucket>>,
}

impl Default for ReactorRateLimiter {
    fn default() -> Self {
        Self::new(
            DEFAULT_REACTOR_MAX_PER_MIN,
            Duration::from_millis(DEFAULT_REACTOR_WINDOW_MS),
        )
    }
}

impl ReactorRateLimiter {
    pub fn new(max_per_window: usize, window: Duration) -> Self {
        Self {
            max_per_window: max_per_window.max(1),
            window,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn check_and_reserve(&self, plugin_id: &PluginId) -> Result<(), CoreError> {
        let now = Instant::now();
        let mut guard = self.buckets.lock().unwrap();
        let bucket = guard
            .entry(plugin_id.as_str().to_string())
            .or_insert_with(|| ReactorBucket {
                timestamps: VecDeque::new(),
                stats: ReactorPluginStats::default(),
            });

        while let Some(&oldest) = bucket.timestamps.front() {
            if now.duration_since(oldest) >= self.window {
                bucket.timestamps.pop_front();
            } else {
                break;
            }
        }

        if bucket.timestamps.len() >= self.max_per_window {
            bucket.stats.rate_limited += 1;
            let err = resource_exceeded(format!(
                "reactor plugin '{}' exceeded rolling rate limit ({} invocations per {}s)",
                plugin_id,
                self.max_per_window,
                self.window.as_secs().max(1)
            ));
            bucket.stats.last_error_code = Some(err.code());
            bucket.stats.last_error_message = Some(err.message().to_string());
            return Err(err);
        }

        bucket.timestamps.push_back(now);
        Ok(())
    }

    pub fn record_invocation_completed(&self, plugin_id: &PluginId) -> usize {
        let mut guard = self.buckets.lock().unwrap();
        let bucket = guard
            .entry(plugin_id.as_str().to_string())
            .or_insert_with(|| ReactorBucket {
                timestamps: VecDeque::new(),
                stats: ReactorPluginStats::default(),
            });
        bucket.stats.invocations += 1;
        bucket.stats.invocations
    }

    pub fn check_and_record(&self, plugin_id: &PluginId) -> Result<usize, CoreError> {
        self.check_and_reserve(plugin_id)?;
        Ok(self.record_invocation_completed(plugin_id))
    }

    pub fn record_runtime_error(&self, plugin_id: &PluginId, err: &CoreError) {
        let mut guard = self.buckets.lock().unwrap();
        let bucket = guard
            .entry(plugin_id.as_str().to_string())
            .or_insert_with(|| ReactorBucket {
                timestamps: VecDeque::new(),
                stats: ReactorPluginStats::default(),
            });
        bucket.stats.last_error_code = Some(err.code());
        bucket.stats.last_error_message = Some(err.message().to_string());
    }

    pub fn stats_for(&self, plugin_id: &str) -> ReactorPluginStats {
        self.buckets
            .lock()
            .unwrap()
            .get(plugin_id)
            .map(|b| b.stats.clone())
            .unwrap_or_default()
    }

    pub fn all_stats(&self) -> BTreeMap<String, ReactorPluginStats> {
        self.buckets
            .lock()
            .unwrap()
            .iter()
            .map(|(k, b)| (k.clone(), b.stats.clone()))
            .collect()
    }
}

// ---------------------------------------------------------------------------
// ExecPluginHost
// ---------------------------------------------------------------------------

pub struct ExecPluginHost {
    pool: Arc<(Mutex<WorkerPoolState>, Condvar)>,
    reaper_started: AtomicBool,
    reaper_join: Mutex<Option<thread::JoinHandle<()>>>,
    spawn_count: AtomicUsize,
    invocation_count: AtomicUsize,
    reactor_limiter: ReactorRateLimiter,
}

impl Default for ExecPluginHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ExecPluginHost {
    /// Construct a lazy `ExecPluginHost` (`0` threads, `0` directory reads, `0` child processes).
    pub fn new() -> Self {
        Self::with_reactor_limits(
            DEFAULT_REACTOR_MAX_PER_MIN,
            Duration::from_millis(DEFAULT_REACTOR_WINDOW_MS),
        )
    }

    pub fn with_reactor_limits(max_per_window: usize, window: Duration) -> Self {
        Self {
            pool: Arc::new((
                Mutex::new(WorkerPoolState {
                    slots: HashMap::new(),
                    shutting_down: false,
                }),
                Condvar::new(),
            )),
            reaper_started: AtomicBool::new(false),
            reaper_join: Mutex::new(None),
            spawn_count: AtomicUsize::new(0),
            invocation_count: AtomicUsize::new(0),
            reactor_limiter: ReactorRateLimiter::new(max_per_window, window),
        }
    }

    pub fn spawn_count(&self) -> usize {
        self.spawn_count.load(Ordering::SeqCst)
    }

    pub fn invocation_count(&self) -> usize {
        self.invocation_count.load(Ordering::SeqCst)
    }

    pub fn active_worker_count(&self) -> usize {
        let slots: Vec<Arc<Mutex<WorkerSlot>>> = {
            let (lock, _) = &*self.pool;
            lock.lock().unwrap().slots.values().cloned().collect()
        };
        let mut count = 0usize;
        for slot in slots {
            if let Ok(mut guard) = slot.try_lock() {
                if let Some(ref mut w) = guard.worker {
                    if w.proc_handle.is_alive() {
                        count += 1;
                    }
                }
            } else {
                // Locked means actively executing an invocation right now.
                count += 1;
            }
        }
        count
    }

    pub fn reactor_limiter(&self) -> &ReactorRateLimiter {
        &self.reactor_limiter
    }

    fn ensure_reaper_thread(&self) {
        if self
            .reaper_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let pool = self.pool.clone();
        let handle = thread::Builder::new()
            .name("mynote-exec-worker-reaper".to_string())
            .spawn(move || Self::reaper_loop(pool))
            .expect("spawn mynote-exec-worker-reaper");
        *self.reaper_join.lock().unwrap() = Some(handle);
    }

    fn reaper_loop(pool: Arc<(Mutex<WorkerPoolState>, Condvar)>) {
        let (lock, cvar) = &*pool;
        loop {
            let slots_snapshot: Vec<Arc<Mutex<WorkerSlot>>> = {
                let guard = lock.lock().unwrap();
                if guard.shutting_down {
                    return;
                }
                guard.slots.values().cloned().collect()
            };

            let now = Instant::now();
            let mut next_wait: Option<Duration> = None;
            let mut to_reap: Vec<RunningWorker> = Vec::new();

            for slot_arc in slots_snapshot {
                // `try_lock` skips slots currently mid-invocation; `last_active` will be refreshed
                // and `cvar.notify_all()` called when that invocation finishes.
                if let Ok(mut slot) = slot_arc.try_lock() {
                    if let Some(ref mut w) = slot.worker {
                        if !w.proc_handle.is_alive() {
                            if let Some(dead) = slot.worker.take() {
                                to_reap.push(dead);
                            }
                        } else {
                            let elapsed = now.saturating_duration_since(w.last_active);
                            if elapsed >= w.idle_ttl {
                                if let Some(expired) = slot.worker.take() {
                                    to_reap.push(expired);
                                }
                            } else {
                                let rem = w.idle_ttl - elapsed;
                                next_wait = Some(match next_wait {
                                    Some(cur) => cur.min(rem),
                                    None => rem,
                                });
                            }
                        }
                    }
                } else {
                    let poll = Duration::from_millis(25);
                    next_wait = Some(match next_wait {
                        Some(cur) => cur.min(poll),
                        None => poll,
                    });
                }
            }

            for w in to_reap {
                w.kill_and_reap();
            }

            let guard = lock.lock().unwrap();
            if guard.shutting_down {
                return;
            }
            match next_wait {
                Some(wait_dur) => {
                    drop(cvar.wait_timeout(guard, wait_dur).unwrap());
                }
                None => {
                    drop(cvar.wait(guard).unwrap());
                }
            }
        }
    }

    /// Stop and reap a single plugin's persistent `ExecMode::Worker` subprocess if running.
    pub fn stop_worker(&self, plugin_id: &PluginId) {
        let maybe_slot = {
            let (lock, cvar) = &*self.pool;
            let mut guard = lock.lock().unwrap();
            let removed = guard.slots.remove(plugin_id.as_str());
            cvar.notify_all();
            removed
        };
        if let Some(slot_arc) = maybe_slot {
            if let Ok(mut slot) = slot_arc.lock() {
                if let Some(w) = slot.worker.take() {
                    w.kill_and_reap();
                }
            }
        }
    }

    /// Kill and reap all persistent `ExecMode::Worker` processes immediately.
    pub fn shutdown(&self) {
        let slots: Vec<Arc<Mutex<WorkerSlot>>> = {
            let (lock, cvar) = &*self.pool;
            let mut guard = lock.lock().unwrap();
            guard.shutting_down = true;
            let vals = guard.slots.drain().map(|(_, v)| v).collect();
            cvar.notify_all();
            vals
        };
        for slot_arc in slots {
            if let Ok(mut slot) = slot_arc.lock() {
                if let Some(w) = slot.worker.take() {
                    w.kill_and_reap();
                }
            }
        }
        if let Some(handle) = self.reaper_join.lock().unwrap().take() {
            let _ = handle.join();
        }
    }

    /// Execute an installed Level 1 `exec` plugin (`oneshot` or `worker`) with full `SEC-10` and
    /// `ExecScope` boundary checks.
    pub fn invoke_exec_plugin(
        &self,
        manifest: &PluginManifestV1,
        plugin_dir: &Path,
        params: &ExecInvokeParams<'_>,
    ) -> Result<ExecInvokeOutcome, CoreError> {
        // Hard security gate #1: NEVER touch locked blocks, even before inspecting runtime fields!
        if params.is_locked {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                format!(
                    "SEC-10 guard: exec plugin '{}' cannot access locked Tier 2 Vault blocks",
                    manifest.id
                ),
                "Locked blocks only execute Tier 2-capable zero-import WASM plugins inside the dedicated mynote-desktop wasmi worker thread",
            ));
        }

        let (mode, entry, timeout_ms, env_passthrough, scopes) = match &manifest.runtime {
            PluginRuntime::Exec {
                mode,
                entry,
                timeout_ms,
                env_passthrough,
                scopes,
            } => (*mode, entry, *timeout_ms, env_passthrough, scopes),
            PluginRuntime::Wasm { .. } => {
                return Err(invalid_manifest(format!(
                    "plugin '{}' uses runtime = 'wasm', not 'exec'",
                    manifest.id
                )));
            }
        };

        if timeout_ms == 0 || timeout_ms > MAX_EXEC_TIMEOUT_MS {
            return Err(invalid_manifest(format!(
                "exec timeout_ms ({timeout_ms}) must be within 1..={MAX_EXEC_TIMEOUT_MS}"
            )));
        }
        mode.validate()?;

        // Hard security gate #2: Input ExecScope verification BEFORE resolving/spawning any subprocess!
        enforce_exec_input_gates(&manifest.id, scopes, params)?;

        let resolved_cmd = resolve_cross_os_entry(plugin_dir, entry)?;
        let injected_env =
            build_injected_plugin_env(&manifest.id, scopes, params.data_dir, params.device_id)?;

        let envelope = ExecRequestEnvelope {
            v: PLUGIN_WASM_ABI_VERSION,
            plugin_id: manifest.id.as_str(),
            slot: params.slot,
            action: params.action,
            content: params.content,
            lang: params.lang,
            block_id: params.block_id,
            buffer_id: params.buffer_id,
            event: params.event,
            args: params.merged_args,
        };
        let mut req_line = zeroize::Zeroizing::new(
            serde_json::to_string(&envelope)
                .map_err(|e| execution_failed(format!("failed to serialize exec request JSON: {e}")))?,
        );
        req_line.push('\n');

        let timeout = Duration::from_millis(timeout_ms);
        self.invocation_count.fetch_add(1, Ordering::SeqCst);

        let (raw_resp, pid, reused_worker) = match mode {
            ExecMode::Oneshot => {
                self.spawn_count.fetch_add(1, Ordering::SeqCst);
                let out = run_oneshot_raw(
                    &resolved_cmd.program,
                    &resolved_cmd.args,
                    Some(&resolved_cmd.cwd),
                    &req_line,
                    env_passthrough,
                    &injected_env,
                    timeout,
                )
                .map_err(|err| classify_subprocess_error(&manifest.id, err))?;

                if out.exit_code != 0 {
                    return Err(execution_failed(format!(
                        "exec plugin '{}' exited with code {}: {}",
                        manifest.id,
                        out.exit_code,
                        out.stderr.trim()
                    )));
                }
                (out.stdout, out.pid, false)
            }
            ExecMode::Worker { idle_ttl_ms } => {
                let idle_ttl = Duration::from_millis(idle_ttl_ms);
                self.invoke_worker_ndjson(
                    manifest,
                    &resolved_cmd,
                    env_passthrough,
                    &injected_env,
                    &req_line,
                    timeout,
                    idle_ttl,
                )?
            }
        };

        let trimmed = raw_resp.trim();
        if trimmed.is_empty() {
            return Err(execution_failed(format!(
                "exec plugin '{}' produced 0-byte stdout (expected PluginResult JSON)",
                manifest.id
            )));
        }

        if let Some(err_msg) = parse_worker_error_envelope(trimmed) {
            return Err(execution_failed(format!(
                "plugin '{}' failed: {err_msg}",
                manifest.id
            )));
        }

        let result = PluginResult::from_json_bytes(trimmed.as_bytes())?;
        let non_empty_input = !params.content.is_empty();
        result.validate_for_slot(params.slot, non_empty_input)?;
        if non_empty_input
            && matches!(
                &result,
                PluginResult::ReplaceContent { content, .. } if content.is_empty()
            )
        {
            return Err(execution_failed(
                "exec plugin returned empty ReplaceContent for non-empty input (zero-byte fuse)",
            ));
        }

        // Hard security gate #3: Output ExecScope verification BEFORE any database/IPC mutation!
        enforce_exec_output_gates(&manifest.id, scopes, params.block_id.is_some(), &result)?;

        Ok(ExecInvokeOutcome {
            result,
            pid,
            reused_worker,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn invoke_worker_ndjson(
        &self,
        manifest: &PluginManifestV1,
        resolved_cmd: &ResolvedExecCommand,
        passthrough_env: &[String],
        injected_env: &[(String, String)],
        req_line: &str,
        timeout: Duration,
        idle_ttl: Duration,
    ) -> Result<(String, u32, bool), CoreError> {
        self.ensure_reaper_thread();

        let fingerprint = compute_worker_fingerprint(manifest, resolved_cmd, injected_env);
        let slot_arc = {
            let (lock, _) = &*self.pool;
            let mut guard = lock.lock().unwrap();
            if guard.shutting_down {
                return Err(execution_failed("exec plugin host is shutting down"));
            }
            guard
                .slots
                .entry(manifest.id.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(WorkerSlot { worker: None })))
                .clone()
        };

        let mut slot = slot_arc.lock().unwrap();

        // Check whether an existing warm worker is still alive and matches the manifest/script fingerprint.
        let mut reused = false;
        if let Some(mut existing) = slot.worker.take() {
            let elapsed = Instant::now().saturating_duration_since(existing.last_active);
            if existing.fingerprint == fingerprint
                && elapsed < existing.idle_ttl
                && existing.proc_handle.is_alive()
            {
                existing.idle_ttl = idle_ttl;
                slot.worker = Some(existing);
                reused = true;
            } else {
                existing.kill_and_reap();
            }
        }

        if slot.worker.is_none() {
            self.spawn_count.fetch_add(1, Ordering::SeqCst);
            let fresh =
                RunningWorker::spawn(resolved_cmd, fingerprint, passthrough_env, injected_env, idle_ttl)?;
            slot.worker = Some(fresh);
            reused = false;
        }

        let call_res: Result<(String, u32, bool), (bool, CoreError)> = {
            let w = slot.worker.as_mut().unwrap();
            let pid = w.pid;
            if let Err(e) = w
                .stdin
                .write_all(req_line.as_bytes())
                .and_then(|_| w.stdin.flush())
            {
                Err((
                    true,
                    execution_failed(format!(
                        "failed writing NDJSON request to worker '{}' (pid={pid}): {e}",
                        manifest.id
                    )),
                ))
            } else {
                match w.line_rx.recv_timeout(timeout) {
                    Ok(Ok(line)) => {
                        let trimmed = line.trim();
                        if serde_json::from_str::<PluginResult>(trimmed).is_ok() {
                            w.last_active = Instant::now();
                            Ok((line, pid, reused))
                        } else if let Some(err_msg) = parse_worker_error_envelope(trimmed) {
                            w.stderr_tail.lock().unwrap().clear();
                            w.last_active = Instant::now();
                            Err((
                                false,
                                execution_failed(format!("plugin '{}' failed: {err_msg}", manifest.id)),
                            ))
                        } else {
                            let stderr_tail = w.stderr_tail.lock().unwrap().trim().to_string();
                            Err((
                                true,
                                execution_failed(format!(
                                    "exec worker '{}' (pid={pid}) emitted invalid PluginResult NDJSON: {}{}",
                                    manifest.id,
                                    trimmed,
                                    if stderr_tail.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" (stderr: {stderr_tail})")
                                    }
                                )),
                            ))
                        }
                    }
                    Ok(Err(chan_err)) => {
                        let stderr_tail = w.stderr_tail.lock().unwrap().trim().to_string();
                        Err((
                            true,
                            execution_failed(format!(
                                "exec worker '{}' (pid={pid}) failed: {chan_err}{}",
                                manifest.id,
                                if stderr_tail.is_empty() {
                                    String::new()
                                } else {
                                    format!(" (stderr: {stderr_tail})")
                                }
                            )),
                        ))
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => Err((
                        true,
                        resource_exceeded(format!(
                            "exec worker '{}' (pid={pid}) timed out after {} ms; worker process tree terminated",
                            manifest.id,
                            timeout.as_millis()
                        )),
                    )),
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        let stderr_tail = w.stderr_tail.lock().unwrap().trim().to_string();
                        Err((
                            true,
                            execution_failed(format!(
                                "exec worker '{}' (pid={pid}) closed stdout unexpectedly{}",
                                manifest.id,
                                if stderr_tail.is_empty() {
                                    String::new()
                                } else {
                                    format!(": {stderr_tail}")
                                }
                            )),
                        ))
                    }
                }
            }
        };

        match call_res {
            Ok(triple) => {
                let (_, cvar) = &*self.pool;
                cvar.notify_all();
                Ok(triple)
            }
            Err((kill_worker, err)) => {
                if kill_worker {
                    if let Some(dead) = slot.worker.take() {
                        dead.kill_and_reap();
                    }
                }
                let (_, cvar) = &*self.pool;
                cvar.notify_all();
                Err(err)
            }
        }
    }
}

impl Drop for ExecPluginHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn compute_worker_fingerprint(
    manifest: &PluginManifestV1,
    cmd: &ResolvedExecCommand,
    injected_env: &[(String, String)],
) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(manifest.id.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(manifest.version.as_bytes());
    hasher.update(b"\0");
    hasher.update(cmd.program.to_string_lossy().as_bytes());
    for arg in &cmd.args {
        hasher.update(b"\0");
        hasher.update(arg.as_bytes());
    }
    for (k, v) in injected_env {
        hasher.update(b"\0");
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_bytes());
    }
    *hasher.finalize().as_bytes()
}

fn classify_subprocess_error(plugin_id: &PluginId, err: SubprocessError) -> CoreError {
    match err {
        SubprocessError::BatchScriptForbidden(msg) | SubprocessError::InvalidTarget(msg) => invalid_manifest(
            format!("exec plugin '{}' forbidden executable target: {msg}", plugin_id),
        ),
        SubprocessError::TimedOut {
            timeout_ms,
            child_pid,
        } => resource_exceeded(format!(
            "exec plugin '{}' (pid={child_pid}) timed out after {timeout_ms} ms; process tree killed",
            plugin_id
        )),
        SubprocessError::InvalidUtf8Output => {
            execution_failed(format!("exec plugin '{}' emitted non-UTF-8 stdout", plugin_id))
        }
        other => execution_failed(format!("exec plugin '{}' failed: {other}", plugin_id)),
    }
}

fn parse_worker_error_envelope(trimmed: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let obj = val.as_object()?;
    if obj.get("kind").and_then(|v| v.as_str()) != Some("error") {
        return None;
    }
    let msg = obj
        .get("error")
        .or_else(|| obj.get("message"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(msg.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_worker_error_envelope_extracts_clean_error_message() {
        assert_eq!(
            parse_worker_error_envelope(r#"{"kind":"error","error":"bad input"}"#).as_deref(),
            Some("bad input")
        );
        assert_eq!(
            parse_worker_error_envelope(r#"{"kind":"error","message":"fallback msg"}"#).as_deref(),
            Some("fallback msg")
        );
        assert_eq!(parse_worker_error_envelope(r#"{"kind":"noop"}"#), None);
        assert_eq!(
            parse_worker_error_envelope(r#"{"kind":"error","error":"  "}"#),
            None
        );
        assert_eq!(parse_worker_error_envelope("not json"), None);
    }

    #[test]
    fn worker_error_envelope_surfaces_clean_message_and_reuses_warm_worker() {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
        let seq = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("mn-exec-err-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        struct DirGuard(PathBuf);
        impl Drop for DirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _guard = DirGuard(dir.clone());

        let script = dir.join("worker.py");
        fs::write(
            &script,
            r#"import json, sys
for line in sys.stdin:
    req = json.loads(line)
    if req.get("action") == "fail":
        sys.stderr.write("diagnostic stderr detail\n")
        sys.stderr.flush()
        sys.stdout.write(json.dumps({"kind": "error", "error": "bad input"}) + "\n")
    else:
        sys.stdout.write(json.dumps({"kind": "toast", "level": "info", "message": "ok"}) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();

        let manifest = PluginManifestV1::from_toml_str(
            r#"schema_version = 1
id = "err-worker"
name = "Err Worker"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
mode = "worker"
entry = { launcher = "python", script = "worker.py" }
"#,
        )
        .unwrap();

        let host = ExecPluginHost::new();
        let merged_args = BTreeMap::new();

        let err = host
            .invoke_exec_plugin(
                &manifest,
                &dir,
                &ExecInvokeParams {
                    slot: PluginSlot::Command,
                    action: "fail",
                    content: "",
                    lang: "text",
                    block_id: None,
                    buffer_id: None,
                    is_locked: false,
                    requires_clip_read: false,
                    requires_clip_write: false,
                    event: None,
                    merged_args: &merged_args,
                    data_dir: None,
                    device_id: None,
                },
            )
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::PluginExecutionFailed);
        assert!(err.message().contains("bad input"), "got {}", err.message());
        assert!(
            !err.message().contains("emitted invalid PluginResult NDJSON"),
            "unexpected raw NDJSON error: {}",
            err.message()
        );

        let ok = host
            .invoke_exec_plugin(
                &manifest,
                &dir,
                &ExecInvokeParams {
                    slot: PluginSlot::Command,
                    action: "succeed",
                    content: "",
                    lang: "text",
                    block_id: None,
                    buffer_id: None,
                    is_locked: false,
                    requires_clip_read: false,
                    requires_clip_write: false,
                    event: None,
                    merged_args: &merged_args,
                    data_dir: None,
                    device_id: None,
                },
            )
            .unwrap();
        assert!(
            ok.reused_worker,
            "clean plugin error envelope must preserve warm worker"
        );
        assert_eq!(host.spawn_count(), 1);
    }
}
