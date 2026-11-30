//! Daemon & CLI zero-import `wasmi 2.0.3` Core WASM plugin host and lazy manifest registry (`M5-P2`, D10).
//!
//! SSOT references:
//! - `docs/architecture-proposal.md` §5.7 & §7 (`M5-P2`)
//! - `docs/data-structures.md` §2.3 (Core WASM 3-Export ABI v1) & §4.1 (`plugins` directory)
//! - `docs/interface-contracts.md` §1 (`PLUGIN_*`), §2.3 (`mynote ext`), §3.2 (`/v1/local/plugins*`)
//! - `docs/eval-framework.md` §5 (`INV-PLUGIN-ZERO-IMPORT`, `INV-PLUGIN-RESOURCE-BOUND`)
//! - `docs/spikes/s-plugin-1-wasmi.md` (`std + validate + portable-dispatch`, `StoreLimits`, 0-byte sentinel)

use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::plugin::{
    unpack_abi_ptr_len, validate_plugin_rel_path, PluginContributes, PluginId, PluginManifestV1,
    PluginOptionDef, PluginOptionKind, PluginResult, PluginRuntime, PluginSlot, MAX_WASM_FUEL_LIMIT,
    MAX_WASM_MEMORY_LIMIT_BYTES, PLUGIN_WASM_ABI_VERSION, WASM_PAGE_BYTES,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;
use wasmi::{
    CompilationMode, Config, Engine, Error as WasmiError, ExternType, Instance, Memory, Module, Store,
    StoreLimits, StoreLimitsBuilder, TrapCode, ValType,
};

const ZERO_LEN_SENTINEL_PTR: u32 = 1;
const MANIFEST_HINT: &str =
    "Inspect plugin.toml and module exports (docs/data-structures.md §2.3: zero imports, ABI v1)";
const RESOURCE_HINT: &str =
    "Original block was left unmodified; reduce input size or check plugin fuel_limit / memory_limit_bytes";
const EXEC_HINT: &str = "Original block was left unmodified; inspect plugin output and error details";

fn invalid_manifest(msg: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::PluginInvalidManifest, msg, MANIFEST_HINT)
}

fn resource_exceeded(msg: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::PluginResourceExceeded, msg, RESOURCE_HINT)
}

fn execution_failed(msg: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::PluginExecutionFailed, msg, EXEC_HINT)
}

/// Resolve the local plugin directory (`docs/data-structures.md` §4.1):
/// 1. `MYNOTE_PLUGINS_DIR` environment variable override when set and non-empty;
/// 2. Windows: `%LOCALAPPDATA%\mynote\plugins` (fallback `%USERPROFILE%\AppData\Local\mynote\plugins`);
/// 3. Unix (`macOS` / `Linux`): `${XDG_CONFIG_HOME:-~/.config}/mynote/plugins`.
pub fn default_plugins_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_PLUGINS_DIR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            if !local_app_data.trim().is_empty() {
                return Some(PathBuf::from(local_app_data).join("mynote").join("plugins"));
            }
        }
        if let Ok(user_profile) = std::env::var("USERPROFILE") {
            if !user_profile.trim().is_empty() {
                return Some(
                    PathBuf::from(user_profile)
                        .join("AppData")
                        .join("Local")
                        .join("mynote")
                        .join("plugins"),
                );
            }
        }
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return Some(PathBuf::from(xdg).join("mynote").join("plugins"));
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return Some(PathBuf::from(xdg).join("mynote").join("plugins"));
            }
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.trim().is_empty())
            .map(|h| PathBuf::from(h).join(".config").join("mynote").join("plugins"))
    }
}

