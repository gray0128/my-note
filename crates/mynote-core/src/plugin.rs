//! Sans-I/O cross-platform dual-host plugin domain contract (`M5-P1`, D10).
//!
//! SSOT references:
//! - `docs/data-structures.md` §2.3 (`PluginId`, `PluginSlot`, `PluginRuntime`, `PluginResult`,
//!   `PluginManifestV1`, Core WASM 3-Export ABI v1)
//! - `docs/interface-contracts.md` §1 (`PLUGIN_*` error codes), §2.4 & §3.2
//! - `docs/threat-model.md` §10.2 (`SEC-10`, `INV-PLUGIN-ZERO-IMPORT`, `INV-PLUGIN-RESOURCE-BOUND`)

use crate::error::{CoreError, ErrorCode};
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

pub const PLUGIN_MANIFEST_SCHEMA_V1: u32 = 1;
pub const PLUGIN_WASM_ABI_VERSION: u32 = 1;

pub const DEFAULT_WASM_FUEL_LIMIT: u64 = 50_000_000;
pub const MAX_WASM_FUEL_LIMIT: u64 = 200_000_000;

pub const DEFAULT_WASM_MEMORY_LIMIT_BYTES: u32 = 16 * 1024 * 1024;
pub const MAX_WASM_MEMORY_LIMIT_BYTES: u32 = 32 * 1024 * 1024;
pub const WASM_PAGE_BYTES: u32 = 65_536;

pub const DEFAULT_EXEC_TIMEOUT_MS: u64 = 5_000;
pub const MAX_EXEC_TIMEOUT_MS: u64 = 30_000;

pub const DEFAULT_EXEC_WORKER_IDLE_TTL_MS: u64 = 60_000;
pub const MAX_EXEC_WORKER_IDLE_TTL_MS: u64 = 600_000;

const MANIFEST_HINT: &str =
    "Fix plugin.toml to conform to schema_version = 1 (see docs/data-structures.md §2.3)";

fn invalid_manifest(msg: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::PluginInvalidManifest, msg, MANIFEST_HINT)
}

/// Pack `(ptr, len)` into the Core WASM 3-Export ABI `u64` return value (`(ptr << 32) | len`).
pub const fn pack_abi_ptr_len(ptr: u32, len: u32) -> u64 {
    ((ptr as u64) << 32) | (len as u64)
}

/// Unpack a Core WASM 3-Export ABI `u64` return value into `(resp_ptr, resp_len)`.
pub const fn unpack_abi_ptr_len(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32)
}

/// Branded plugin identifier matching `^[a-z0-9][a-z0-9_-]{1,39}$` (2..=40 ASCII chars).
/// All mutations submitted on behalf of a plugin MUST record `actor = id.actor_tag()`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginId(String);

impl PluginId {
    pub fn parse(raw: impl AsRef<str>) -> Result<Self, CoreError> {
        let s = raw.as_ref();
        let bytes = s.as_bytes();
        if bytes.len() < 2 || bytes.len() > 40 {
            return Err(invalid_manifest(format!(
                "invalid plugin id '{s}': length must be 2..=40 characters matching ^[a-z0-9][a-z0-9_-]{{1,39}}$"
            )));
        }
        let first = bytes[0];
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return Err(invalid_manifest(format!(
                "invalid plugin id '{s}': must start with [a-z0-9]"
            )));
        }
        if !bytes[1..]
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(invalid_manifest(format!(
                "invalid plugin id '{s}': only [a-z0-9_-] characters are permitted"
            )));
        }
        Ok(Self(s.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Canonical `LocalIpc` / op-log actor attribution string (`"plugin:<id>"`).
    pub fn actor_tag(&self) -> String {
        format!("plugin:{}", self.0)
    }
}

impl fmt::Display for PluginId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for PluginId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for PluginId {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for PluginId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PluginId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(|e| de::Error::custom(e.message().to_string()))
    }
}

/// Orthogonal plugin capability slots (`docs/data-structures.md` §2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginSlot {
    Transform,
    Command,
    Inspector,
    Reactor,
}

impl PluginSlot {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Transform => "transform",
            Self::Command => "command",
            Self::Inspector => "inspector",
            Self::Reactor => "reactor",
        }
    }
}

/// Validate a plugin-relative file path in an OS-independent Sans-I/O manner.
///
/// Rejects:
/// - Empty strings, control characters, or NUL bytes;
/// - Unix absolute paths (`/foo`), Windows root/UNC/device paths (`\foo`, `\\server\share`),
///   home-relative paths (`~/foo`), and drive-letter or NTFS stream colons (`C:\foo`, `a:b`);
/// - Relative traversal (`..`), empty segments (`a//b`, trailing `/`), or dot leaf (`.`);
/// - Windows batch scripts and `cmd.exe` (`*.bat`, `*.cmd`, `cmd`, `cmd.exe`, including trailing
///   dots or spaces such as `evil.bat. ` per CVE-2024-24576).
pub fn validate_plugin_rel_path(field: &str, raw: &str) -> Result<(), CoreError> {
    if raw.is_empty() || raw.trim().is_empty() {
        return Err(invalid_manifest(format!("'{field}' cannot be empty")));
    }
    if raw.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(invalid_manifest(format!(
            "'{field}' contains forbidden NUL or control characters"
        )));
    }
    if raw.starts_with('/') || raw.starts_with('\\') || raw.starts_with('~') || raw.contains(':') {
        return Err(invalid_manifest(format!(
            "'{field}' must be a relative path inside the plugin directory, got '{raw}'"
        )));
    }

    let segments: Vec<&str> = raw.split(['/', '\\']).collect();
    for (idx, seg) in segments.iter().enumerate() {
        if seg.is_empty() {
            return Err(invalid_manifest(format!(
                "'{field}' contains empty path segment or trailing separator: '{raw}'"
            )));
        }
        if *seg == ".." {
            return Err(invalid_manifest(format!(
                "'{field}' must not traverse parent directories ('..'): '{raw}'"
            )));
        }
        if *seg == "." && idx + 1 == segments.len() {
            return Err(invalid_manifest(format!(
                "'{field}' must point to a file, not '.': '{raw}'"
            )));
        }
    }

    let leaf = segments.last().copied().unwrap_or(raw);
    let normalized_leaf = leaf.trim().trim_end_matches([' ', '.']).to_ascii_lowercase();
    if normalized_leaf.is_empty() {
        return Err(invalid_manifest(format!(
            "'{field}' resolves to an empty filename: '{raw}'"
        )));
    }
    if normalized_leaf.ends_with(".bat")
        || normalized_leaf.ends_with(".cmd")
        || normalized_leaf == "cmd"
        || normalized_leaf == "cmd.exe"
    {
        return Err(invalid_manifest(format!(
            "'{field}' forbids Windows batch scripts and cmd.exe (CVE-2024-24576): '{raw}'"
        )));
    }

    Ok(())
}

