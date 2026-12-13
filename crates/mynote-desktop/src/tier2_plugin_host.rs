//! Dedicated-thread zero-import `wasmi` sandbox for Tier 2 Vault WASM plugins.
//!
//! Hard security invariants (`docs/gpui-desktop.md` & `invariant.zero_import_wasm_and_tier2_exec_ban`):
//! - Executes strictly on a dedicated worker thread isolated from the UI thread and Daemon process.
//! - Rejects ANY WASM module with imports (`module.imports().next().is_some()`).
//! - Supplies zero host functions (`&[]` on instantiation).
//! - Caps linear memory strictly at `<= 16 MiB` (`TIER2_MAX_MEMORY_BYTES`) and enforces `fuel_limit`.
//! - Never falls back to `exec` subprocess execution.
//! - Tags every job and result with `vault_gen` so results completing after a Vault lock are dropped.
//! - Zeroizes plaintext request JSON buffers immediately after worker execution completes.

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::thread;

use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::plugin::{
    DEFAULT_WASM_FUEL_LIMIT, DEFAULT_WASM_MEMORY_LIMIT_BYTES, MAX_WASM_FUEL_LIMIT,
    PLUGIN_WASM_ABI_VERSION, PluginResult, PluginSlot, WASM_PAGE_BYTES, unpack_abi_ptr_len,
};
use serde::Serialize;
use wasmi::{
    CompilationMode, Config, Engine, Error as WasmiError, Instance, Memory, Module, Store,
    StoreLimits, StoreLimitsBuilder, TrapCode,
};
use zeroize::Zeroizing;

/// Hard Tier 2 client-side linear memory ceiling: 16 MiB (`docs/gpui-desktop.md`).
pub const TIER2_MAX_MEMORY_BYTES: u32 = DEFAULT_WASM_MEMORY_LIMIT_BYTES;
const ZERO_LEN_SENTINEL_PTR: u32 = 1;

#[derive(Clone, Debug)]
pub struct Tier2PluginRequest {
    pub vault_gen: u64,
    pub plugin_id: String,
    pub slot: PluginSlot,
    pub action: String,
    pub content: Zeroizing<String>,
    pub lang: String,
    pub block_id: Option<String>,
    pub buffer_id: Option<String>,
    pub args: BTreeMap<String, serde_json::Value>,
    pub fuel_limit: u64,
    pub memory_limit_bytes: u32,
}