#[derive(Clone, Debug)]
pub struct DiscoveredPlugin {
    pub manifest: PluginManifestV1,
    pub plugin_dir: PathBuf,
    pub manifest_path: PathBuf,
    pub wasm_size_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDiagnostic {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
    pub manifest_path: String,
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginSummaryDto {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub runtime: String,
    pub tier2_capable: bool,
    pub slots: Vec<PluginSlot>,
    pub contributes: PluginContributes,
    #[serde(default)]
    pub options: Vec<PluginOptionDef>,
    #[serde(default)]
    pub configured_secrets: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wasm_size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_limit_bytes: Option<u32>,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginDetailDto {
    pub summary: PluginSummaryDto,
    pub manifest_path: String,
    pub options_view: mynote_store::PluginOptionsViewDto,
    pub usage_examples: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reactor_stats: Option<crate::exec_host::ReactorPluginStats>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginUninstallReport {
    pub plugin_id: String,
    pub removed_dir: String,
    pub purged_config: bool,
}

impl PluginSummaryDto {
    pub fn from_discovered(item: &DiscoveredPlugin) -> Self {
        Self::from_discovered_with_data_dir(item, None)
    }

    pub fn from_discovered_with_data_dir(item: &DiscoveredPlugin, data_dir: Option<&Path>) -> Self {
        let safe_options: Vec<PluginOptionDef> = item
            .manifest
            .options
            .iter()
            .map(|opt| {
                let mut clean = opt.clone();
                if clean.kind == PluginOptionKind::Secret {
                    clean.default = None;
                }
                clean
            })
            .collect();
        let configured_secrets = data_dir
            .and_then(|dir| mynote_store::configured_plugin_secrets(dir, &item.manifest).ok())
            .unwrap_or_default();
        let (memory_limit_bytes, scopes) = match &item.manifest.runtime {
            PluginRuntime::Wasm {
                memory_limit_bytes, ..
            } => (Some(*memory_limit_bytes), Vec::new()),
            PluginRuntime::Exec { scopes, .. } => (
                None,
                scopes.iter().map(|s| s.as_colon_str().to_string()).collect(),
            ),
        };
        Self {
            id: item.manifest.id.to_string(),
            name: item.manifest.name.clone(),
            version: item.manifest.version.clone(),
            description: item.manifest.description.clone(),
            runtime: item.manifest.runtime.kind_str().to_string(),
            tier2_capable: item.manifest.tier2_capable(),
            slots: item.manifest.slots.clone(),
            contributes: item.manifest.contributes.clone(),
            options: safe_options,
            configured_secrets,
            scopes,
            plugin_dir: Some(item.plugin_dir.display().to_string()),
            wasm_size_bytes: item.wasm_size_bytes,
            memory_limit_bytes,
            status: "valid".to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PluginDiscoveryReport {
    pub plugins_dir: Option<String>,
    pub plugins: Vec<PluginSummaryDto>,
    pub errors: Vec<PluginDiagnostic>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reactor_stats: BTreeMap<String, crate::exec_host::ReactorPluginStats>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmInvokeRequest {
    pub plugin_id: String,
    pub slot: PluginSlot,
    pub action: String,
    pub content: String,
    pub lang: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buffer_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<serde_json::Value>,
    pub args: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug)]
pub struct WasmInvokeOutcome {
    pub result: PluginResult,
    pub fuel_consumed: u64,
    pub final_memory_bytes: usize,
    pub cache_hit: bool,
    pub exec_pid: Option<u32>,
    pub reused_worker: Option<bool>,
}

#[derive(Serialize)]
struct GuestInvokeEnvelope<'a> {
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

#[derive(Clone)]
struct CachedWasmModule {
    mtime_ns: Option<u128>,
    size: u64,
    blake3_hash: [u8; 32],
    module: Module,
}

struct StoreState {
    limits: StoreLimits,
}

/// Lazy zero-import `wasmi 2.0.3` + Level 1 `exec` dual-runtime host and manifest registry.
///
/// Startup overhead when no plugin is invoked is strictly `O(1)` (`OnceLock::new()` + empty `Mutex`),
/// performing zero directory scans, zero `wasmi::Engine` allocations, and zero subprocess spawns
/// until first plugin access.
pub struct WasmPluginHost {
    plugins_dir_override: Option<PathBuf>,
    data_dir_override: Option<PathBuf>,
    engine: OnceLock<Engine>,
    module_cache: Mutex<HashMap<PathBuf, CachedWasmModule>>,
    cached_device_id: Mutex<Option<(PathBuf, String)>>,
    options_lock: Mutex<()>,
    instantiation_count: AtomicUsize,
    compilation_count: AtomicUsize,
    exec_host: crate::exec_host::ExecPluginHost,
}

impl Default for WasmPluginHost {
    fn default() -> Self {
        Self::new()
    }
}

/// Invocation parameters for [`WasmPluginHost::invoke_installed_plugin`].
#[derive(Debug, Clone)]
pub struct InstalledInvokeParams<'a> {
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
    pub caller_args: &'a BTreeMap<String, serde_json::Value>,
}

impl WasmPluginHost {
    pub fn new() -> Self {
        Self {
            plugins_dir_override: None,
            data_dir_override: None,
            engine: OnceLock::new(),
            module_cache: Mutex::new(HashMap::new()),
            cached_device_id: Mutex::new(None),
            options_lock: Mutex::new(()),
            instantiation_count: AtomicUsize::new(0),
            compilation_count: AtomicUsize::new(0),
            exec_host: crate::exec_host::ExecPluginHost::new(),
        }
    }

    pub fn with_plugins_dir(dir: PathBuf) -> Self {
        Self {
            plugins_dir_override: Some(dir),
            data_dir_override: None,
            engine: OnceLock::new(),
            module_cache: Mutex::new(HashMap::new()),
            cached_device_id: Mutex::new(None),
            options_lock: Mutex::new(()),
            instantiation_count: AtomicUsize::new(0),
            compilation_count: AtomicUsize::new(0),
            exec_host: crate::exec_host::ExecPluginHost::new(),
        }
    }

    pub fn with_data_dir(data_dir: PathBuf) -> Self {
        Self {
            plugins_dir_override: None,
            data_dir_override: Some(data_dir),
            engine: OnceLock::new(),
            module_cache: Mutex::new(HashMap::new()),
            cached_device_id: Mutex::new(None),
            options_lock: Mutex::new(()),
            instantiation_count: AtomicUsize::new(0),
            compilation_count: AtomicUsize::new(0),
            exec_host: crate::exec_host::ExecPluginHost::new(),
        }
    }

    pub fn with_plugins_and_data_dir(plugins_dir: Option<PathBuf>, data_dir: PathBuf) -> Self {
        Self {
            plugins_dir_override: plugins_dir,
            data_dir_override: Some(data_dir),
            engine: OnceLock::new(),
            module_cache: Mutex::new(HashMap::new()),
            cached_device_id: Mutex::new(None),
            options_lock: Mutex::new(()),
            instantiation_count: AtomicUsize::new(0),
            compilation_count: AtomicUsize::new(0),
            exec_host: crate::exec_host::ExecPluginHost::new(),
        }
    }

    pub fn plugins_dir(&self) -> Option<PathBuf> {
        self.plugins_dir_override.clone().or_else(default_plugins_dir)
    }

    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir_override.as_deref()
    }

    pub fn effective_data_dir(&self) -> Option<PathBuf> {
        self.data_dir_override.clone().or_else(|| {
            std::env::var("MYNOTE_DATA_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
        })
    }

    pub fn instantiation_count(&self) -> usize {
        self.instantiation_count.load(Ordering::SeqCst)
    }

    pub fn compilation_count(&self) -> usize {
        self.compilation_count.load(Ordering::SeqCst)
    }

    pub fn exec_spawn_count(&self) -> usize {
        self.exec_host.spawn_count()
    }

    pub fn exec_invocation_count(&self) -> usize {
        self.exec_host.invocation_count()
    }

    pub fn active_exec_worker_count(&self) -> usize {
        self.exec_host.active_worker_count()
    }

    pub fn reactor_stats(&self, plugin_id: &str) -> crate::exec_host::ReactorPluginStats {
        self.exec_host.reactor_limiter().stats_for(plugin_id)
    }

    pub fn record_reactor_error(&self, plugin_id: &PluginId, err: &CoreError) {
        self.exec_host
            .reactor_limiter()
            .record_runtime_error(plugin_id, err);
    }

    pub fn reserve_reactor_slot(&self, plugin_id: &PluginId) -> Result<(), CoreError> {
        self.exec_host.reactor_limiter().check_and_reserve(plugin_id)
    }

    pub fn record_reactor_invocation_done(&self, plugin_id: &PluginId) {
        self.exec_host
            .reactor_limiter()
            .record_invocation_completed(plugin_id);
    }

    fn resolve_cached_device_id(&self, data_dir: Option<&Path>) -> Option<String> {
        let dir = data_dir?;
        {
            let guard = self.cached_device_id.lock().unwrap();
            if let Some((cached_dir, cached_id)) = guard.as_ref() {
                if cached_dir == dir {
                    return Some(cached_id.clone());
                }
            }
        }
        let dev_id = mynote_store::LocalStore::read_device_id_if_initialized(dir)?.to_string();
        *self.cached_device_id.lock().unwrap() = Some((dir.to_path_buf(), dev_id.clone()));
        Some(dev_id)
    }

    pub fn shutdown(&self) {
        self.exec_host.shutdown();
    }

    pub fn is_engine_initialized(&self) -> bool {
        self.engine.get().is_some()
    }

    fn engine(&self) -> &Engine {
        self.engine.get_or_init(|| {
            let mut config = Config::default();
            config.consume_fuel(true);
            config.wasm_multi_memory(false);
            config.compilation_mode(CompilationMode::LazyTranslation);
            Engine::new(&config)
        })
    }

    /// Parse, validate, and statically gate a Core WASM module BEFORE instantiation (`INV-PLUGIN-ZERO-IMPORT`):
    /// 1. Validates WebAssembly binary structure (`wasm_multi_memory(false)` rejects multi-memory);
    /// 2. Hard-asserts `module.imports().len() == 0` BEFORE any `Store` or `Instance` is constructed;
    /// 3. Verifies required Core WASM 3-Export ABI v1 export signatures (`memory`, `mynote_abi_version`,
    ///    `mynote_alloc`, `mynote_invoke`, and optional `mynote_dealloc`).
    pub fn compile_and_verify_zero_import(&self, wasm_bytes: &[u8]) -> Result<Module, CoreError> {
        let engine = self.engine();
        self.compilation_count.fetch_add(1, Ordering::SeqCst);
        let module = Module::new(engine, wasm_bytes)
            .map_err(|e| invalid_manifest(format!("WASM bytecode validation failed: {e}")))?;

        let import_count = module.imports().len();
        if import_count != 0 {
            let sample: Vec<String> = module
                .imports()
                .take(8)
                .map(|imp| format!("{}::{}", imp.module(), imp.name()))
                .collect();
            return Err(invalid_manifest(format!(
                "INV-PLUGIN-ZERO-IMPORT violated: WASM module declares {import_count} forbidden import(s): [{}]",
                sample.join(", ")
            )));
        }

        let mut has_memory = false;
        let mut has_abi_ver = false;
        let mut has_alloc = false;
        let mut has_invoke = false;

        for exp in module.exports() {
            match exp.name() {
                "memory" => match exp.ty() {
                    ExternType::Memory(_) => has_memory = true,
                    other => {
                        return Err(invalid_manifest(format!(
                            "export 'memory' must be a linear memory, got {other:?}"
                        )));
                    }
                },
                "mynote_abi_version" => match exp.ty() {
                    ExternType::Func(ft) if ft.params().is_empty() && ft.results() == [ValType::I32] => {
                        has_abi_ver = true;
                    }
                    _ => {
                        return Err(invalid_manifest(
                            "export 'mynote_abi_version' must have signature () -> i32",
                        ));
                    }
                },
                "mynote_alloc" => match exp.ty() {
                    ExternType::Func(ft)
                        if ft.params() == [ValType::I32] && ft.results() == [ValType::I32] =>
                    {
                        has_alloc = true;
                    }
                    _ => {
                        return Err(invalid_manifest(
                            "export 'mynote_alloc' must have signature (i32) -> i32",
                        ));
                    }
                },
                "mynote_invoke" => match exp.ty() {
                    ExternType::Func(ft)
                        if ft.params() == [ValType::I32, ValType::I32] && ft.results() == [ValType::I64] =>
                    {
                        has_invoke = true;
                    }
                    _ => {
                        return Err(invalid_manifest(
                            "export 'mynote_invoke' must have signature (i32, i32) -> i64",
                        ));
                    }
                },
                "mynote_dealloc" => match exp.ty() {
                    ExternType::Func(ft)
                        if ft.params() == [ValType::I32, ValType::I32] && ft.results().is_empty() => {}
                    _ => {
                        return Err(invalid_manifest(
                            "optional export 'mynote_dealloc' must have signature (i32, i32) -> ()",
                        ));
                    }
                },
                _ => {}
            }
        }

        if !has_memory || !has_abi_ver || !has_alloc || !has_invoke {
            let mut missing = Vec::new();
            if !has_memory {
                missing.push("memory");
            }
            if !has_abi_ver {
                missing.push("mynote_abi_version");
            }
            if !has_alloc {
                missing.push("mynote_alloc");
            }
            if !has_invoke {
                missing.push("mynote_invoke");
            }
            return Err(invalid_manifest(format!(
                "WASM module missing required Core WASM 3-Export ABI symbol(s): {}",
                missing.join(", ")
            )));
        }

        Ok(module)
    }

    fn validate_runtime_bounds(fuel_limit: u64, memory_limit_bytes: u32) -> Result<(), CoreError> {
        if fuel_limit == 0 || fuel_limit > MAX_WASM_FUEL_LIMIT {
            return Err(invalid_manifest(format!(
                "fuel_limit ({fuel_limit}) must be within 1..={MAX_WASM_FUEL_LIMIT}"
            )));
        }
        if !(WASM_PAGE_BYTES..=MAX_WASM_MEMORY_LIMIT_BYTES).contains(&memory_limit_bytes)
            || !memory_limit_bytes.is_multiple_of(WASM_PAGE_BYTES)
        {
            return Err(invalid_manifest(format!(
                "memory_limit_bytes ({memory_limit_bytes}) must be a 64 KiB multiple within {WASM_PAGE_BYTES}..={MAX_WASM_MEMORY_LIMIT_BYTES}"
            )));
        }
        Ok(())
    }

    fn new_bounded_store(
        &self,
        fuel_limit: u64,
        memory_limit_bytes: u32,
    ) -> Result<Store<StoreState>, CoreError> {
        Self::validate_runtime_bounds(fuel_limit, memory_limit_bytes)?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(memory_limit_bytes as usize)
            .memories(1)
            .tables(2)
            .table_elements(4_096)
            .instances(1)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(self.engine(), StoreState { limits });
        store.limiter(|state| &mut state.limits);
        store
            .set_fuel(fuel_limit)
            .map_err(|e| execution_failed(format!("wasmi set_fuel failed: {e}")))?;
        Ok(store)
    }

    fn probe_abi_version(
        &self,
        module: &Module,
        fuel_limit: u64,
        memory_limit_bytes: u32,
    ) -> Result<(), CoreError> {
        let mut store = self.new_bounded_store(fuel_limit, memory_limit_bytes)?;
        self.instantiation_count.fetch_add(1, Ordering::SeqCst);
        let instance = Instance::new(&mut store, module, &[])
            .map_err(|e| classify_wasmi_error("WASM instantiation", e))?;
        let fn_abi = instance
            .get_typed_func::<(), u32>(&store, "mynote_abi_version")
            .map_err(|e| invalid_manifest(format!("invalid 'mynote_abi_version' export: {e}")))?;
        let abi_ver = fn_abi
            .call(&mut store, ())
            .map_err(|e| classify_wasmi_error("mynote_abi_version", e))?;
        if abi_ver != PLUGIN_WASM_ABI_VERSION {
            return Err(invalid_manifest(format!(
                "unsupported WASM plugin ABI version {abi_ver} (expected {PLUGIN_WASM_ABI_VERSION})"
            )));
        }
        Ok(())
    }

    /// Resolve a `module_rel_path` inside `plugin_dir`, rejecting traversal and symlink escapes.
    pub fn resolve_safe_wasm_path(plugin_dir: &Path, module_rel_path: &str) -> Result<PathBuf, CoreError> {
        validate_plugin_rel_path("module_rel_path", module_rel_path)?;
        let canon_dir = fs::canonicalize(plugin_dir).map_err(|e| {
            invalid_manifest(format!(
                "cannot resolve plugin directory '{}': {e}",
                plugin_dir.display()
            ))
        })?;
        let candidate = plugin_dir.join(module_rel_path);
        if !candidate.exists() {
            return Err(invalid_manifest(format!(
                "WASM module '{}' not found inside '{}'",
                module_rel_path,
                plugin_dir.display()
            )));
        }
        let canon_wasm = fs::canonicalize(&candidate).map_err(|e| {
            invalid_manifest(format!(
                "cannot canonicalize WASM module '{}': {e}",
                candidate.display()
            ))
        })?;
        if !canon_wasm.starts_with(&canon_dir) || !canon_wasm.is_file() {
            return Err(invalid_manifest(format!(
                "WASM module '{}' escapes plugin directory boundary",
                module_rel_path
            )));
        }
        Ok(canon_wasm)
    }

    /// Load, validate (`INV-PLUGIN-ZERO-IMPORT` + `mynote_abi_version() == 1`), and cache a
    /// compiled `wasmi::Module` keyed by `(canonical_path, mtime_ns, size, blake3)`.
    pub fn load_cached_wasm_file(
        &self,
        wasm_path: &Path,
        fuel_limit: u64,
        memory_limit_bytes: u32,
    ) -> Result<(Module, Vec<u8>, bool), CoreError> {
        Self::validate_runtime_bounds(fuel_limit, memory_limit_bytes)?;
        let meta = fs::metadata(wasm_path).map_err(|e| {
            invalid_manifest(format!(
                "failed to stat WASM module '{}': {e}",
                wasm_path.display()
            ))
        })?;
        let size = meta.len();
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos());
        let bytes = fs::read(wasm_path).map_err(|e| {
            invalid_manifest(format!(
                "failed to read WASM module '{}': {e}",
                wasm_path.display()
            ))
        })?;
        let digest = *blake3::hash(&bytes).as_bytes();

        {
            let guard = self.module_cache.lock().unwrap();
            if let Some(entry) = guard.get(wasm_path) {
                if entry.size == size && entry.mtime_ns == mtime_ns && entry.blake3_hash == digest {
                    return Ok((entry.module.clone(), bytes, true));
                }
            }
        }

        let module = self.compile_and_verify_zero_import(&bytes)?;
        self.probe_abi_version(&module, fuel_limit, memory_limit_bytes)?;

        {
            let mut guard = self.module_cache.lock().unwrap();
            guard.insert(
                wasm_path.to_path_buf(),
                CachedWasmModule {
                    mtime_ns,
                    size,
                    blake3_hash: digest,
                    module: module.clone(),
                },
            );
        }

        Ok((module, bytes, false))
    }

    /// Directly execute raw `.wasm` bytes in a fresh bounded `Store` (used by unit & security-gate tests).
    pub fn invoke_wasm_bytes(
        &self,
        wasm_bytes: &[u8],
        fuel_limit: u64,
        memory_limit_bytes: u32,
        req: &WasmInvokeRequest,
    ) -> Result<WasmInvokeOutcome, CoreError> {
        let module = self.compile_and_verify_zero_import(wasm_bytes)?;
        self.invoke_compiled_module(&module, fuel_limit, memory_limit_bytes, req, false)
    }

    fn invoke_compiled_module(
        &self,
        module: &Module,
        fuel_limit: u64,
        memory_limit_bytes: u32,
        req: &WasmInvokeRequest,
        cache_hit: bool,
    ) -> Result<WasmInvokeOutcome, CoreError> {
        let mut store = self.new_bounded_store(fuel_limit, memory_limit_bytes)?;
        self.instantiation_count.fetch_add(1, Ordering::SeqCst);
        let instance = Instance::new(&mut store, module, &[])
            .map_err(|e| classify_wasmi_error("WASM instantiation", e))?;

        let memory: Memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| invalid_manifest("WASM module missing exported 'memory'"))?;
        let fn_abi = instance
            .get_typed_func::<(), u32>(&store, "mynote_abi_version")
            .map_err(|e| invalid_manifest(format!("invalid 'mynote_abi_version': {e}")))?;
        let fn_alloc = instance
            .get_typed_func::<u32, u32>(&store, "mynote_alloc")
            .map_err(|e| invalid_manifest(format!("invalid 'mynote_alloc': {e}")))?;
        let fn_invoke = instance
            .get_typed_func::<(u32, u32), u64>(&store, "mynote_invoke")
            .map_err(|e| invalid_manifest(format!("invalid 'mynote_invoke': {e}")))?;
        let fn_dealloc = instance
            .get_typed_func::<(u32, u32), ()>(&store, "mynote_dealloc")
            .ok();

        let abi_ver = fn_abi
            .call(&mut store, ())
            .map_err(|e| classify_wasmi_error("mynote_abi_version", e))?;
        if abi_ver != PLUGIN_WASM_ABI_VERSION {
            return Err(invalid_manifest(format!(
                "unsupported WASM plugin ABI version {abi_ver} (expected {PLUGIN_WASM_ABI_VERSION})"
            )));
        }

        let envelope = GuestInvokeEnvelope {
            v: PLUGIN_WASM_ABI_VERSION,
            plugin_id: &req.plugin_id,
            slot: req.slot,
            action: &req.action,
            content: &req.content,
            lang: &req.lang,
            block_id: req.block_id.as_deref(),
            buffer_id: req.buffer_id.as_deref(),
            event: req.event.as_ref(),
            args: &req.args,
        };
        let req_bytes = zeroize::Zeroizing::new(
            serde_json::to_vec(&envelope)
                .map_err(|e| execution_failed(format!("failed to serialize plugin request JSON: {e}")))?,
        );
        let req_len = u32::try_from(req_bytes.len())
            .map_err(|_| resource_exceeded("plugin request payload exceeds u32::MAX"))?;

        let req_ptr = if req_len == 0 {
            ZERO_LEN_SENTINEL_PTR
        } else {
            let ptr = fn_alloc
                .call(&mut store, req_len)
                .map_err(|e| classify_wasmi_error("mynote_alloc", e))?;
            if ptr == 0 {
                return Err(resource_exceeded(
                    "mynote_alloc returned null (0) for non-empty request",
                ));
            }
            let req_end = (ptr as usize)
                .checked_add(req_len as usize)
                .ok_or_else(|| execution_failed("mynote_alloc pointer + length overflowed"))?;
            let mem_len = memory.data(&store).len();
            if req_end > mem_len {
                return Err(execution_failed(format!(
                    "mynote_alloc range {}..{req_end} exceeds Guest linear memory ({mem_len} B)",
                    ptr
                )));
            }
            memory
                .write(&mut store, ptr as usize, &req_bytes)
                .map_err(|e| execution_failed(format!("Guest linear memory write out of bounds: {e}")))?;
            ptr
        };

        let packed = fn_invoke
            .call(&mut store, (req_ptr, req_len))
            .map_err(|e| classify_wasmi_error("mynote_invoke", e))?;
        let (resp_ptr, resp_len) = unpack_abi_ptr_len(packed);

        let resp_bytes = if resp_len == 0 {
            Vec::new()
        } else {
            let mem_slice = memory.data(&store);
            let start = resp_ptr as usize;
            let end = start
                .checked_add(resp_len as usize)
                .ok_or_else(|| execution_failed("plugin response pointer + length overflowed"))?;
            if end > mem_slice.len() {
                return Err(execution_failed(format!(
                    "plugin response slice {start}..{end} exceeds Guest linear memory ({} B)",
                    mem_slice.len()
                )));
            }
            mem_slice[start..end].to_vec()
        };

        if let Some(dealloc) = &fn_dealloc {
            if req_len > 0 {
                let _ = dealloc.call(&mut store, (req_ptr, req_len));
            }
            if resp_len > 0 {
                let _ = dealloc.call(&mut store, (resp_ptr, resp_len));
            }
        }

        let result = PluginResult::from_json_bytes(&resp_bytes)?;
        let non_empty_input = !req.content.is_empty();
        result.validate_for_slot(req.slot, non_empty_input)?;
        if non_empty_input
            && matches!(
                &result,
                PluginResult::ReplaceContent { content, .. } if content.is_empty()
            )
        {
            return Err(execution_failed(
                "plugin returned empty ReplaceContent for non-empty input (zero-byte fuse)",
            ));
        }

        let remaining_fuel = store.get_fuel().unwrap_or(fuel_limit);
        let fuel_consumed = fuel_limit.saturating_sub(remaining_fuel);
        let final_memory_bytes = memory.data_size(&store);

        Ok(WasmInvokeOutcome {
            result,
            fuel_consumed,
            final_memory_bytes,
            cache_hit,
            exec_pid: None,
            reused_worker: None,
        })
    }

    /// Lazily scan `<plugins_dir>/*/plugin.toml`, validating manifests and WASM zero-import / ABI v1 gates.
    pub fn discover_all(&self) -> (Vec<DiscoveredPlugin>, Vec<PluginDiagnostic>) {
        let Some(base_dir) = self.plugins_dir() else {
            return (Vec::new(), Vec::new());
        };
        if !base_dir.exists() {
            return (Vec::new(), Vec::new());
        }
        let rd = match fs::read_dir(&base_dir) {
            Ok(r) => r,
            Err(e) => {
                return (
                    Vec::new(),
                    vec![PluginDiagnostic {
                        plugin_id: None,
                        manifest_path: base_dir.display().to_string(),
                        code: ErrorCode::PluginInvalidManifest,
                        message: format!("cannot read plugins directory '{}': {e}", base_dir.display()),
                    }],
                );
            }
        };

        let mut subdirs: Vec<PathBuf> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();

        let mut valid_by_id: BTreeMap<String, DiscoveredPlugin> = BTreeMap::new();
        let mut errors = Vec::new();

        for plugin_dir in subdirs {
            let manifest_path = plugin_dir.join("plugin.toml");
            if !manifest_path.is_file() {
                continue;
            }
            match self.load_and_verify_plugin_dir(&plugin_dir, &manifest_path) {
                Ok(disc) => {
                    let id_str = disc.manifest.id.to_string();
                    if let Some(prev) = valid_by_id.get(&id_str) {
                        errors.push(PluginDiagnostic {
                            plugin_id: Some(id_str.clone()),
                            manifest_path: manifest_path.display().to_string(),
                            code: ErrorCode::PluginInvalidManifest,
                            message: format!(
                                "duplicate plugin id '{}' (already defined at '{}')",
                                id_str,
                                prev.manifest_path.display()
                            ),
                        });
                    } else {
                        valid_by_id.insert(id_str, disc);
                    }
                }
                Err((maybe_id, err)) => {
                    errors.push(PluginDiagnostic {
                        plugin_id: maybe_id,
                        manifest_path: manifest_path.display().to_string(),
                        code: err.code(),
                        message: err.message().to_string(),
                    });
                }
            }
        }

        (valid_by_id.into_values().collect(), errors)
    }

    pub fn discovery_report(&self) -> PluginDiscoveryReport {
        let dir_str = self.plugins_dir().map(|p| p.display().to_string());
        let (discovered, errors) = self.discover_all();
        let data_dir = self.effective_data_dir();
        let plugins = discovered
            .iter()
            .map(|item| PluginSummaryDto::from_discovered_with_data_dir(item, data_dir.as_deref()))
            .collect();
        let reactor_stats = self.exec_host.reactor_limiter().all_stats();
        PluginDiscoveryReport {
            plugins_dir: dir_str,
            plugins,
            errors,
            reactor_stats,
        }
    }

    pub fn inspect_installed_plugin_options(
        &self,
        raw_id: &str,
        fallback_data_dir: &Path,
    ) -> Result<mynote_store::PluginOptionsViewDto, CoreError> {
        let (manifest, _plugin_dir) = self.find_plugin_manifest(raw_id)?;
        let _guard = self.options_lock.lock().unwrap();
        let dir = self.effective_data_dir();
        let target_dir = dir.as_deref().unwrap_or(fallback_data_dir);
        mynote_store::inspect_plugin_options(target_dir, &manifest)
    }

    pub fn update_installed_plugin_options(
        &self,
        raw_id: &str,
        fallback_data_dir: &Path,
        set_values: &BTreeMap<String, serde_json::Value>,
        set_secrets: &BTreeMap<String, zeroize::Zeroizing<String>>,
        unset_keys: &[String],
    ) -> Result<mynote_store::PluginOptionsViewDto, CoreError> {
        let (manifest, _plugin_dir) = self.find_plugin_manifest(raw_id)?;
        let _guard = self.options_lock.lock().unwrap();
        let dir = self.effective_data_dir();
        let target_dir = dir.as_deref().unwrap_or(fallback_data_dir);
        mynote_store::apply_plugin_options_update(target_dir, &manifest, set_values, set_secrets, unset_keys)
    }

    fn load_and_verify_plugin_dir(
        &self,
        plugin_dir: &Path,
        manifest_path: &Path,
    ) -> Result<DiscoveredPlugin, (Option<String>, CoreError)> {
        let raw_toml = fs::read_to_string(manifest_path).map_err(|e| {
            (
                None,
                invalid_manifest(format!("failed to read '{}': {e}", manifest_path.display())),
            )
        })?;
        let manifest = PluginManifestV1::from_toml_str(&raw_toml).map_err(|e| (None, e))?;
        let pid_str = manifest.id.to_string();

        let wasm_size_bytes = match &manifest.runtime {
            PluginRuntime::Wasm {
                module_rel_path,
                fuel_limit,
                memory_limit_bytes,
                ..
            } => {
                let wasm_path = Self::resolve_safe_wasm_path(plugin_dir, module_rel_path)
                    .map_err(|e| (Some(pid_str.clone()), e))?;
                let (_module, bytes, _hit) = self
                    .load_cached_wasm_file(&wasm_path, *fuel_limit, *memory_limit_bytes)
                    .map_err(|e| (Some(pid_str.clone()), e))?;
                Some(bytes.len() as u64)
            }
            PluginRuntime::Exec { entry, .. } => {
                crate::exec_host::validate_exec_entry_files(plugin_dir, entry)
                    .map_err(|e| (Some(pid_str.clone()), e))?;
                None
            }
        };

        Ok(DiscoveredPlugin {
            manifest,
            plugin_dir: plugin_dir.to_path_buf(),
            manifest_path: manifest_path.to_path_buf(),
            wasm_size_bytes,
        })
    }

    /// Locate a specific plugin's manifest by `plugin_id` (`O(1)` fast path on `<plugins_dir>/<id>/plugin.toml`,
    /// falling back to scanning immediate subdirectories). Does NOT execute WASM yet so locked-block checks
    /// can run prior to instantiation while still surfacing `PLUGIN_INVALID_MANIFEST` on malformed manifests.
    pub fn find_plugin_manifest(&self, raw_id: &str) -> Result<(PluginManifestV1, PathBuf), CoreError> {
        let target_id = PluginId::parse(raw_id)?;
        let Some(base_dir) = self.plugins_dir() else {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!(
                    "plugin '{}' not found (no plugins directory configured)",
                    target_id
                ),
                "Install plugins under ~/.config/mynote/plugins/<id>/plugin.toml or set MYNOTE_PLUGINS_DIR",
            ));
        };
        if !base_dir.exists() {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!(
                    "plugin '{}' not found ('{}' does not exist)",
                    target_id,
                    base_dir.display()
                ),
                "Run 'mynote ext ls' to inspect installed plugins",
            ));
        }

        let direct_dir = base_dir.join(target_id.as_str());
        let direct_manifest = direct_dir.join("plugin.toml");
        if direct_manifest.is_file() {
            let raw = fs::read_to_string(&direct_manifest).map_err(|e| {
                invalid_manifest(format!("failed to read '{}': {e}", direct_manifest.display()))
            })?;
            let manifest = PluginManifestV1::from_toml_str(&raw)?;
            if manifest.id == target_id {
                return Ok((manifest, direct_dir));
            }
        }

        let rd = fs::read_dir(&base_dir).map_err(|e| {
            invalid_manifest(format!("cannot read plugins dir '{}': {e}", base_dir.display()))
        })?;
        let mut subdirs: Vec<PathBuf> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir() && *p != direct_dir)
            .collect();
        subdirs.sort();