fn validate_cli_args(field: &str, args: &[String]) -> Result<(), CoreError> {
    for arg in args {
        if arg.contains('\0') {
            return Err(invalid_manifest(format!(
                "'{field}' argument contains forbidden NUL byte"
            )));
        }
    }
    Ok(())
}

fn validate_env_key(key: &str) -> Result<(), CoreError> {
    if key.is_empty()
        || key.contains('=')
        || key.contains('\0')
        || key.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid_manifest(format!(
            "invalid env_passthrough variable name '{key}'"
        )));
    }
    Ok(())
}

/// Subprocess lifecycle mode for Level 1 `exec` plugins (`docs/data-structures.md` §2.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExecMode {
    #[default]
    Oneshot,
    Worker {
        idle_ttl_ms: u64,
    },
}

impl ExecMode {
    pub fn validate(self) -> Result<(), CoreError> {
        if let Self::Worker { idle_ttl_ms } = self {
            if idle_ttl_ms == 0 || idle_ttl_ms > MAX_EXEC_WORKER_IDLE_TTL_MS {
                return Err(invalid_manifest(format!(
                    "worker idle_ttl_ms ({idle_ttl_ms}) must be within 1..={MAX_EXEC_WORKER_IDLE_TTL_MS}"
                )));
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawExecMode {
    Str(String),
    Obj {
        #[serde(alias = "mode")]
        kind: String,
        #[serde(default = "default_worker_idle_ttl_ms")]
        idle_ttl_ms: u64,
    },
}

fn default_worker_idle_ttl_ms() -> u64 {
    DEFAULT_EXEC_WORKER_IDLE_TTL_MS
}

impl<'de> Deserialize<'de> for ExecMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawExecMode::deserialize(deserializer)?;
        let mode = match raw {
            RawExecMode::Str(s) => match s.as_str() {
                "oneshot" => Self::Oneshot,
                "worker" => Self::Worker {
                    idle_ttl_ms: DEFAULT_EXEC_WORKER_IDLE_TTL_MS,
                },
                other => {
                    return Err(de::Error::custom(format!(
                        "unknown exec mode '{other}' (expected 'oneshot' or 'worker')"
                    )))
                }
            },
            RawExecMode::Obj { kind, idle_ttl_ms } => match kind.as_str() {
                "oneshot" => Self::Oneshot,
                "worker" => Self::Worker { idle_ttl_ms },
                other => {
                    return Err(de::Error::custom(format!(
                        "unknown exec mode '{other}' (expected 'oneshot' or 'worker')"
                    )))
                }
            },
        };
        mode.validate()
            .map_err(|e| de::Error::custom(e.message().to_string()))?;
        Ok(mode)
    }
}

/// Cross-platform direct executable launcher (`docs/interface-contracts.md` §2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecLauncher {
    Python,
    Node,
    Pwsh,
    Native,
}

impl ExecLauncher {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Node => "node",
            Self::Pwsh => "pwsh",
            Self::Native => "native",
        }
    }
}

/// Cross-platform entrypoint definition for `exec` plugins (`docs/data-structures.md` §2.3).
/// Rejects `..`, absolute paths, and `.bat`/`.cmd` scripts on creation and deserialization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum CrossOsEntry {
    Launcher {
        launcher: ExecLauncher,
        script: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
    },
    PerOs {
        unix: String,
        windows: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
    },
}

impl CrossOsEntry {
    pub fn launcher(
        launcher: ExecLauncher,
        script: impl Into<String>,
        args: Vec<String>,
    ) -> Result<Self, CoreError> {
        let entry = Self::Launcher {
            launcher,
            script: script.into(),
            args,
        };
        entry.validate()?;
        Ok(entry)
    }

    pub fn per_os(
        unix: impl Into<String>,
        windows: impl Into<String>,
        args: Vec<String>,
    ) -> Result<Self, CoreError> {
        let entry = Self::PerOs {
            unix: unix.into(),
            windows: windows.into(),
            args,
        };
        entry.validate()?;
        Ok(entry)
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::Launcher { script, args, .. } => {
                validate_plugin_rel_path("entry.script", script)?;
                validate_cli_args("entry.args", args)?;
            }
            Self::PerOs { unix, windows, args } => {
                validate_plugin_rel_path("entry.unix", unix)?;
                validate_plugin_rel_path("entry.windows", windows)?;
                validate_cli_args("entry.args", args)?;
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct RawCrossOsEntry {
    launcher: Option<ExecLauncher>,
    script: Option<String>,
    unix: Option<String>,
    windows: Option<String>,
    #[serde(default)]
    args: Vec<String>,
}

impl<'de> Deserialize<'de> for CrossOsEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawCrossOsEntry::deserialize(deserializer)?;
        let entry = match (raw.launcher, raw.script, raw.unix, raw.windows) {
            (Some(launcher), Some(script), None, None) => Self::Launcher {
                launcher,
                script,
                args: raw.args,
            },
            (None, None, Some(unix), Some(windows)) => Self::PerOs {
                unix,
                windows,
                args: raw.args,
            },
            _ => {
                return Err(de::Error::custom(
                    "entry must specify either { launcher, script } or { unix, windows }",
                ))
            }
        };
        entry
            .validate()
            .map_err(|e| de::Error::custom(e.message().to_string()))?;
        Ok(entry)
    }
}

/// Capability scopes declared by Level 1 `exec` plugins (`docs/data-structures.md` §2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecScope {
    #[serde(alias = "block:read")]
    BlockRead,
    #[serde(alias = "block:write")]
    BlockWrite,
    #[serde(alias = "block:insert")]
    BlockInsert,
    #[serde(alias = "clip:read")]
    ClipRead,
    #[serde(alias = "clip:write")]
    ClipWrite,
}