impl Tier2PluginRequest {
    pub fn new(
        vault_gen: u64,
        plugin_id: impl Into<String>,
        slot: PluginSlot,
        action: impl Into<String>,
        content: String,
        lang: impl Into<String>,
    ) -> Self {
        Self {
            vault_gen,
            plugin_id: plugin_id.into(),
            slot,
            action: action.into(),
            content: Zeroizing::new(content),
            lang: lang.into(),
            block_id: None,
            buffer_id: None,
            args: BTreeMap::new(),
            fuel_limit: DEFAULT_WASM_FUEL_LIMIT,
            memory_limit_bytes: TIER2_MAX_MEMORY_BYTES,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Tier2PluginOutcome {
    pub vault_gen: u64,
    pub plugin_id: String,
    pub block_id: Option<String>,
    pub result: PluginResult,
    pub fuel_consumed: u64,
    pub final_memory_bytes: usize,
    pub worker_thread_id: thread::ThreadId,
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
    args: &'a BTreeMap<String, serde_json::Value>,
}

fn invalid_manifest(msg: impl Into<String>) -> CoreError {
    CoreError::new(
        ErrorCode::PluginInvalidManifest,
        msg,
        "Tier 2 WASM plugins MUST declare zero imports and implement ABI v1",
    )
}

fn resource_exceeded(msg: impl Into<String>) -> CoreError {
    CoreError::new(
        ErrorCode::PluginResourceExceeded,
        msg,
        "Original Tier 2 block was left untouched; plugin exceeded fuel or 16 MiB memory cap",
    )
}

fn execution_failed(msg: impl Into<String>) -> CoreError {
    CoreError::new(
        ErrorCode::PluginExecutionFailed,
        msg,
        "Original Tier 2 block was left untouched; inspect plugin output",
    )
}

fn classify_wasmi_error(stage: &str, err: WasmiError) -> CoreError {
    if let Some(trap) = err.as_trap_code() {
        return match trap {
            TrapCode::OutOfFuel => resource_exceeded(format!(
                "{stage}: WASM plugin exceeded fuel budget (OutOfFuel)"
            )),
            TrapCode::StackOverflow => resource_exceeded(format!(
                "{stage}: WASM plugin exceeded call stack limit"
            )),
            TrapCode::MemoryOutOfBounds => execution_failed(format!(
                "{stage}: WASM memory out of bounds ({trap:?})"
            )),
            other => execution_failed(format!("{stage}: WASM trap ({other:?})")),
        };
    }
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("memory") && (lower.contains("limit") || lower.contains("grow")) {
        return resource_exceeded(format!("{stage}: {msg}"));
    }
    execution_failed(format!("{stage}: {msg}"))
}

fn build_sandbox_engine() -> Engine {
    let mut cfg = Config::default();
    cfg.consume_fuel(true);
    cfg.compilation_mode(CompilationMode::Eager);
    Engine::new(&cfg)
}

/// Validate and execute raw `.wasm` bytes inside a bounded zero-import `wasmi` store.
pub fn execute_tier2_wasm_sync(
    wasm_bytes: &[u8],
    req: &Tier2PluginRequest,
) -> Result<Tier2PluginOutcome, CoreError> {
    if req.fuel_limit == 0 || req.fuel_limit > MAX_WASM_FUEL_LIMIT {
        return Err(invalid_manifest(format!(
            "fuel_limit {} outside 1..={MAX_WASM_FUEL_LIMIT}",
            req.fuel_limit
        )));
    }
    if req.memory_limit_bytes < WASM_PAGE_BYTES || req.memory_limit_bytes > TIER2_MAX_MEMORY_BYTES {
        return Err(resource_exceeded(format!(
            "Tier 2 memory_limit_bytes {} exceeds hard 16 MiB ceiling ({TIER2_MAX_MEMORY_BYTES})",
            req.memory_limit_bytes
        )));
    }

    let engine = build_sandbox_engine();
    let module = Module::new(&engine, wasm_bytes)
        .map_err(|e| invalid_manifest(format!("invalid WASM bytecode: {e}")))?;

    // Hard security gate: ZERO host imports allowed!
    if let Some(first_import) = module.imports().next() {
        return Err(invalid_manifest(format!(
            "SEC-10 violation: Tier 2 WASM module declares forbidden import '{}::{}' (must have zero imports)",
            first_import.module(),
            first_import.name()
        )));
    }

    let limits: StoreLimits = StoreLimitsBuilder::new()
        .memory_size(req.memory_limit_bytes as usize)
        .memories(1)
        .tables(1)
        .instances(1)
        .build();
    let mut store = Store::new(&engine, limits);
    store.limiter(|lim| lim);
    store
        .set_fuel(req.fuel_limit)
        .map_err(|e| execution_failed(format!("failed to set fuel: {e}")))?;

    // Instantiate with strictly ZERO host functions.
    let instance = Instance::new(&mut store, &module, &[])
        .map_err(|e| classify_wasmi_error("WASM instantiation", e))?;

    let memory: Memory = instance
        .get_memory(&store, "memory")
        .ok_or_else(|| invalid_manifest("WASM module missing exported 'memory'"))?;
    if memory.data_size(&store) > req.memory_limit_bytes as usize {
        return Err(resource_exceeded(format!(
            "initial linear memory {} B exceeds {} B limit",
            memory.data_size(&store),
            req.memory_limit_bytes
        )));
    }

    let fn_abi = instance
        .get_typed_func::<(), u32>(&store, "mynote_abi_version")
        .map_err(|e| invalid_manifest(format!("missing/invalid 'mynote_abi_version': {e}")))?;
    let fn_alloc = instance
        .get_typed_func::<u32, u32>(&store, "mynote_alloc")
        .map_err(|e| invalid_manifest(format!("missing/invalid 'mynote_alloc': {e}")))?;
    let fn_invoke = instance
        .get_typed_func::<(u32, u32), u64>(&store, "mynote_invoke")
        .map_err(|e| invalid_manifest(format!("missing/invalid 'mynote_invoke': {e}")))?;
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
        content: req.content.as_str(),
        lang: &req.lang,
        block_id: req.block_id.as_deref(),
        buffer_id: req.buffer_id.as_deref(),
        args: &req.args,
    };
    let req_bytes = Zeroizing::new(
        serde_json::to_vec(&envelope)
            .map_err(|e| execution_failed(format!("failed serializing request JSON: {e}")))?,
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
                "mynote_alloc returned null (0) — linear memory limit reached",
            ));
        }
        let req_end = (ptr as usize)
            .checked_add(req_len as usize)
            .ok_or_else(|| execution_failed("mynote_alloc pointer overflow"))?;
        let mem_len = memory.data(&store).len();
        if req_end > mem_len {
            return Err(execution_failed(format!(
                "mynote_alloc range {ptr}..{req_end} exceeds linear memory ({mem_len} B)"
            )));
        }
        memory
            .write(&mut store, ptr as usize, &req_bytes)
            .map_err(|e| execution_failed(format!("linear memory write out of bounds: {e}")))?;
        ptr
    };

    let packed = fn_invoke
        .call(&mut store, (req_ptr, req_len))
        .map_err(|e| classify_wasmi_error("mynote_invoke", e))?;
    let (resp_ptr, resp_len) = unpack_abi_ptr_len(packed);

    let resp_bytes = Zeroizing::new(if resp_len == 0 {
        Vec::new()
    } else {
        let mem_slice = memory.data(&store);
        let start = resp_ptr as usize;
        let end = start
            .checked_add(resp_len as usize)
            .ok_or_else(|| execution_failed("response pointer overflow"))?;
        if end > mem_slice.len() {
            return Err(execution_failed(format!(
                "plugin response slice {start}..{end} exceeds linear memory ({} B)",
                mem_slice.len()
            )));
        }
        mem_slice[start..end].to_vec()
    });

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

    let remaining_fuel = store.get_fuel().unwrap_or(req.fuel_limit);
    let fuel_consumed = req.fuel_limit.saturating_sub(remaining_fuel);
    let final_memory_bytes = memory.data_size(&store);

    Ok(Tier2PluginOutcome {
        vault_gen: req.vault_gen,
        plugin_id: req.plugin_id.clone(),
        block_id: req.block_id.clone(),
        result,
        fuel_consumed,
        final_memory_bytes,
        worker_thread_id: thread::current().id(),
    })
}