        for sub in subdirs {
            let mp = sub.join("plugin.toml");
            if !mp.is_file() {
                continue;
            }
            let raw = fs::read_to_string(&mp)
                .map_err(|e| invalid_manifest(format!("failed to read '{}': {e}", mp.display())))?;
            if let Ok(manifest) = PluginManifestV1::from_toml_str(&raw) {
                if manifest.id == target_id {
                    return Ok((manifest, sub));
                }
            }
        }

        Err(CoreError::new(
            ErrorCode::NotFound,
            format!("plugin '{}' is not installed", target_id),
            "Run 'mynote ext ls' to list installed plugins",
        ))
    }

    pub fn inspect_plugin_detail(
        &self,
        raw_id: &str,
        fallback_data_dir: &Path,
    ) -> Result<PluginDetailDto, CoreError> {
        let (_, plugin_dir) = self.find_plugin_manifest(raw_id)?;
        let manifest_path = plugin_dir.join("plugin.toml");
        let discovered = self
            .load_and_verify_plugin_dir(&plugin_dir, &manifest_path)
            .map_err(|(_, err)| err)?;
        let eff_dir = self.effective_data_dir();
        let target_data_dir = eff_dir.as_deref().unwrap_or(fallback_data_dir);
        let summary = PluginSummaryDto::from_discovered_with_data_dir(&discovered, Some(target_data_dir));
        let options_view = {
            let _guard = self.options_lock.lock().unwrap();
            mynote_store::inspect_plugin_options(target_data_dir, &discovered.manifest)?
        };
        let reactor_stats = discovered.manifest.slots.contains(&PluginSlot::Reactor).then(|| {
            self.exec_host
                .reactor_limiter()
                .stats_for(discovered.manifest.id.as_str())
        });
        let usage_examples = build_plugin_usage_examples(&discovered.manifest);
        Ok(PluginDetailDto {
            summary,
            manifest_path: manifest_path.display().to_string(),
            options_view,
            usage_examples,
            reactor_stats,
        })
    }

    /// Validate a local plugin source directory (`plugin.toml` + zero-import WASM or `exec` entry)
    /// and copy regular files into `<plugins_dir>/<plugin_id>/`. Rejects symlinks and overwrites unless `force`.
    pub fn install_plugin_from_dir(
        &self,
        source_dir: &Path,
        force: bool,
        fallback_data_dir: &Path,
    ) -> Result<PluginSummaryDto, CoreError> {
        if !source_dir.is_dir() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("plugin source '{}' is not a directory", source_dir.display()),
                "Pass a directory containing plugin.toml (e.g. 'mynote ext install ./plugins/calc')",
            ));
        }
        let src_manifest = source_dir.join("plugin.toml");
        if !src_manifest.is_file() {
            return Err(invalid_manifest(format!(
                "missing 'plugin.toml' inside '{}'",
                source_dir.display()
            )));
        }
        let verified = self
            .load_and_verify_plugin_dir(source_dir, &src_manifest)
            .map_err(|(_, err)| err)?;
        let plugin_id = verified.manifest.id.clone();

        let Some(base_dir) = self.plugins_dir() else {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "cannot resolve local plugins directory",
                "Set HOME / XDG_CONFIG_HOME / LOCALAPPDATA or MYNOTE_PLUGINS_DIR",
            ));
        };
        mynote_store::store::ensure_private_dir(&base_dir)?;

        let dst_dir = base_dir.join(plugin_id.as_str());
        let canon_src = fs::canonicalize(source_dir).map_err(|e| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("cannot canonicalize source '{}': {e}", source_dir.display()),
                "Check directory path and permissions",
            )
        })?;
        validate_regular_plugin_tree(&canon_src)?;

        if dst_dir.exists() {
            if let Ok(canon_dst) = fs::canonicalize(&dst_dir) {
                if canon_src == canon_dst {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        format!("plugin '{}' is already at '{}'", plugin_id, dst_dir.display()),
                        "Run 'mynote ext ls' to verify installed plugins",
                    ));
                }
            }
            if !force {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "plugin '{}' is already installed at '{}'",
                        plugin_id,
                        dst_dir.display()
                    ),
                    format!(
                        "Pass --force to overwrite ('mynote ext install {} --force')",
                        source_dir.display()
                    ),
                ));
            }
            self.exec_host.stop_worker(&plugin_id);
            remove_plugin_subdir_contained(&base_dir, &dst_dir)?;
        }

        if let Err(err) = copy_regular_plugin_tree(&canon_src, &dst_dir) {
            let _ = fs::remove_dir_all(&dst_dir);
            return Err(err);
        }
        self.evict_module_cache_under(&dst_dir);

        let installed = self
            .load_and_verify_plugin_dir(&dst_dir, &dst_dir.join("plugin.toml"))
            .map_err(|(_, err)| err)?;
        let eff_dir = self.effective_data_dir();
        let target_data_dir = eff_dir.as_deref().unwrap_or(fallback_data_dir);
        Ok(PluginSummaryDto::from_discovered_with_data_dir(
            &installed,
            Some(target_data_dir),
        ))
    }

    /// Safely remove an installed plugin directory under `<plugins_dir>`, stopping any active worker,
    /// evicting compiled WASM cache entries, and optionally purging persisted options & OS secrets.
    pub fn uninstall_installed_plugin(
        &self,
        raw_id: &str,
        fallback_data_dir: &Path,
        purge_config: bool,
    ) -> Result<PluginUninstallReport, CoreError> {
        let target_id = PluginId::parse(raw_id)?;
        let Some(base_dir) = self.plugins_dir() else {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("plugin '{}' is not installed", target_id),
                "Run 'mynote ext ls' to inspect installed plugins",
            ));
        };
        if !base_dir.exists() {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("plugin '{}' is not installed", target_id),
                "Run 'mynote ext ls' to inspect installed plugins",
            ));
        }

        let (maybe_manifest, target_dir) = match self.find_plugin_manifest(target_id.as_str()) {
            Ok((m, dir)) => (Some(m), dir),
            Err(_) => {
                let direct = base_dir.join(target_id.as_str());
                if fs::symlink_metadata(&direct).is_ok() {
                    (None, direct)
                } else {
                    return Err(CoreError::new(
                        ErrorCode::NotFound,
                        format!("plugin '{}' is not installed", target_id),
                        "Run 'mynote ext ls' to list installed plugins",
                    ));
                }
            }
        };

        let secret_keys: Vec<String> = maybe_manifest
            .as_ref()
            .map(|m| {
                m.options
                    .iter()
                    .filter(|o| o.kind == PluginOptionKind::Secret)
                    .map(|o| o.key.clone())
                    .collect()
            })
            .unwrap_or_default();

        self.exec_host.stop_worker(&target_id);
        remove_plugin_subdir_contained(&base_dir, &target_dir)?;
        self.evict_module_cache_under(&target_dir);

        if purge_config {
            let _guard = self.options_lock.lock().unwrap();
            let eff_dir = self.effective_data_dir();
            let target_data_dir = eff_dir.as_deref().unwrap_or(fallback_data_dir);
            mynote_store::purge_plugin_options(target_data_dir, &target_id, &secret_keys)?;
        }

        Ok(PluginUninstallReport {
            plugin_id: target_id.to_string(),
            removed_dir: target_dir.display().to_string(),
            purged_config: purge_config,
        })
    }

    fn evict_module_cache_under(&self, plugin_dir: &Path) {
        let canon = fs::canonicalize(plugin_dir).ok();
        let mut cache = self.module_cache.lock().unwrap();
        cache.retain(|path, _| {
            if path.starts_with(plugin_dir) {
                return false;
            }
            if let Some(ref c) = canon {
                if path.starts_with(c) {
                    return false;
                }
            }
            true
        });
    }

    /// Execute an installed Tier 1 plugin (`wasm` via `wasmi` or `exec` via `ExecPluginHost`).
    pub fn invoke_installed_plugin(
        &self,
        manifest: &PluginManifestV1,
        plugin_dir: &Path,
        params: &InstalledInvokeParams<'_>,
    ) -> Result<WasmInvokeOutcome, CoreError> {
        self.invoke_installed_plugin_inner(manifest, plugin_dir, params, true)
    }

    /// Execute an installed Tier 1 plugin when the caller (`run_reactor_event_sync`) manages
    /// `reserve_reactor_slot` before execution and `record_reactor_invocation_done` after SQLite commit.
    pub fn invoke_installed_plugin_prechecked(
        &self,
        manifest: &PluginManifestV1,
        plugin_dir: &Path,
        params: &InstalledInvokeParams<'_>,
    ) -> Result<WasmInvokeOutcome, CoreError> {
        self.invoke_installed_plugin_inner(manifest, plugin_dir, params, false)
    }

    fn invoke_installed_plugin_inner(
        &self,
        manifest: &PluginManifestV1,
        plugin_dir: &Path,
        params: &InstalledInvokeParams<'_>,
        manage_reactor_limiter: bool,
    ) -> Result<WasmInvokeOutcome, CoreError> {
        if params.is_locked {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                format!(
                    "SEC-10 guard: host plugin '{}' cannot execute on locked Tier 2 Vault blocks",
                    manifest.id
                ),
                "Execute Tier 2-capable WASM plugins inside the isolated desktop Web Worker",
            ));
        }

        let track_reactor_completion = manage_reactor_limiter && params.slot == PluginSlot::Reactor;
        if track_reactor_completion {
            self.reserve_reactor_slot(&manifest.id)?;
        }

        let outcome = self.execute_installed_plugin_body(manifest, plugin_dir, params);
        if track_reactor_completion {
            self.record_reactor_invocation_done(&manifest.id);
        }
        outcome
    }

    fn execute_installed_plugin_body(
        &self,
        manifest: &PluginManifestV1,
        plugin_dir: &Path,
        params: &InstalledInvokeParams<'_>,
    ) -> Result<WasmInvokeOutcome, CoreError> {
        let effective_dir = self.effective_data_dir();
        let merged_args = mynote_store::merge_tier1_invocation_args(
            effective_dir.as_deref(),
            manifest,
            params.caller_args,
        )?;

        match &manifest.runtime {
            PluginRuntime::Wasm {
                module_rel_path,
                fuel_limit,
                memory_limit_bytes,
                ..
            } => {
                let wasm_path = Self::resolve_safe_wasm_path(plugin_dir, module_rel_path)?;
                let (module, _bytes, cache_hit) =
                    self.load_cached_wasm_file(&wasm_path, *fuel_limit, *memory_limit_bytes)?;

                let mut req = WasmInvokeRequest {
                    plugin_id: manifest.id.to_string(),
                    slot: params.slot,
                    action: params.action.to_string(),
                    content: params.content.to_string(),
                    lang: params.lang.to_string(),
                    block_id: params.block_id.map(str::to_string),
                    buffer_id: params.buffer_id.map(str::to_string),
                    event: params.event.cloned(),
                    args: (*merged_args).clone(),
                };
                let res =
                    self.invoke_compiled_module(&module, *fuel_limit, *memory_limit_bytes, &req, cache_hit);
                mynote_store::zeroize_json_map(&mut req.args);
                res
            }
            PluginRuntime::Exec { .. } => {
                let cached_dev_id = self.resolve_cached_device_id(effective_dir.as_deref());
                let exec_out = self.exec_host.invoke_exec_plugin(
                    manifest,
                    plugin_dir,
                    &crate::exec_host::ExecInvokeParams {
                        slot: params.slot,
                        action: params.action,
                        content: params.content,
                        lang: params.lang,
                        block_id: params.block_id,
                        buffer_id: params.buffer_id,
                        is_locked: params.is_locked,
                        requires_clip_read: params.requires_clip_read,
                        requires_clip_write: params.requires_clip_write,
                        event: params.event,
                        merged_args: &merged_args,
                        data_dir: effective_dir.as_deref(),
                        device_id: cached_dev_id.as_deref(),
                    },
                )?;
                Ok(WasmInvokeOutcome {
                    result: exec_out.result,
                    fuel_consumed: 0,
                    final_memory_bytes: 0,
                    cache_hit: false,
                    exec_pid: Some(exec_out.pid),
                    reused_worker: Some(exec_out.reused_worker),
                })
            }
        }
    }

    /// Read raw `.wasm` bytes ONLY when `runtime == "wasm"`, `tier2_capable == true`,
    /// `module.imports().is_empty()`, and `mynote_abi_version() == 1` (`GET /v1/local/plugins/:id/module.wasm`).
    pub fn read_tier2_verified_wasm_bytes(&self, raw_id: &str) -> Result<Vec<u8>, CoreError> {
        let (manifest, plugin_dir) = self.find_plugin_manifest(raw_id)?;
        let (module_rel_path, fuel_limit, memory_limit_bytes, tier2_capable) = match &manifest.runtime {
            PluginRuntime::Wasm {
                module_rel_path,
                fuel_limit,
                memory_limit_bytes,
                tier2_capable,
            } => (
                module_rel_path.as_str(),
                *fuel_limit,
                *memory_limit_bytes,
                *tier2_capable,
            ),
            PluginRuntime::Exec { .. } => {
                return Err(invalid_manifest(format!(
                    "plugin '{}' uses runtime = 'exec' and cannot serve a Tier 2 WASM module",
                    manifest.id
                )));
            }
        };
        if !tier2_capable {
            return Err(invalid_manifest(format!(
                "plugin '{}' does not declare tier2_capable = true",
                manifest.id
            )));
        }
        let wasm_path = Self::resolve_safe_wasm_path(&plugin_dir, module_rel_path)?;
        let (_module, bytes, _hit) =
            self.load_cached_wasm_file(&wasm_path, fuel_limit, memory_limit_bytes)?;
        Ok(bytes)
    }

    /// Auto-discover an installed `transform` plugin matching `(lang, action)`
    /// (`docs/interface-contracts.md` §2.3 & §2.4: lower priority than built-in Layer 1,
    /// `wasm` preferred over `exec`, higher priority than legacy `formatters.toml`).
    pub fn try_run_matching_transform(
        &self,
        input: &str,
        lang: &str,
        action: Option<&str>,
    ) -> Result<Option<(PluginId, String, Option<String>)>, CoreError> {
        self.try_run_matching_transform_ctx(input, lang, action, None, false)
    }

    pub fn try_run_matching_transform_ctx(
        &self,
        input: &str,
        lang: &str,
        action: Option<&str>,
        block_ctx: Option<(&str, &str)>,
        for_stored_block: bool,
    ) -> Result<Option<(PluginId, String, Option<String>)>, CoreError> {
        let Some(base_dir) = self.plugins_dir() else {
            return Ok(None);
        };
        if !base_dir.exists() {
            return Ok(None);
        }
        let Ok(rd) = fs::read_dir(&base_dir) else {
            return Ok(None);
        };
        let mut subdirs: Vec<PathBuf> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();

        let mut candidates: Vec<(PluginManifestV1, PathBuf)> = Vec::new();
        for sub in subdirs {
            let mp = sub.join("plugin.toml");
            if !mp.is_file() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&mp) else {
                continue;
            };
            let Ok(manifest) = PluginManifestV1::from_toml_str(&raw) else {
                continue;
            };
            if manifest.slots.contains(&PluginSlot::Transform) {
                candidates.push((manifest, sub));
            }
        }
        candidates.sort_by_key(|(m, _)| match m.runtime {
            PluginRuntime::Wasm { .. } => 0u8,
            PluginRuntime::Exec { .. } => 1u8,
        });

        for (manifest, sub) in candidates {
            let matched_action: Option<String> = if let Some(act) = action {
                let plugin_qualified = act
                    .split_once([':', '/'])
                    .filter(|(pid, _)| pid.eq_ignore_ascii_case(manifest.id.as_str()))
                    .map(|(_, tid)| tid);
                let target_act = plugin_qualified.unwrap_or(act);
                manifest
                    .contributes
                    .transforms
                    .iter()
                    .find(|t| {
                        let id_matches = t.id.eq_ignore_ascii_case(target_act)
                            || (plugin_qualified.is_none()
                                && manifest.contributes.transforms.len() == 1
                                && manifest.id.as_str().eq_ignore_ascii_case(act));
                        let lang_ok = t.languages.is_empty()
                            || lang.is_empty()
                            || t.languages.iter().any(|l| l.eq_ignore_ascii_case(lang))
                            || plugin_qualified.is_some();
                        id_matches && lang_ok
                    })
                    .map(|t| t.id.clone())
            } else {
                manifest
                    .contributes
                    .transforms
                    .iter()
                    .find(|t| t.languages.iter().any(|l| l.eq_ignore_ascii_case(lang)))
                    .map(|t| t.id.clone())
            };

            let Some(chosen_action) = matched_action else {
                continue;
            };

            let empty_args = BTreeMap::new();
            let (blk_id, buf_id) = match (block_ctx, for_stored_block) {
                (Some((bid, bfid)), _) => (Some(bid), Some(bfid)),
                (None, true) => (Some("__stored_block__"), None),
                (None, false) => (None, None),
            };
            let out = self.invoke_installed_plugin(
                &manifest,
                &sub,
                &InstalledInvokeParams {
                    slot: PluginSlot::Transform,
                    action: &chosen_action,
                    content: input,
                    lang,
                    block_id: blk_id,
                    buffer_id: buf_id,
                    is_locked: false,
                    requires_clip_read: false,
                    requires_clip_write: false,
                    event: None,
                    caller_args: &empty_args,
                },
            )?;

            return match out.result {
                PluginResult::ReplaceContent {
                    content,
                    lang: new_lang,
                } => Ok(Some((manifest.id, content, new_lang))),
                PluginResult::Toast { message, .. } => Err(CoreError::new(
                    ErrorCode::FormatSyntaxError,
                    format!("transform plugin '{}' reported error: {message}", manifest.id),
                    "Fix input syntax; original block was NOT modified",
                )),
                other => Err(execution_failed(format!(
                    "transform plugin '{}' returned unsupported result kind (expected replace_content): {other:?}",
                    manifest.id
                ))),
            };
        }

        Ok(None)
    }

    /// Lazily scan `<plugins_dir>/*/plugin.toml` for manifests declaring `PluginSlot::Reactor`
    /// that subscribe to `event_kind`, WITHOUT eagerly initializing `wasmi::Engine` for non-reactor plugins.
    pub fn discover_reactor_plugins_for_event(
        &self,
        event_kind: mynote_core::plugin::ReactorEventKind,
    ) -> Vec<(PluginManifestV1, PathBuf, Vec<String>)> {
        let Some(base_dir) = self.plugins_dir() else {
            return Vec::new();
        };
        if !base_dir.exists() {
            return Vec::new();
        }
        let Ok(rd) = fs::read_dir(&base_dir) else {
            return Vec::new();
        };
        let mut subdirs: Vec<PathBuf> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();

        let mut matched = Vec::new();
        for sub in subdirs {
            let mp = sub.join("plugin.toml");
            if !mp.is_file() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&mp) else {
                continue;
            };
            let Ok(manifest) = PluginManifestV1::from_toml_str(&raw) else {
                continue;
            };
            if !manifest.slots.contains(&PluginSlot::Reactor) {
                continue;
            }
            let action_ids: Vec<String> = manifest
                .contributes
                .reactors
                .iter()
                .filter(|r| r.events.contains(&event_kind))
                .map(|r| r.id.clone())
                .collect();
            if !action_ids.is_empty() {
                matched.push((manifest, sub, action_ids));
            }
        }
        matched
    }
}