impl ExecScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BlockRead => "block_read",
            Self::BlockWrite => "block_write",
            Self::BlockInsert => "block_insert",
            Self::ClipRead => "clip_read",
            Self::ClipWrite => "clip_write",
        }
    }

    pub const fn as_colon_str(self) -> &'static str {
        match self {
            Self::BlockRead => "block:read",
            Self::BlockWrite => "block:write",
            Self::BlockInsert => "block:insert",
            Self::ClipRead => "clip:read",
            Self::ClipWrite => "clip:write",
        }
    }

    pub fn parse_flexible(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "block_read" | "block:read" => Some(Self::BlockRead),
            "block_write" | "block:write" => Some(Self::BlockWrite),
            "block_insert" | "block:insert" => Some(Self::BlockInsert),
            "clip_read" | "clip:read" => Some(Self::ClipRead),
            "clip_write" | "clip:write" => Some(Self::ClipWrite),
            _ => None,
        }
    }
}

/// Dual-host plugin runtime contract (`docs/data-structures.md` §2.3).
///
/// - `Wasm`: Zero-import Core WASM module; only variant capable of setting `tier2_capable = true`.
/// - `Exec`: External OS child process; structurally prohibited from representing `tier2_capable = true`,
///   and any manifest attempting `tier2_capable = true` on `runtime = "exec"` is rejected at parse time
///   with `PLUGIN_INVALID_MANIFEST`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "runtime", rename_all = "snake_case")]
pub enum PluginRuntime {
    Wasm {
        module_rel_path: String,
        fuel_limit: u64,
        memory_limit_bytes: u32,
        tier2_capable: bool,
    },
    Exec {
        mode: ExecMode,
        entry: CrossOsEntry,
        timeout_ms: u64,
        env_passthrough: Vec<String>,
        scopes: Vec<ExecScope>,
    },
}

impl PluginRuntime {
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::Wasm { .. } => "wasm",
            Self::Exec { .. } => "exec",
        }
    }

    pub const fn tier2_capable(&self) -> bool {
        match self {
            Self::Wasm { tier2_capable, .. } => *tier2_capable,
            Self::Exec { .. } => false,
        }
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::Wasm {
                module_rel_path,
                fuel_limit,
                memory_limit_bytes,
                ..
            } => {
                validate_plugin_rel_path("module_rel_path", module_rel_path)?;
                if *fuel_limit == 0 || *fuel_limit > MAX_WASM_FUEL_LIMIT {
                    return Err(invalid_manifest(format!(
                        "fuel_limit ({fuel_limit}) must be within 1..={MAX_WASM_FUEL_LIMIT}"
                    )));
                }
                if *memory_limit_bytes < WASM_PAGE_BYTES
                    || *memory_limit_bytes > MAX_WASM_MEMORY_LIMIT_BYTES
                    || *memory_limit_bytes % WASM_PAGE_BYTES != 0
                {
                    return Err(invalid_manifest(format!(
                        "memory_limit_bytes ({memory_limit_bytes}) must be a multiple of 64 KiB within {WASM_PAGE_BYTES}..={MAX_WASM_MEMORY_LIMIT_BYTES}"
                    )));
                }
            }
            Self::Exec {
                mode,
                entry,
                timeout_ms,
                env_passthrough,
                ..
            } => {
                mode.validate()?;
                entry.validate()?;
                if *timeout_ms == 0 || *timeout_ms > MAX_EXEC_TIMEOUT_MS {
                    return Err(invalid_manifest(format!(
                        "exec timeout_ms ({timeout_ms}) must be within 1..={MAX_EXEC_TIMEOUT_MS}"
                    )));
                }
                for key in env_passthrough {
                    validate_env_key(key)?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Default, Deserialize)]
struct RawRuntimeFields {
    #[serde(alias = "type", alias = "kind")]
    runtime: Option<String>,
    module_rel_path: Option<String>,
    fuel_limit: Option<u64>,
    memory_limit_bytes: Option<u32>,
    tier2_capable: Option<bool>,
    mode: Option<ExecMode>,
    idle_ttl_ms: Option<u64>,
    entry: Option<CrossOsEntry>,
    timeout_ms: Option<u64>,
    #[serde(default)]
    env_passthrough: Vec<String>,
    #[serde(default)]
    scopes: Vec<ExecScope>,
}

impl RawRuntimeFields {
    fn into_plugin_runtime(self, outer_tier2_capable: Option<bool>) -> Result<PluginRuntime, CoreError> {
        let kind = self
            .runtime
            .as_deref()
            .ok_or_else(|| invalid_manifest("missing required 'runtime' field ('wasm' or 'exec')"))?;
        let merged_tier2 = match (self.tier2_capable, outer_tier2_capable) {
            (Some(a), Some(b)) if a != b => {
                return Err(invalid_manifest(
                    "conflicting 'tier2_capable' values between top-level manifest and [runtime]",
                ))
            }
            (Some(a), _) => Some(a),
            (None, b) => b,
        };

        let rt = match kind {
            "wasm" => {
                if self.entry.is_some()
                    || self.mode.is_some()
                    || self.timeout_ms.is_some()
                    || !self.env_passthrough.is_empty()
                    || !self.scopes.is_empty()
                {
                    return Err(invalid_manifest(
                        "wasm runtime cannot declare exec-only fields (entry, mode, timeout_ms, env_passthrough, scopes)",
                    ));
                }
                let module_rel_path = self.module_rel_path.ok_or_else(|| {
                    invalid_manifest("wasm runtime requires 'module_rel_path' (e.g. 'plugin.wasm')")
                })?;
                PluginRuntime::Wasm {
                    module_rel_path,
                    fuel_limit: self.fuel_limit.unwrap_or(DEFAULT_WASM_FUEL_LIMIT),
                    memory_limit_bytes: self.memory_limit_bytes.unwrap_or(DEFAULT_WASM_MEMORY_LIMIT_BYTES),
                    tier2_capable: merged_tier2.unwrap_or(false),
                }
            }
            "exec" => {
                if merged_tier2 == Some(true) {
                    return Err(invalid_manifest(
                        "runtime = 'exec' cannot set tier2_capable = true; Tier 2 locked blocks require zero-import WASM plugins",
                    ));
                }
                if self.module_rel_path.is_some()
                    || self.fuel_limit.is_some()
                    || self.memory_limit_bytes.is_some()
                {
                    return Err(invalid_manifest(
                        "exec runtime cannot declare wasm-only fields (module_rel_path, fuel_limit, memory_limit_bytes)",
                    ));
                }
                let entry = self
                    .entry
                    .ok_or_else(|| invalid_manifest("exec runtime requires an 'entry' specification"))?;
                let mut mode = self.mode.unwrap_or(ExecMode::Oneshot);
                if let (ExecMode::Worker { idle_ttl_ms }, Some(override_ttl)) = (&mut mode, self.idle_ttl_ms)
                {
                    *idle_ttl_ms = override_ttl;
                }
                let mut seen_scopes = BTreeSet::new();
                let mut dedup_scopes = Vec::with_capacity(self.scopes.len());
                for s in self.scopes {
                    if seen_scopes.insert(s) {
                        dedup_scopes.push(s);
                    }
                }
                PluginRuntime::Exec {
                    mode,
                    entry,
                    timeout_ms: self.timeout_ms.unwrap_or(DEFAULT_EXEC_TIMEOUT_MS),
                    env_passthrough: self.env_passthrough,
                    scopes: dedup_scopes,
                }
            }
            other => {
                return Err(invalid_manifest(format!(
                    "unsupported plugin runtime '{other}' (expected 'wasm' or 'exec')"
                )))
            }
        };
        rt.validate()?;
        Ok(rt)
    }
}

impl<'de> Deserialize<'de> for PluginRuntime {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawRuntimeFields::deserialize(deserializer)?;
        raw.into_plugin_runtime(None)
            .map_err(|e| de::Error::custom(e.message().to_string()))
    }
}