struct WorkerJob {
    wasm_bytes: Vec<u8>,
    request: Tier2PluginRequest,
    reply_tx: mpsc::Sender<Result<Tier2PluginOutcome, (u64, CoreError)>>,
}

/// Dedicated background worker thread hosting zero-import `wasmi` execution for Tier 2 blocks.
pub struct Tier2PluginWorker {
    job_tx: mpsc::Sender<WorkerJob>,
    worker_thread_id: thread::ThreadId,
    _handle: thread::JoinHandle<()>,
}

impl Tier2PluginWorker {
    pub fn spawn() -> Self {
        let (job_tx, job_rx) = mpsc::channel::<WorkerJob>();
        let (tid_tx, tid_rx) = mpsc::channel::<thread::ThreadId>();

        let handle = thread::Builder::new()
            .name("gpui-tier2-wasmi".to_string())
            .spawn(move || {
                let _ = tid_tx.send(thread::current().id());
                while let Ok(job) = job_rx.recv() {
                    let vault_gen = job.request.vault_gen;
                    let res = execute_tier2_wasm_sync(&job.wasm_bytes, &job.request)
                        .map_err(|err| (vault_gen, err));
                    let _ = job.reply_tx.send(res);
                }
            })
            .expect("spawn gpui-tier2-wasmi worker thread");

        let worker_thread_id = tid_rx
            .recv()
            .expect("receive tier2 wasmi worker thread id");

        Self {
            job_tx,
            worker_thread_id,
            _handle: handle,
        }
    }

    pub fn worker_thread_id(&self) -> thread::ThreadId {
        self.worker_thread_id
    }

    /// Dispatch a Tier 2 WASM job onto the dedicated worker thread and return a receiver handle.
    pub fn submit(
        &self,
        wasm_bytes: Vec<u8>,
        request: Tier2PluginRequest,
    ) -> mpsc::Receiver<Result<Tier2PluginOutcome, (u64, CoreError)>> {
        let (reply_tx, reply_rx) = mpsc::channel();
        let vault_gen = request.vault_gen;
        if self
            .job_tx
            .send(WorkerJob {
                wasm_bytes,
                request,
                reply_tx: reply_tx.clone(),
            })
            .is_err()
        {
            let _ = reply_tx.send(Err((
                vault_gen,
                execution_failed("Tier 2 WASM worker thread exited"),
            )));
        }
        reply_rx
    }
}