fn remove_plugin_subdir_contained(base_dir: &Path, target_dir: &Path) -> Result<(), CoreError> {
    let canon_base = fs::canonicalize(base_dir).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("cannot canonicalize plugins dir '{}': {e}", base_dir.display()),
            "Check plugins directory permissions",
        )
    })?;
    let parent = target_dir.parent().ok_or_else(|| {
        invalid_manifest(format!(
            "refusing to remove plugin path without parent: '{}'",
            target_dir.display()
        ))
    })?;
    let canon_parent = fs::canonicalize(parent).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("cannot canonicalize parent '{}': {e}", parent.display()),
            "Check plugins directory permissions",
        )
    })?;
    if canon_parent != canon_base {
        return Err(invalid_manifest(format!(
            "refusing to remove path '{}' outside plugins dir '{}'",
            target_dir.display(),
            canon_base.display()
        )));
    }

    let meta = fs::symlink_metadata(target_dir).map_err(|e| {
        CoreError::new(
            ErrorCode::NotFound,
            format!("cannot inspect '{}': {e}", target_dir.display()),
            "Run 'mynote ext ls' to inspect installed plugins",
        )
    })?;
    if meta.file_type().is_symlink() {
        if fs::remove_file(target_dir).is_err() {
            fs::remove_dir(target_dir).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("failed removing plugin symlink '{}': {e}", target_dir.display()),
                    "Check directory permissions",
                )
            })?;
        }
        return Ok(());
    }

    let canon_target = fs::canonicalize(target_dir).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("cannot canonicalize '{}': {e}", target_dir.display()),
            "Check directory permissions",
        )
    })?;
    if canon_target == canon_base || !canon_target.starts_with(&canon_base) {
        return Err(invalid_manifest(format!(
            "refusing to remove directory '{}' escaping plugins dir '{}'",
            canon_target.display(),
            canon_base.display()
        )));
    }
    fs::remove_dir_all(&canon_target).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!(
                "failed removing plugin directory '{}': {e}",
                canon_target.display()
            ),
            "Check directory permissions",
        )
    })
}