/// Declarative option kinds supported in `[[options]]` (`docs/data-structures.md` §2.3).
/// `Secret` options are stored exclusively in OS credential managers and MUST NOT define defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginOptionKind {
    String,
    Number,
    Boolean,
    Secret,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginOptionDef {
    pub key: String,
    #[serde(alias = "type")]
    pub kind: PluginOptionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
}

impl PluginOptionDef {
    pub fn validate(&self) -> Result<(), CoreError> {
        let k = self.key.trim();
        if k.is_empty()
            || !k
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(invalid_manifest(format!(
                "invalid option key '{}': must match [a-z0-9_-]+",
                self.key
            )));
        }
        if self.kind == PluginOptionKind::Secret && self.default.is_some() {
            return Err(invalid_manifest(format!(
                "secret option '{}' must not specify a plaintext default in plugin.toml",
                self.key
            )));
        }
        if let Some(ref val) = self.default {
            let type_ok = match self.kind {
                PluginOptionKind::String => val.is_string(),
                PluginOptionKind::Number => val.is_number(),
                PluginOptionKind::Boolean => val.is_boolean(),
                PluginOptionKind::Secret => false,
            };
            if !type_ok {
                return Err(invalid_manifest(format!(
                    "option '{}' default value does not match declared kind {:?}",
                    self.key, self.kind
                )));
            }
        }
        Ok(())
    }
}

/// Event names subscribable by `reactor` plugins and `LocalIpc` `Subscribe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ReactorEventKind {
    #[serde(rename = "block.saved")]
    BlockSaved,
    #[serde(rename = "clip.received")]
    ClipReceived,
    #[serde(rename = "clip.ephemeral")]
    ClipEphemeral,
}