fn build_plugin_usage_examples(manifest: &PluginManifestV1) -> Vec<String> {
    let id = manifest.id.as_str();
    let mut examples = Vec::new();
    for tr in &manifest.contributes.transforms {
        examples.push(format!(
            "mynote ext run {id} {} --slot transform --block <block_id>",
            tr.id
        ));
    }
    for cmd in &manifest.contributes.commands {
        if cmd.languages.is_empty() {
            examples.push(format!("mynote ext run {id} {}", cmd.id));
        } else {
            examples.push(format!("mynote ext run {id} {} --block <block_id>", cmd.id));
        }
    }
    for ins in &manifest.contributes.inspectors {
        examples.push(format!(
            "mynote ext run {id} {} --slot inspector --block <block_id>",
            ins.id
        ));
    }
    if !manifest.options.is_empty() {
        examples.push(format!("mynote ext config {id}"));
    }
    examples.push(format!("mynote ext uninstall {id}"));
    examples
}

fn validate_regular_plugin_tree(src: &Path) -> Result<(), CoreError> {
    const IGNORED_DIRS: &[&str] = &[".git", "target", "__pycache__", "node_modules"];
    let rd = fs::read_dir(src).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("cannot read source plugin directory '{}': {e}", src.display()),
            "Check source directory permissions",
        )
    })?;
    for entry in rd {
        let entry = entry.map_err(|e| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("directory read error in '{}': {e}", src.display()),
                "Check source directory permissions",
            )
        })?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if IGNORED_DIRS.contains(&name_str.as_ref()) {
            continue;
        }
        let src_path = entry.path();
        let meta = fs::symlink_metadata(&src_path).map_err(|e| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("cannot stat '{}': {e}", src_path.display()),
                "Check source file permissions",
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err(invalid_manifest(format!(
                "refusing symlink '{}' inside plugin directory",
                src_path.display()
            )));
        }
        if meta.is_dir() {
            validate_regular_plugin_tree(&src_path)?;
        }
    }
    Ok(())
}

fn copy_regular_plugin_tree(src: &Path, dst: &Path) -> Result<(), CoreError> {
    const IGNORED_DIRS: &[&str] = &[".git", "target", "__pycache__", "node_modules"];
    fs::create_dir_all(dst).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("cannot create plugin directory '{}': {e}", dst.display()),
            "Check permissions on local plugins directory",
        )
    })?;
    let rd = fs::read_dir(src).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("cannot read source plugin directory '{}': {e}", src.display()),
            "Check source directory permissions",
        )
    })?;
    for entry in rd {
        let entry = entry.map_err(|e| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("directory read error in '{}': {e}", src.display()),
                "Check source directory permissions",
            )
        })?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if IGNORED_DIRS.contains(&name_str.as_ref()) {
            continue;
        }
        let src_path = entry.path();
        let meta = fs::symlink_metadata(&src_path).map_err(|e| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("cannot stat '{}': {e}", src_path.display()),
                "Check source file permissions",
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err(invalid_manifest(format!(
                "refusing symlink '{}' inside plugin directory",
                src_path.display()
            )));
        }
        let dst_path = dst.join(&name);
        if meta.is_dir() {
            copy_regular_plugin_tree(&src_path, &dst_path)?;
        } else if meta.is_file() {
            fs::copy(&src_path, &dst_path).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!(
                        "failed copying '{}' to '{}': {e}",
                        src_path.display(),
                        dst_path.display()
                    ),
                    "Check disk space and permissions",
                )
            })?;
        }
    }
    Ok(())
}

/// Resolve `(PluginSlot, action_id)` from optional caller parameters and `manifest.contributes`.
pub fn resolve_invocation_target(
    manifest: &PluginManifestV1,
    explicit_slot: Option<PluginSlot>,
    explicit_action: Option<&str>,
) -> Result<(PluginSlot, String), CoreError> {
    if let Some(slot) = explicit_slot {
        if !manifest.slots.contains(&slot) {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "plugin '{}' does not declare '{}' slot (declared: {:?})",
                    manifest.id,
                    slot.as_str(),
                    manifest.slots
                ),
                "Inspect supported slots via 'mynote ext ls --json'",
            ));
        }
        if let Some(act) = explicit_action.filter(|s| !s.trim().is_empty()) {
            return Ok((slot, act.trim().to_string()));
        }
        let default_id = match slot {
            PluginSlot::Command => manifest.contributes.commands.first().map(|c| c.id.clone()),
            PluginSlot::Transform => manifest.contributes.transforms.first().map(|t| t.id.clone()),
            PluginSlot::Inspector => manifest.contributes.inspectors.first().map(|i| i.id.clone()),
            PluginSlot::Reactor => manifest.contributes.reactors.first().map(|r| r.id.clone()),
        }
        .unwrap_or_else(|| "default".to_string());
        return Ok((slot, default_id));
    }

    if let Some(act) = explicit_action.filter(|s| !s.trim().is_empty()) {
        let act = act.trim();
        if manifest.contributes.commands.iter().any(|c| c.id == act) {
            return Ok((PluginSlot::Command, act.to_string()));
        }
        if manifest.contributes.transforms.iter().any(|t| t.id == act) {
            return Ok((PluginSlot::Transform, act.to_string()));
        }
        if manifest.contributes.inspectors.iter().any(|i| i.id == act) {
            return Ok((PluginSlot::Inspector, act.to_string()));
        }
        if manifest.contributes.reactors.iter().any(|r| r.id == act) {
            return Ok((PluginSlot::Reactor, act.to_string()));
        }
        return Ok((manifest.slots[0], act.to_string()));
    }

    if let Some(c) = manifest.contributes.commands.first() {
        return Ok((PluginSlot::Command, c.id.clone()));
    }
    if let Some(t) = manifest.contributes.transforms.first() {
        return Ok((PluginSlot::Transform, t.id.clone()));
    }
    if let Some(i) = manifest.contributes.inspectors.first() {
        return Ok((PluginSlot::Inspector, i.id.clone()));
    }
    if let Some(r) = manifest.contributes.reactors.first() {
        return Ok((PluginSlot::Reactor, r.id.clone()));
    }
    Ok((manifest.slots[0], "default".to_string()))
}