impl ReactorEventKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BlockSaved => "block.saved",
            Self::ClipReceived => "clip.received",
            Self::ClipEphemeral => "clip.ephemeral",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransformContribution {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub languages: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandContribution {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub languages: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectorContribution {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub languages: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactorContribution {
    pub id: String,
    pub events: Vec<ReactorEventKind>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginContributes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transforms: Vec<TransformContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<CommandContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inspectors: Vec<InspectorContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactors: Vec<ReactorContribution>,
}

impl PluginContributes {
    pub fn validate(&self) -> Result<(), CoreError> {
        for t in &self.transforms {
            if t.id.trim().is_empty() || t.title.trim().is_empty() {
                return Err(invalid_manifest(
                    "contributes.transforms entries require non-empty 'id' and 'title'",
                ));
            }
        }
        for c in &self.commands {
            if c.id.trim().is_empty() || c.title.trim().is_empty() {
                return Err(invalid_manifest(
                    "contributes.commands entries require non-empty 'id' and 'title'",
                ));
            }
        }
        for i in &self.inspectors {
            if i.id.trim().is_empty() || i.title.trim().is_empty() {
                return Err(invalid_manifest(
                    "contributes.inspectors entries require non-empty 'id' and 'title'",
                ));
            }
        }
        for r in &self.reactors {
            if r.id.trim().is_empty() || r.events.is_empty() {
                return Err(invalid_manifest(
                    "contributes.reactors entries require non-empty 'id' and at least one event",
                ));
            }
        }
        Ok(())
    }

    fn inferred_slots(&self) -> Vec<PluginSlot> {
        let mut slots = Vec::new();
        if !self.transforms.is_empty() {
            slots.push(PluginSlot::Transform);
        }
        if !self.commands.is_empty() {
            slots.push(PluginSlot::Command);
        }
        if !self.inspectors.is_empty() {
            slots.push(PluginSlot::Inspector);
        }
        if !self.reactors.is_empty() {
            slots.push(PluginSlot::Reactor);
        }
        slots
    }
}

/// Validated `plugin.toml` v1 manifest (`docs/data-structures.md` §2.3).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PluginManifestV1 {
    pub schema_version: u32,
    pub id: PluginId,
    pub name: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub slots: Vec<PluginSlot>,
    #[serde(flatten)]
    pub runtime: PluginRuntime,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<PluginOptionDef>,
    #[serde(default)]
    pub contributes: PluginContributes,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawRuntimeSpec {
    Name(String),
    Table(Box<RawRuntimeFields>),
}

#[derive(Deserialize)]
struct RawManifestV1 {
    #[serde(default = "default_manifest_schema_v1")]
    schema_version: u32,
    id: String,
    name: String,
    version: String,
    description: Option<String>,
    #[serde(default)]
    slots: Vec<PluginSlot>,
    runtime: Option<RawRuntimeSpec>,
    module_rel_path: Option<String>,
    fuel_limit: Option<u64>,
    memory_limit_bytes: Option<u32>,
    tier2_capable: Option<bool>,
    mode: Option<ExecMode>,
    idle_ttl_ms: Option<u64>,
    entry: Option<CrossOsEntry>,
    timeout_ms: Option<u64>,
    #[serde(default)]
    env_passthrough: Vec<String>,
    #[serde(default)]
    scopes: Vec<ExecScope>,
    #[serde(default)]
    options: Vec<PluginOptionDef>,
    #[serde(default)]
    contributes: PluginContributes,
}

fn default_manifest_schema_v1() -> u32 {
    PLUGIN_MANIFEST_SCHEMA_V1
}

impl RawManifestV1 {
    fn into_validated(self) -> Result<PluginManifestV1, CoreError> {
        if self.schema_version != PLUGIN_MANIFEST_SCHEMA_V1 {
            return Err(invalid_manifest(format!(
                "unsupported plugin.toml schema_version {} (expected {PLUGIN_MANIFEST_SCHEMA_V1})",
                self.schema_version
            )));
        }
        let id = PluginId::parse(&self.id)?;
        if self.name.trim().is_empty() {
            return Err(invalid_manifest("plugin 'name' cannot be empty"));
        }
        if self.version.trim().is_empty() {
            return Err(invalid_manifest("plugin 'version' cannot be empty"));
        }

        let runtime = match self.runtime {
            Some(RawRuntimeSpec::Name(kind)) => RawRuntimeFields {
                runtime: Some(kind),
                module_rel_path: self.module_rel_path,
                fuel_limit: self.fuel_limit,
                memory_limit_bytes: self.memory_limit_bytes,
                tier2_capable: self.tier2_capable,
                mode: self.mode,
                idle_ttl_ms: self.idle_ttl_ms,
                entry: self.entry,
                timeout_ms: self.timeout_ms,
                env_passthrough: self.env_passthrough,
                scopes: self.scopes,
            }
            .into_plugin_runtime(None)?,
            Some(RawRuntimeSpec::Table(mut table)) => {
                if table.module_rel_path.is_none() {
                    table.module_rel_path = self.module_rel_path;
                }
                if table.fuel_limit.is_none() {
                    table.fuel_limit = self.fuel_limit;
                }
                if table.memory_limit_bytes.is_none() {
                    table.memory_limit_bytes = self.memory_limit_bytes;
                }
                if table.mode.is_none() {
                    table.mode = self.mode;
                }
                if table.idle_ttl_ms.is_none() {
                    table.idle_ttl_ms = self.idle_ttl_ms;
                }
                if table.entry.is_none() {
                    table.entry = self.entry;
                }
                if table.timeout_ms.is_none() {
                    table.timeout_ms = self.timeout_ms;
                }
                if table.env_passthrough.is_empty() {
                    table.env_passthrough = self.env_passthrough;
                }
                if table.scopes.is_empty() {
                    table.scopes = self.scopes;
                }
                table.into_plugin_runtime(self.tier2_capable)?
            }
            None => {
                return Err(invalid_manifest(
                    "missing required 'runtime' field in plugin.toml",
                ))
            }
        };

        self.contributes.validate()?;

        let raw_slots = if self.slots.is_empty() {
            self.contributes.inferred_slots()
        } else {
            self.slots
        };
        if raw_slots.is_empty() {
            return Err(invalid_manifest(
                "plugin.toml must declare at least one slot in 'slots' or 'contributes'",
            ));
        }
        let mut seen_slots = BTreeSet::new();
        let mut slots = Vec::with_capacity(raw_slots.len());
        for slot in raw_slots {
            if seen_slots.insert(slot) {
                slots.push(slot);
            }
        }
        for req_slot in self.contributes.inferred_slots() {
            if !seen_slots.contains(&req_slot) {
                return Err(invalid_manifest(format!(
                    "contributes section uses '{}' slot, which is missing from declared 'slots'",
                    req_slot.as_str()
                )));
            }
        }

        let mut seen_opts = BTreeSet::new();
        for opt in &self.options {
            opt.validate()?;
            if !seen_opts.insert(opt.key.clone()) {
                return Err(invalid_manifest(format!(
                    "duplicate option key '{}' in plugin.toml",
                    opt.key
                )));
            }
        }

        Ok(PluginManifestV1 {
            schema_version: self.schema_version,
            id,
            name: self.name,
            version: self.version,
            description: self.description,
            slots,
            runtime,
            options: self.options,
            contributes: self.contributes,
        })
    }
}

impl<'de> Deserialize<'de> for PluginManifestV1 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawManifestV1::deserialize(deserializer)?;
        raw.into_validated()
            .map_err(|e| de::Error::custom(e.message().to_string()))
    }
}

impl PluginManifestV1 {
    /// Parse and validate a `plugin.toml` UTF-8 string, mapping all syntax and contract errors to
    /// `ErrorCode::PluginInvalidManifest` (exit code `2`, HTTP `400`).
    pub fn from_toml_str(raw_toml: &str) -> Result<Self, CoreError> {
        let raw: RawManifestV1 = toml::from_str(raw_toml)
            .map_err(|e| invalid_manifest(format!("failed to parse plugin.toml: {e}")))?;
        raw.into_validated()
    }

    pub const fn tier2_capable(&self) -> bool {
        self.runtime.tier2_capable()
    }

    pub fn actor_tag(&self) -> String {
        self.id.actor_tag()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GutterAnnotation {
    pub line: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KvEntry {
    pub key: String,
    pub value: String,
}

/// Safe declarative UI views (`SEC-10`, `docs/data-structures.md` §2.3).
/// Rendered exclusively by the host's sanitized Markdown / Pele SVG / diff / text components;
/// raw DOM or script injection is unrepresentable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeclarativeView {
    Markdown {
        markdown: String,
    },
    Mermaid {
        source: String,
    },
    Diff {
        before: String,
        after: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_label: Option<String>,
    },
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Kv {
        items: Vec<KvEntry>,
    },
    Code {
        lang: String,
        code: String,
    },
}

/// Six declarative output primitives permitted from plugins (`docs/data-structures.md` §2.3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginResult {
    Noop,
    Toast {
        level: ToastLevel,
        message: String,
    },
    ReplaceContent {
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
    },
    InsertBlock {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        buffer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_block_id: Option<String>,
        lang: String,
        content: String,
    },
    Gutter {
        annotations: Vec<GutterAnnotation>,
    },
    View {
        title: String,
        view: DeclarativeView,
    },
}

impl PluginResult {
    /// Decode UTF-8 JSON bytes produced by a WASM or `exec` plugin into a typed `PluginResult`,
    /// returning `ErrorCode::PluginExecutionFailed` (exit `7`) on malformed output.
    pub fn from_json_bytes(raw: &[u8]) -> Result<Self, CoreError> {
        let text = core::str::from_utf8(raw).map_err(|e| {
            CoreError::new(
                ErrorCode::PluginExecutionFailed,
                format!("plugin emitted non-UTF-8 response bytes: {e}"),
                "Ensure plugin outputs valid UTF-8 PluginResult JSON",
            )
        })?;
        serde_json::from_str::<Self>(text).map_err(|e| {
            CoreError::new(
                ErrorCode::PluginExecutionFailed,
                format!("plugin emitted invalid PluginResult JSON: {e}"),
                "Ensure plugin output matches one of the 6 PluginResult variants",
            )
        })
    }

    pub fn to_json_vec(&self) -> Result<Vec<u8>, CoreError> {
        serde_json::to_vec(self).map_err(|e| {
            CoreError::new(
                ErrorCode::PluginExecutionFailed,
                format!("failed to serialize PluginResult: {e}"),
                "Inspect PluginResult fields",
            )
        })
    }

    /// Enforce slot-level side-effect and zero-byte safety fuses (`docs/interface-contracts.md` §2.4).
    pub fn validate_for_slot(&self, slot: PluginSlot, non_empty_input: bool) -> Result<(), CoreError> {
        match (slot, self) {
            (PluginSlot::Transform, Self::ReplaceContent { content, .. })
                if non_empty_input && content.is_empty() =>
            {
                Err(CoreError::new(
                    ErrorCode::PluginExecutionFailed,
                    "transform plugin returned 0-byte content for non-empty input (zero-byte fuse)",
                    "Original block was left unmodified; inspect plugin logic",
                ))
            }
            (PluginSlot::Inspector, Self::ReplaceContent { .. } | Self::InsertBlock { .. }) => {
                Err(CoreError::new(
                    ErrorCode::PluginExecutionFailed,
                    "inspector plugin is read-only and cannot mutate or insert blocks",
                    "Use 'command' or 'transform' slot for write operations",
                ))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_id_enforces_regex_bounds_and_actor_tag() {
        let ok_min = PluginId::parse("a0").unwrap();
        assert_eq!(ok_min.as_str(), "a0");
        assert_eq!(ok_min.actor_tag(), "plugin:a0");

        let id_40 = format!("p{}", "a_b-9".repeat(7) + "xyz1");
        assert_eq!(id_40.len(), 40);
        let ok_max = PluginId::parse(&id_40).unwrap();
        assert_eq!(ok_max.actor_tag(), format!("plugin:{id_40}"));

        let invalid_cases = [
            "",
            "a",                             // < 2 chars
            &format!("p{}", "a".repeat(40)), // 41 chars (> 40)
            "-bad",                          // starts with '-'
            "_bad",                          // starts with '_'
            "BadUpper",                      // uppercase forbidden
            "bad.dot",                       // '.' forbidden
            "bad/slash",                     // '/' forbidden
            "bad space",                     // whitespace forbidden
            "插件",                          // non-ASCII forbidden
        ];
        for bad in invalid_cases {
            let err = PluginId::parse(bad).expect_err(bad);
            assert_eq!(err.code(), ErrorCode::PluginInvalidManifest);
            assert_eq!(err.code().exit_code(), 2);
            assert_eq!(err.code().http_status(), 400);
        }
    }

    #[test]
    fn wasm_manifest_parses_with_defaults_and_tier2_capability() {
        let toml = r#"
            schema_version = 1
            id = "calc-inline"
            name = "Inline Math & JSON Sorter"
            version = "0.1.0"
            slots = ["transform", "inspector"]
            runtime = "wasm"
            module_rel_path = "dist/guest_calc.wasm"
            tier2_capable = true

            [[options]]
            key = "precision"
            type = "number"
            default = 4

            [[options]]
            key = "api_token"
            kind = "secret"
            required = false

            [[contributes.transforms]]
            id = "sort-json"
            title = "Sort JSON Keys"
            languages = ["json"]

            [[contributes.inspectors]]
            id = "math-gutter"
            title = "Evaluate Expressions"
            languages = ["text", "markdown"]
        "#;

        let manifest = PluginManifestV1::from_toml_str(toml).unwrap();
        assert_eq!(manifest.schema_version, PLUGIN_MANIFEST_SCHEMA_V1);
        assert_eq!(manifest.id.as_str(), "calc-inline");
        assert_eq!(manifest.actor_tag(), "plugin:calc-inline");
        assert!(manifest.tier2_capable());
        assert_eq!(manifest.slots, vec![PluginSlot::Transform, PluginSlot::Inspector]);
        assert_eq!(
            manifest.runtime,
            PluginRuntime::Wasm {
                module_rel_path: "dist/guest_calc.wasm".to_string(),
                fuel_limit: DEFAULT_WASM_FUEL_LIMIT,
                memory_limit_bytes: DEFAULT_WASM_MEMORY_LIMIT_BYTES,
                tier2_capable: true,
            }
        );
        assert_eq!(manifest.options.len(), 2);

        let json = serde_json::to_string(&manifest).unwrap();
        let roundtrip: PluginManifestV1 = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip, manifest);
    }

    #[test]
    fn exec_manifest_parses_launcher_and_per_os_entries_with_tier2_always_false() {
        let launcher_toml = r#"
            schema_version = 1
            id = "py-linter"
            name = "Python Helper"
            version = "0.2.0"
            slots = ["command", "reactor"]
            runtime = "exec"
            mode = "worker"
            idle_ttl_ms = 120000
            timeout_ms = 8000
            env_passthrough = ["OPENAI_API_KEY"]
            scopes = ["block_read", "block_write"]

            [entry]
            launcher = "python"
            script = "scripts/worker.py"
            args = ["-u"]

            [[contributes.commands]]
            id = "summarize"
            title = "Summarize Block"
            languages = ["markdown"]

            [[contributes.reactors]]
            id = "on-save"
            events = ["block.saved", "clip.received"]
        "#;

        let m1 = PluginManifestV1::from_toml_str(launcher_toml).unwrap();
        assert!(!m1.tier2_capable());
        assert_eq!(
            m1.runtime,
            PluginRuntime::Exec {
                mode: ExecMode::Worker { idle_ttl_ms: 120_000 },
                entry: CrossOsEntry::Launcher {
                    launcher: ExecLauncher::Python,
                    script: "scripts/worker.py".to_string(),
                    args: vec!["-u".to_string()],
                },
                timeout_ms: 8_000,
                env_passthrough: vec!["OPENAI_API_KEY".to_string()],
                scopes: vec![ExecScope::BlockRead, ExecScope::BlockWrite],
            }
        );

        let per_os_toml = r#"
            id = "native-fmt"
            name = "Native Helper"
            version = "1.0.0"
            slots = ["transform"]

            [runtime]
            type = "exec"
            mode = "oneshot"
            entry = { unix = "bin/helper-unix", windows = "bin/helper-win.exe" }
        "#;
        let m2 = PluginManifestV1::from_toml_str(per_os_toml).unwrap();
        assert!(!m2.tier2_capable());
        assert!(matches!(
            m2.runtime,
            PluginRuntime::Exec {
                mode: ExecMode::Oneshot,
                entry: CrossOsEntry::PerOs { .. },
                timeout_ms: DEFAULT_EXEC_TIMEOUT_MS,
                ..
            }
        ));
    }

    #[test]
    fn exec_with_tier2_capable_true_is_rejected_in_toml_and_json() {
        let top_level_toml = r#"
            schema_version = 1
            id = "illegal-exec"
            name = "Illegal Exec"
            version = "0.1.0"
            slots = ["command"]
            runtime = "exec"
            tier2_capable = true

            [entry]
            launcher = "python"
            script = "main.py"
        "#;
        let err1 = PluginManifestV1::from_toml_str(top_level_toml).unwrap_err();
        assert_eq!(err1.code(), ErrorCode::PluginInvalidManifest);
        assert!(err1.message().contains("tier2_capable"));

        let nested_toml = r#"
            schema_version = 1
            id = "illegal-exec-nested"
            name = "Illegal Exec Nested"
            version = "0.1.0"
            slots = ["command"]

            [runtime]
            type = "exec"
            tier2_capable = true
            entry = { launcher = "node", script = "index.mjs" }
        "#;
        let err2 = PluginManifestV1::from_toml_str(nested_toml).unwrap_err();
        assert_eq!(err2.code(), ErrorCode::PluginInvalidManifest);

        let raw_json = serde_json::json!({
            "runtime": "exec",
            "mode": "oneshot",
            "tier2_capable": true,
            "entry": { "launcher": "python", "script": "main.py" }
        });
        assert!(serde_json::from_value::<PluginRuntime>(raw_json).is_err());
    }

    #[test]
    fn path_traversal_absolute_paths_and_batch_scripts_are_rejected() {
        let bad_paths = [
            "../escape.py",
            "sub/../../escape.py",
            r"sub\..\escape.exe",
            "..",
            ".",
            "dir/",
            "/usr/local/bin/tool",
            r"\Windows\System32\cmd.exe",
            r"\\evil-smb\share\payload.exe",
            r"C:\Windows\System32\calc.exe",
            "C:relative.exe",
            "~/scripts/run.py",
            "run.bat",
            "RUN.CMD",
            "bin/ wrapper.bat. ",
            "bin/sneaky.cmd...",
            "cmd",
            "cmd.exe",
            "sub/CMD.EXE",
        ];

        for bad in bad_paths {
            let err = CrossOsEntry::launcher(ExecLauncher::Native, bad, Vec::new()).expect_err(bad);
            assert_eq!(err.code(), ErrorCode::PluginInvalidManifest);

            let err_win = CrossOsEntry::per_os("bin/ok-unix", bad, Vec::new()).expect_err(bad);
            assert_eq!(err_win.code(), ErrorCode::PluginInvalidManifest);

            let toml = format!(
                r#"
                id = "bad-path"
                name = "Bad Path"
                version = "0.1.0"
                slots = ["transform"]
                runtime = "wasm"
                module_rel_path = {bad:?}
                "#
            );
            let m_err = PluginManifestV1::from_toml_str(&toml).expect_err(bad);
            assert_eq!(m_err.code(), ErrorCode::PluginInvalidManifest);
        }
    }

    #[test]
    fn resource_bounds_schema_version_and_secret_defaults_are_enforced() {
        let bad_schema = r#"
            schema_version = 2
            id = "future-mod"
            name = "Future"
            version = "0.1.0"
            slots = ["command"]
            runtime = "wasm"
            module_rel_path = "mod.wasm"
        "#;
        assert_eq!(
            PluginManifestV1::from_toml_str(bad_schema).unwrap_err().code(),
            ErrorCode::PluginInvalidManifest
        );

        let excessive_mem = r#"
            id = "mem-bomb"
            name = "Mem"
            version = "0.1.0"
            slots = ["command"]
            runtime = "wasm"
            module_rel_path = "mod.wasm"
            memory_limit_bytes = 67108864
        "#;
        assert_eq!(
            PluginManifestV1::from_toml_str(excessive_mem).unwrap_err().code(),
            ErrorCode::PluginInvalidManifest
        );

        let secret_with_default = r#"
            id = "leak-opt"
            name = "Leak"
            version = "0.1.0"
            slots = ["command"]
            runtime = "wasm"
            module_rel_path = "mod.wasm"

            [[options]]
            key = "api_key"
            kind = "secret"
            default = "sk-live-123"
        "#;
        assert_eq!(
            PluginManifestV1::from_toml_str(secret_with_default)
                .unwrap_err()
                .code(),
            ErrorCode::PluginInvalidManifest
        );
    }

    #[test]
    fn all_six_plugin_results_and_declarative_views_roundtrip_and_enforce_slot_fuses() {
        let results = vec![
            PluginResult::Noop,
            PluginResult::Toast {
                level: ToastLevel::Info,
                message: "Formatted 12 keys".to_string(),
            },
            PluginResult::ReplaceContent {
                content: "{\n  \"a\": 1\n}".to_string(),
                lang: Some("json".to_string()),
            },
            PluginResult::InsertBlock {
                buffer: Some("scratch".to_string()),
                after_block_id: Some("01JDF8Z9X4K7M2N5P8Q1R3S6T9".to_string()),
                lang: "markdown".to_string(),
                content: "# Generated".to_string(),
            },
            PluginResult::Gutter {
                annotations: vec![GutterAnnotation {
                    line: 3,
                    text: "= 42".to_string(),
                    copy: Some("42".to_string()),
                }],
            },
            PluginResult::View {
                title: "Markdown Preview".to_string(),
                view: DeclarativeView::Markdown {
                    markdown: "**safe**".to_string(),
                },
            },
            PluginResult::View {
                title: "Diagram".to_string(),
                view: DeclarativeView::Mermaid {
                    source: "graph LR; A-->B".to_string(),
                },
            },
            PluginResult::View {
                title: "Patch".to_string(),
                view: DeclarativeView::Diff {
                    before: "old".to_string(),
                    after: "new".to_string(),
                    before_label: Some("before".to_string()),
                    after_label: None,
                },
            },
            PluginResult::View {
                title: "Rows".to_string(),
                view: DeclarativeView::Table {
                    columns: vec!["k".to_string(), "v".to_string()],
                    rows: vec![vec!["1".to_string(), "one".to_string()]],
                },
            },
            PluginResult::View {
                title: "Decoded JWT".to_string(),
                view: DeclarativeView::Kv {
                    items: vec![KvEntry {
                        key: "sub".to_string(),
                        value: "123456".to_string(),
                    }],
                },
            },
            PluginResult::View {
                title: "Expanded SQL".to_string(),
                view: DeclarativeView::Code {
                    lang: "sql".to_string(),
                    code: "SELECT 1;".to_string(),
                },
            },
        ];

        for item in &results {
            let bytes = item.to_json_vec().unwrap();
            let decoded = PluginResult::from_json_bytes(&bytes).unwrap();
            assert_eq!(&decoded, item);
        }

        // Zero-byte fuse on Transform slot
        let empty_replace = PluginResult::ReplaceContent {
            content: String::new(),
            lang: None,
        };
        assert_eq!(
            empty_replace
                .validate_for_slot(PluginSlot::Transform, true)
                .unwrap_err()
                .code(),
            ErrorCode::PluginExecutionFailed
        );
        assert!(empty_replace
            .validate_for_slot(PluginSlot::Transform, false)
            .is_ok());

        // Read-only Inspector fuse
        assert_eq!(
            results[2]
                .validate_for_slot(PluginSlot::Inspector, true)
                .unwrap_err()
                .code(),
            ErrorCode::PluginExecutionFailed
        );

        // Malformed JSON -> PLUGIN_EXECUTION_FAILED (exit 7)
        let bad = PluginResult::from_json_bytes(b"{\"kind\":\"inject_dom\"}").unwrap_err();
        assert_eq!(bad.code(), ErrorCode::PluginExecutionFailed);
        assert_eq!(bad.code().exit_code(), 7);

        // ABI u64 pointer/length packing
        let packed = pack_abi_ptr_len(0x0010_2030, 4096);
        assert_eq!(unpack_abi_ptr_len(packed), (0x0010_2030, 4096));
    }
}