/// Parse CLI `--arg key=value` flags into a JSON map (attempting typed bool/number JSON literals
/// when unambiguous, otherwise preserving strings).
pub fn parse_cli_kv_args(raw_pairs: &[String]) -> Result<BTreeMap<String, serde_json::Value>, CoreError> {
    let mut map = BTreeMap::new();
    for item in raw_pairs {
        let Some((raw_k, raw_v)) = item.split_once('=') else {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("invalid --arg '{item}': expected KEY=VAL"),
                "Pass plugin arguments as --arg key=value",
            ));
        };
        let key = raw_k.trim();
        if key.is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("invalid --arg '{item}': key cannot be empty"),
                "Pass plugin arguments as --arg key=value",
            ));
        }
        let val = match raw_v {
            "true" => serde_json::Value::Bool(true),
            "false" => serde_json::Value::Bool(false),
            _ => {
                if let Ok(i) = raw_v.parse::<i64>() {
                    serde_json::Value::Number(i.into())
                } else if let Ok(f) = raw_v.parse::<f64>() {
                    serde_json::Number::from_f64(f)
                        .map(serde_json::Value::Number)
                        .unwrap_or_else(|| serde_json::Value::String(raw_v.to_string()))
                } else {
                    serde_json::Value::String(raw_v.to_string())
                }
            }
        };
        map.insert(key.to_string(), val);
    }
    Ok(map)
}

fn classify_wasmi_error(stage: &str, err: WasmiError) -> CoreError {
    if let Some(trap_code) = err.as_trap_code() {
        if matches!(trap_code, TrapCode::OutOfFuel | TrapCode::GrowthOperationLimited) {
            return resource_exceeded(format!("{stage} exceeded resource limit ({trap_code:?}): {err}"));
        }
        return execution_failed(format!("{stage} trapped ({trap_code:?}): {err}"));
    }
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("fuel")
        || lower.contains("limiter")
        || lower.contains("limited")
        || lower.contains("memory")
        || lower.contains("grow")
        || lower.contains("allocation")
        || lower.contains("exceed")
        || lower.contains("pages")
    {
        return resource_exceeded(format!("{stage} hit resource limit: {msg}"));
    }
    execution_failed(format!("{stage} failed: {msg}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mynote_core::plugin::{DeclarativeView, DEFAULT_WASM_FUEL_LIMIT, DEFAULT_WASM_MEMORY_LIMIT_BYTES};

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    fn invoke_raw_abi_envelope_result(wasm_bytes: &[u8], raw_json: &[u8]) -> Result<PluginResult, CoreError> {
        let host = WasmPluginHost::new();
        let module = host.compile_and_verify_zero_import(wasm_bytes).unwrap();
        let mut store = host
            .new_bounded_store(DEFAULT_WASM_FUEL_LIMIT, DEFAULT_WASM_MEMORY_LIMIT_BYTES)
            .unwrap();
        let instance = Instance::new(&mut store, &module, &[]).unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        let fn_alloc = instance
            .get_typed_func::<u32, u32>(&store, "mynote_alloc")
            .unwrap();
        let fn_invoke = instance
            .get_typed_func::<(u32, u32), u64>(&store, "mynote_invoke")
            .unwrap();
        let req_len = raw_json.len() as u32;
        let ptr = fn_alloc.call(&mut store, req_len).unwrap();
        memory.write(&mut store, ptr as usize, raw_json).unwrap();
        let packed = fn_invoke.call(&mut store, (ptr, req_len)).unwrap();
        let (resp_ptr, resp_len) = unpack_abi_ptr_len(packed);
        let resp_bytes = memory.data(&store)[resp_ptr as usize..(resp_ptr + resp_len) as usize].to_vec();
        PluginResult::from_json_bytes(&resp_bytes)
    }

    fn invoke_raw_abi_envelope(wasm_bytes: &[u8], raw_json: &[u8]) -> PluginResult {
        invoke_raw_abi_envelope_result(wasm_bytes, raw_json).unwrap()
    }

    #[test]
    fn reference_wasm_json_parsers_decode_surrogate_pairs_and_reject_lone_surrogates() {
        let root = repo_root();
        let calc_wasm = fs::read(root.join("plugins/calc/calc.wasm")).unwrap();
        let json_wasm = fs::read(root.join("plugins/json-inspect/json_inspect.wasm")).unwrap();
        let dev_wasm = fs::read(root.join("plugins/dev-toolkit/dev_toolkit.wasm")).unwrap();

        // Direct ASCII-escaped surrogate pair in raw request JSON sent to `calc.wasm`
        let calc_ok = invoke_raw_abi_envelope(
            &calc_wasm,
            br#"{"v":1,"plugin_id":"calc","slot":"transform","action":"eval-replace","content":"1e6 + 5 # \ud83d\ude80","lang":"calc","args":{}}"#,
        );
        match calc_ok {
            PluginResult::ReplaceContent { content, .. } => {
                assert_eq!(content, "1e6 + 5 = 1000005");
            }
            other => panic!("expected ReplaceContent from calc.wasm, got {other:?}"),
        }

        // Lone high surrogate and high+BMP escape in raw request JSON to `calc.wasm` must fail with Toast error
        for bad_req in [
            &br#"{"v":1,"plugin_id":"calc","slot":"transform","action":"eval-replace","content":"\ud83d","lang":"calc","args":{}}"#[..],
            &br#"{"v":1,"plugin_id":"calc","slot":"transform","action":"eval-replace","content":"\ud83d\u0041","lang":"calc","args":{}}"#[..],
            &br#"{"v":1,"plugin_id":"calc","slot":"transform","action":"eval-replace","content":"\ude80","lang":"calc","args":{}}"#[..],
        ] {
            match invoke_raw_abi_envelope(&calc_wasm, bad_req) {
                PluginResult::Toast { message, .. } => {
                    assert!(
                        message.contains("invalid surrogate"),
                        "unexpected calc error toast: {message}"
                    );
                }
                other => panic!("expected error Toast for lone surrogate, got {other:?}"),
            }
        }

        // Direct ASCII-escaped surrogate pair in raw request JSON sent to `json_inspect.wasm`
        let ji_ok = invoke_raw_abi_envelope(
            &json_wasm,
            br#"{"v":1,"plugin_id":"json-inspect","slot":"transform","action":"canonical-json","content":"{\"k\":\"\\ud83d\\ude80\",\"note\":\"\ud834\udd1e\"}","lang":"json","args":{"compact":true}}"#,
        );
        match ji_ok {
            PluginResult::ReplaceContent { content, .. } => {
                assert_eq!(content, "{\"k\":\"🚀\",\"note\":\"𝄞\"}");
            }
            other => panic!("expected ReplaceContent from json_inspect.wasm, got {other:?}"),
        }

        // Direct ASCII-escaped surrogate pair & lone-surrogate rejection on `dev_toolkit.wasm`
        let dt_ok = invoke_raw_abi_envelope(
            &dev_wasm,
            br#"{"v":1,"plugin_id":"dev-toolkit","slot":"transform","action":"url-encode","content":"\ud83d\ude80","lang":"text","args":{}}"#,
        );
        match dt_ok {
            PluginResult::ReplaceContent { content, lang } => {
                assert_eq!(content, "%F0%9F%9A%80");
                assert_eq!(lang, None);
            }
            other => panic!("expected ReplaceContent from dev_toolkit.wasm, got {other:?}"),
        }
        let dt_bad = invoke_raw_abi_envelope_result(
            &dev_wasm,
            br#"{"v":1,"plugin_id":"dev-toolkit","slot":"transform","action":"url-encode","content":"\ud83d","lang":"text","args":{}}"#,
        )
        .unwrap_err();
        assert_eq!(dt_bad.code(), ErrorCode::PluginExecutionFailed);
    }

    #[test]
    fn dev_toolkit_wasm_runs_through_wasmi_host_under_50_kib_zero_imports_and_all_actions() {
        let plugin_dir = repo_root().join("plugins/dev-toolkit");
        let manifest_str = fs::read_to_string(plugin_dir.join("plugin.toml")).unwrap();
        let manifest = PluginManifestV1::from_toml_str(&manifest_str).unwrap();
        assert_eq!(manifest.id.as_str(), "dev-toolkit");
        assert!(manifest.tier2_capable());
        assert_eq!(
            manifest.slots,
            vec![PluginSlot::Transform, PluginSlot::Command, PluginSlot::Inspector]
        );
        assert_eq!(manifest.options.len(), 2);

        let wasm_bytes = fs::read(plugin_dir.join("dev_toolkit.wasm")).unwrap();
        assert!(
            wasm_bytes.len() < 50 * 1024,
            "dev_toolkit.wasm ({} B) exceeds < 50 KiB reference plugin budget",
            wasm_bytes.len()
        );

        let sandbox = std::env::temp_dir().join(format!(
            "mn-wasm-host-dt-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let installed_dir = sandbox.join("plugins/dev-toolkit");
        let data_dir = sandbox.join("data");
        fs::create_dir_all(&installed_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        fs::copy(plugin_dir.join("plugin.toml"), installed_dir.join("plugin.toml")).unwrap();
        fs::copy(
            plugin_dir.join("dev_toolkit.wasm"),
            installed_dir.join("dev_toolkit.wasm"),
        )
        .unwrap();

        let host = WasmPluginHost::with_plugins_and_data_dir(Some(sandbox.join("plugins")), data_dir);

        // 1. Zero-import static verification before instantiation + ABI v1 + Tier 2 verified byte serving
        let compiled = host.compile_and_verify_zero_import(&wasm_bytes).unwrap();
        assert_eq!(host.instantiation_count(), 0);
        host.probe_abi_version(
            &compiled,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
        )
        .unwrap();
        assert_eq!(host.instantiation_count(), 1);
        let tier2_bytes = host.read_tier2_verified_wasm_bytes("dev-toolkit").unwrap();
        assert_eq!(tier2_bytes, wasm_bytes);

        let call_host = |slot: PluginSlot,
                         action: &str,
                         content: &str,
                         args: &BTreeMap<String, serde_json::Value>|
         -> Result<WasmInvokeOutcome, CoreError> {
            host.invoke_installed_plugin(
                &manifest,
                &installed_dir,
                &InstalledInvokeParams {
                    slot,
                    action,
                    content,
                    lang: "text",
                    block_id: None,
                    buffer_id: None,
                    is_locked: false,
                    requires_clip_read: false,
                    requires_clip_write: false,
                    event: None,
                    caller_args: args,
                },
            )
        };

        let empty_args = BTreeMap::new();

        // 2. `semantic-diff`: recursive JSON key canonicalization (`===` delimiter & `args.right`), custom delimiter, and error path
        let diff_out = call_host(
            PluginSlot::Command,
            "semantic-diff",
            "{\"z\":1,\"nested\":{\"b\":2,\"a\":1}}\r\n===\r\n{\n  \"nested\": { \"a\": 1, \"b\": 2 },\n  \"z\": 1\n}",
            &empty_args,
        )
        .unwrap();
        assert!(
            diff_out.cache_hit,
            "module cached during read_tier2_verified_wasm_bytes must hit cache"
        );
        assert!(diff_out.fuel_consumed > 0);
        match diff_out.result {
            PluginResult::View {
                title,
                view:
                    DeclarativeView::Diff {
                        before,
                        after,
                        before_label,
                        after_label,
                    },
            } => {
                assert_eq!(title, "Semantic Diff");
                assert_eq!(before_label.as_deref(), Some("Left"));
                assert_eq!(after_label.as_deref(), Some("Right"));
                assert_eq!(before, after);
                assert_eq!(
                    before,
                    "{\n  \"nested\": {\n    \"a\": 1,\n    \"b\": 2\n  },\n  \"z\": 1\n}"
                );
            }
            other => panic!("expected View::Diff, got {other:?}"),
        }

        let mut compact_right_args = BTreeMap::new();
        compact_right_args.insert("indent".to_string(), serde_json::json!(0));
        compact_right_args.insert("right".to_string(), serde_json::json!("{\"a\":1,\"b\":9}"));
        let right_diff = call_host(
            PluginSlot::Inspector,
            "semantic-diff",
            "{\"b\":2,\"a\":1}",
            &compact_right_args,
        )
        .unwrap();
        match right_diff.result {
            PluginResult::View {
                view: DeclarativeView::Diff { before, after, .. },
                ..
            } => {
                assert_eq!(before, "{\"a\":1,\"b\":2}");
                assert_eq!(after, "{\"a\":1,\"b\":9}");
            }
            other => panic!("expected compact View::Diff, got {other:?}"),
        }

        let missing_delim_err = call_host(
            PluginSlot::Command,
            "semantic-diff",
            "single side without delimiter",
            &empty_args,
        )
        .unwrap_err();
        assert_eq!(missing_delim_err.code(), ErrorCode::PluginExecutionFailed);

        // 3. `inspect-tokens`: JWT, 10/13-digit Epoch, URL + decoded query, IPv4 CIDR, and 5-field Cron
        let jwt = "eyJhbGciOiJIUzI1NiIsImtpZCI6ImstMSIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJteW5vdGUiLCJzdWIiOiJ1LTQyIiwiYXVkIjoiYXBpIiwiaWF0IjoxNzAwMDAwMDAwLCJuYmYiOjE3MDAwMDAwNjAsImV4cCI6MTcwMDAwMzYwMH0.c2ln";
        let token_sample = format!(
            "Authorization: Bearer {jwt}\n\
             ts_sec=1709164800 ts_ms=1700000000789\n\
             url=https://example.org/v1/items?tag=a%20b&k=1\n\
             net=10.10.0.5/30 p2p=10.10.1.0/31 host=10.10.2.9/32\n\
             */15 9-17 * * 1-5"
        );
        let tok_out = call_host(
            PluginSlot::Inspector,
            "inspect-tokens",
            &token_sample,
            &empty_args,
        )
        .unwrap();
        let kv: BTreeMap<String, String> = match tok_out.result {
            PluginResult::View {
                view: DeclarativeView::Kv { items },
                ..
            } => items.into_iter().map(|it| (it.key, it.value)).collect(),
            other => panic!("expected View::Kv, got {other:?}"),
        };
        assert_eq!(kv.get("jwt.alg").map(String::as_str), Some("HS256"));
        assert_eq!(kv.get("jwt.kid").map(String::as_str), Some("k-1"));
        assert_eq!(kv.get("jwt.iss").map(String::as_str), Some("mynote"));
        assert_eq!(kv.get("jwt.sub").map(String::as_str), Some("u-42"));
        assert_eq!(kv.get("jwt.aud").map(String::as_str), Some("api"));
        assert_eq!(
            kv.get("jwt.iat").map(String::as_str),
            Some("2023-11-14T22:13:20Z")
        );
        assert_eq!(
            kv.get("jwt.nbf").map(String::as_str),
            Some("2023-11-14T22:14:20Z")
        );
        assert_eq!(
            kv.get("jwt.exp").map(String::as_str),
            Some("2023-11-14T23:13:20Z")
        );
        assert_eq!(kv.get("jwt.ttl_sec").map(String::as_str), Some("3600"));
        assert_eq!(
            kv.get("epoch.1709164800").map(String::as_str),
            Some("2024-02-29T00:00:00Z")
        );
        assert_eq!(
            kv.get("epoch.1700000000789").map(String::as_str),
            Some("2023-11-14T22:13:20.789Z")
        );
        assert_eq!(kv.get("url.scheme").map(String::as_str), Some("https"));
        assert_eq!(kv.get("url.host").map(String::as_str), Some("example.org"));
        assert_eq!(kv.get("url.path").map(String::as_str), Some("/v1/items"));
        assert_eq!(kv.get("query.tag").map(String::as_str), Some("a b"));
        assert_eq!(
            kv.get("cidr.netmask").map(String::as_str),
            Some("255.255.255.252")
        );
        assert_eq!(kv.get("cidr.network").map(String::as_str), Some("10.10.0.4"));
        assert_eq!(kv.get("cidr.broadcast").map(String::as_str), Some("10.10.0.7"));
        assert_eq!(kv.get("cidr.usable_hosts").map(String::as_str), Some("2"));
        assert_eq!(kv.get("cidr[1].usable_hosts").map(String::as_str), Some("2"));
        assert_eq!(kv.get("cidr[2].usable_hosts").map(String::as_str), Some("1"));
        assert_eq!(kv.get("cron.expr").map(String::as_str), Some("*/15 9-17 * * 1-5"));
        assert!(kv.get("cron.schedule").unwrap().contains("every 15 minutes"));

        // 4. `inline-hints`: 1-based gutter annotations for JWT, Epoch, CIDR, and Cron
        let hints_input = format!("unmatched header\n{jwt}\nts=1700000000\n192.168.1.0/24\n0 4 * * *");
        let hints_out = call_host(PluginSlot::Inspector, "inline-hints", &hints_input, &empty_args).unwrap();
        match hints_out.result {
            PluginResult::Gutter { annotations } => {
                assert_eq!(annotations.len(), 4);
                assert_eq!(annotations[0].line, 2);
                assert!(annotations[0].text.contains("jwt: HS256 sub=u-42"));
                assert_eq!(annotations[0].copy.as_deref(), Some("2023-11-14T23:13:20Z"));
                assert_eq!(annotations[1].line, 3);
                assert_eq!(annotations[1].copy.as_deref(), Some("2023-11-14T22:13:20Z"));
                assert_eq!(annotations[2].line, 4);
                assert!(annotations[2].text.contains("254 hosts"));
                assert_eq!(annotations[3].line, 5);
                assert_eq!(annotations[3].copy.as_deref(), Some("at 04:00 every day"));
            }
            other => panic!("expected Gutter, got {other:?}"),
        }

        // 5. `base64-encode`/`decode`, `url-encode`/`decode`, and non-empty zero-byte fuse
        let b64_enc = call_host(
            PluginSlot::Transform,
            "base64-encode",
            "mynote 零知识?a+b/c",
            &empty_args,
        )
        .unwrap();
        let encoded_b64 = match b64_enc.result {
            PluginResult::ReplaceContent { content, lang } => {
                assert_eq!(lang, None);
                content
            }
            other => panic!("expected ReplaceContent, got {other:?}"),
        };
        let urlsafe_unpadded = encoded_b64
            .trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_");
        let b64_dec = call_host(
            PluginSlot::Transform,
            "base64-decode",
            &urlsafe_unpadded,
            &empty_args,
        )
        .unwrap();
        assert_eq!(
            b64_dec.result,
            PluginResult::ReplaceContent {
                content: "mynote 零知识?a+b/c".to_string(),
                lang: None,
            }
        );

        let url_enc = call_host(
            PluginSlot::Transform,
            "url-encode",
            "k=v 1&lang=中文",
            &empty_args,
        )
        .unwrap();
        let encoded_url = match url_enc.result {
            PluginResult::ReplaceContent { content, .. } => content,
            other => panic!("expected ReplaceContent, got {other:?}"),
        };
        assert_eq!(encoded_url, "k%3Dv%201%26lang%3D%E4%B8%AD%E6%96%87");
        let url_dec = call_host(PluginSlot::Transform, "url-decode", &encoded_url, &empty_args).unwrap();
        assert_eq!(
            url_dec.result,
            PluginResult::ReplaceContent {
                content: "k=v 1&lang=中文".to_string(),
                lang: None,
            }
        );

        // Non-empty whitespace-only base64 decodes to 0 bytes -> trips zero-byte fuse (`PLUGIN_EXECUTION_FAILED`)
        let fuse_err =
            call_host(PluginSlot::Transform, "base64-decode", "   \r\n\t  ", &empty_args).unwrap_err();
        assert_eq!(fuse_err.code(), ErrorCode::PluginExecutionFailed);

        // Empty input -> empty output is legitimate and allowed
        let empty_b64 = call_host(PluginSlot::Transform, "base64-encode", "", &empty_args).unwrap();
        assert_eq!(
            empty_b64.result,
            PluginResult::ReplaceContent {
                content: String::new(),
                lang: None,
            }
        );

        // Invalid syntax / non-UTF-8 decoded bytes -> `PLUGIN_EXECUTION_FAILED`
        for (act, bad_in) in [
            ("base64-decode", "!!!invalid-b64!!!"),
            ("base64-decode", "//79"),
            ("url-decode", "abc%2"),
            ("url-decode", "%FF%FE"),
        ] {
            let err = call_host(PluginSlot::Transform, act, bad_in, &empty_args).unwrap_err();
            assert_eq!(
                err.code(),
                ErrorCode::PluginExecutionFailed,
                "for {act}({bad_in})"
            );
        }

        let _ = fs::remove_dir_all(&sandbox);
    }
}
