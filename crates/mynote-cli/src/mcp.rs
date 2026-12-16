//! Local stdio MCP (Model Context Protocol) server for notebook read/write operations.
//!
//! Security & architecture invariants:
//! - Stdio transport only (newline-delimited JSON-RPC 2.0); never listens on HTTP/SSE/WS.
//! - Notebook read/write scope only (no clipboard, no Tier 2 Vault decrypt/lock/unlock,
//!   no irreversible trash empty/expedite/confirm, no device/keyring/space admin).
//! - Stateless across tool calls; never creates or opens `mynote.db` during `initialize` or
//!   `tools/list`, and refuses uninitialized vaults without creating files.
//! - Mutations route through live Daemon LocalIpc (`try_daemon_apply`) first, falling back to
//!   offline `LocalStore` when the daemon is not running.

use crate::local_ipc::{ApplyMeta, ApplyRequest, LocalIpcResponse};
use crate::output::{CliEnvelope, CliErrorBody, CliMeta};
use crate::runner::try_daemon_apply;
use crate::wasm_host::WasmPluginHost;
use mynote_core::error::{CoreError, ErrorCode};
use mynote_store::store::{BlockDetailDto, BufferDto, DeleteReceipt, LocalStore, WriteReceipt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::time::Instant;

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";
const DEFAULT_LIST_LIMIT: usize = 20;
const DEFAULT_HISTORY_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;

/// Run the newline-delimited JSON-RPC 2.0 MCP server over stdin/stdout until EOF.
pub fn run_mcp_stdio(data_dir: &Path, actor: &str) -> i32 {
    let stdin = io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut writer = io::BufWriter::new(stdout.lock());
    let mut line = String::new();

    loop {
        line.clear();
        let bytes = match reader.read_line(&mut line) {
            Ok(n) => n,
            Err(err) => {
                let _ = writeln!(io::stderr(), "mynote mcp: stdin read error: {err}");
                return 1;
            }
        };
        if bytes == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.trim().is_empty() {
            continue;
        }
        if let Some(resp) = handle_json_line(trimmed, data_dir, actor) {
            let encoded = match serde_json::to_string(&resp) {
                Ok(s) => s,
                Err(err) => {
                    let _ = writeln!(io::stderr(), "mynote mcp: failed encoding response: {err}");
                    return 1;
                }
            };
            if writeln!(writer, "{encoded}").is_err() || writer.flush().is_err() {
                break;
            }
        }
    }

    0
}

pub(crate) fn handle_json_line(line: &str, data_dir: &Path, actor: &str) -> Option<Value> {
    let parsed: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(err) => {
            return Some(jsonrpc_error(Value::Null, -32700, format!("Parse error: {err}")));
        }
    };

    let Some(obj) = parsed.as_object() else {
        return Some(jsonrpc_error(
            Value::Null,
            -32600,
            "Invalid Request: JSON-RPC message must be an object",
        ));
    };

    let id = obj.get("id").cloned();
    let valid_jsonrpc = obj.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
    let method = obj.get("method").and_then(Value::as_str);

    let (Some(method), true) = (method, valid_jsonrpc) else {
        return Some(jsonrpc_error(
            id.unwrap_or(Value::Null),
            -32600,
            "Invalid Request: expected jsonrpc=\"2.0\" and string method",
        ));
    };

    // JSON-RPC notifications have no `id` and must never receive a response.
    let req_id = id?;

    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "initialize" => Some(jsonrpc_ok(req_id, handle_initialize(&params))),
        "ping" => Some(jsonrpc_ok(req_id, json!({}))),
        "tools/list" => Some(jsonrpc_ok(req_id, json!({ "tools": tool_definitions() }))),
        "tools/call" => Some(handle_tools_call(req_id, &params, data_dir, actor)),
        _ => Some(jsonrpc_error(
            req_id,
            -32601,
            format!("Method not found: {method}"),
        )),
    }
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

fn handle_initialize(params: &Value) -> Value {
    let requested = params
        .as_object()
        .and_then(|o| o.get("protocolVersion"))
        .and_then(Value::as_str);
    let negotiated = requested
        .filter(|v| SUPPORTED_PROTOCOL_VERSIONS.contains(v))
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);

    json!({
        "protocolVersion": negotiated,
        "capabilities": {
            "tools": {
                "listChanged": false
            }
        },
        "serverInfo": {
            "name": "mynote",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": "Local-first mynote notebook MCP (no clipboard, no Vault decryption). Call mynote_block_get before mutating a block and pass all head_op_ids as expected_heads. Locked Tier 2 blocks are redacted and read-only. Deletions move blocks to trash only."
    })
}

fn handle_tools_call(req_id: Value, params: &Value, data_dir: &Path, actor: &str) -> Value {
    let Some(obj) = params.as_object() else {
        return jsonrpc_error(req_id, -32602, "Invalid params: expected object");
    };
    let Some(name) = obj.get("name").and_then(Value::as_str) else {
        return jsonrpc_error(req_id, -32602, "Invalid params: missing tool name");
    };

    if !is_known_tool(name) {
        return jsonrpc_error(req_id, -32602, format!("Unknown tool: {name}"));
    }

    let raw_args = match obj.get("arguments") {
        None | Some(Value::Null) => Value::Object(serde_json::Map::new()),
        Some(v @ Value::Object(_)) => v.clone(),
        Some(_) => {
            let err = CoreError::new(
                ErrorCode::InvalidArgument,
                "tool arguments must be a JSON object",
                "Pass a JSON object matching the tool inputSchema",
            );
            return jsonrpc_ok(req_id, tool_error_result(&err));
        }
    };

    let started = Instant::now();
    match dispatch_tool(name, raw_args, data_dir, actor, started) {
        Ok((data, meta)) => jsonrpc_ok(req_id, tool_ok_result(data, meta)),
        Err(err) => jsonrpc_ok(req_id, tool_error_result(&err)),
    }
}

fn tool_ok_result(data: Value, meta: CliMeta) -> Value {
    let payload = json!({
        "ok": true,
        "data": data,
        "meta": meta,
    });
    let text = serde_json::to_string(&payload).expect("tool success serialization");
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false,
    })
}

fn tool_error_result(err: &CoreError) -> Value {
    let env = CliEnvelope::err(
        err,
        CliMeta {
            local_op_count_pending: 0,
            sync_state: "error".to_string(),
            redacted_locked_count: 0,
            duration_ms: 0,
        },
    );
    let body: CliErrorBody = env.error.expect("CliEnvelope::err always sets error");
    let payload = json!({
        "ok": false,
        "error": body,
    });
    let text = serde_json::to_string(&payload).expect("tool error serialization");
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": true,
    })
}

fn is_known_tool(name: &str) -> bool {
    matches!(
        name,
        "mynote_buf_ls"
            | "mynote_buf_create"
            | "mynote_buf_rename"
            | "mynote_ls"
            | "mynote_search"
            | "mynote_block_get"
            | "mynote_block_history"
            | "mynote_add"
            | "mynote_block_update"
            | "mynote_block_append"
            | "mynote_block_move"
            | "mynote_block_revert"
            | "mynote_block_delete"
            | "mynote_trash_ls"
            | "mynote_trash_restore"
    )
}

fn parse_args<T: DeserializeOwned>(raw: Value) -> Result<T, CoreError> {
    serde_json::from_value(raw).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid tool arguments: {e}"),
            "Check parameter names and types against the tool schema",
        )
    })
}

fn parse_limit(raw: Option<i64>, default: usize) -> Result<usize, CoreError> {
    match raw {
        None => Ok(default),
        Some(v) if v <= 0 => Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("limit must be >= 1 (got {v})"),
            format!("Pass an integer between 1 and {MAX_LIMIT}"),
        )),
        Some(v) => Ok((v as usize).min(MAX_LIMIT)),
    }
}

fn parse_positive_usize(raw: Option<i64>, field: &str) -> Result<Option<usize>, CoreError> {
    match raw {
        None => Ok(None),
        Some(v) if v <= 0 => Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("{field} must be >= 1 (got {v})"),
            format!("Pass a positive integer for {field}"),
        )),
        Some(v) => Ok(Some(v as usize)),
    }
}

fn ensure_vault_initialized(data_dir: &Path) -> Result<(), CoreError> {
    if data_dir.join("mynote.db").is_file() {
        return Ok(());
    }
    Err(CoreError::new(
        ErrorCode::NotFound,
        format!("mynote vault is not initialized at '{}'", data_dir.display()),
        "Initialize locally via 'mynote buf ls' or join a cloud space via 'mynote device bootstrap' / 'mynote device claim'",
    ))
}

fn store_meta(store: &LocalStore, started: Instant, redacted_override: Option<usize>) -> CliMeta {
    CliMeta {
        local_op_count_pending: store.pending_op_count(),
        sync_state: store.sync_state_label().to_string(),
        redacted_locked_count: redacted_override.unwrap_or_else(|| store.redacted_locked_count()),
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

fn daemon_meta(resp: &LocalIpcResponse, started: Instant) -> CliMeta {
    CliMeta {
        local_op_count_pending: resp.pending_ops.unwrap_or(0),
        sync_state: resp.sync_state.clone().unwrap_or_else(|| "synced".to_string()),
        redacted_locked_count: 0,
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

fn encode_json<T: Serialize>(value: &T) -> Result<Value, CoreError> {
    serde_json::to_value(value).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed encoding response: {e}"),
            "Retry or inspect store integrity",
        )
    })
}

fn decode_daemon_data<T: DeserializeOwned>(resp: &LocalIpcResponse) -> Result<T, CoreError> {
    let data = resp.data.clone().ok_or_else(|| {
        CoreError::new(
            ErrorCode::IntegrityError,
            "daemon IPC response missing data payload",
            "Restart local daemon or inspect daemon logs",
        )
    })?;
    serde_json::from_value(data).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed decoding daemon response: {e}"),
            "Restart local daemon if binary versions differ",
        )
    })
}

fn check_unlocked_block(data_dir: &Path, id: &str) -> Result<BlockDetailDto, CoreError> {
    let store = LocalStore::open(data_dir)?;
    let detail = store.get_block(id)?;
    if detail.is_locked {
        return Err(CoreError::new(
            ErrorCode::BlockLocked,
            format!("block '{id}' is locked (Tier 2 Vault)"),
            "Unlock the block interactively in desktop UI before modifying",
        ));
    }
    Ok(detail)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BufCreateArgs {
    name: String,
    after: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BufRenameArgs {
    buf: String,
    new_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LsArgs {
    buf: Option<String>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
    buf: Option<String>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockGetArgs {
    id: String,
    max_chars: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockHistoryArgs {
    id: String,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddArgs {
    content: String,
    buf: Option<String>,
    lang: Option<String>,
    #[serde(default)]
    format: bool,
    after_id: Option<String>,
    idempotency_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockUpdateArgs {
    id: String,
    content: String,
    expected_heads: Vec<String>,
    #[serde(default)]
    allow_empty: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockAppendArgs {
    id: String,
    text: String,
    #[serde(default)]
    expected_heads: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockMoveArgs {
    id: String,
    to_buf: Option<String>,
    after_id: Option<String>,
    before_id: Option<String>,
    lang: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockRevertArgs {
    id: String,
    to_op: Option<String>,
    undo_actor: Option<String>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockDeleteArgs {
    id: String,
    expected_heads: Vec<String>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrashRestoreArgs {
    id: String,
    #[serde(default)]
    dry_run: bool,
}

fn dispatch_tool(
    name: &str,
    raw_args: Value,
    data_dir: &Path,
    actor: &str,
    started: Instant,
) -> Result<(Value, CliMeta), CoreError> {
    ensure_vault_initialized(data_dir)?;

    match name {
        "mynote_buf_ls" => {
            let _: EmptyArgs = parse_args(raw_args)?;
            let store = LocalStore::open(data_dir)?;
            let bufs = store.list_buffers()?;
            Ok((encode_json(&bufs)?, store_meta(&store, started, None)))
        }
        "mynote_buf_create" => {
            let args: BufCreateArgs = parse_args(raw_args)?;
            if let Some(resp) = try_daemon_apply(
                data_dir,
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::CreateBuffer {
                    name: args.name.clone(),
                    after: args.after.clone(),
                },
                true,
            )? {
                let dto: BufferDto = decode_daemon_data(&resp)?;
                return Ok((encode_json(&dto)?, daemon_meta(&resp, started)));
            }
            let mut store = LocalStore::open(data_dir)?;
            let dto = store.create_buffer(&args.name, args.after.as_deref(), actor)?;
            Ok((encode_json(&dto)?, store_meta(&store, started, None)))
        }
        "mynote_buf_rename" => {
            let args: BufRenameArgs = parse_args(raw_args)?;
            if let Some(resp) = try_daemon_apply(
                data_dir,
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::RenameBuffer {
                    buf: args.buf.clone(),
                    new_name: args.new_name.clone(),
                },
                true,
            )? {
                let dto: BufferDto = decode_daemon_data(&resp)?;
                return Ok((encode_json(&dto)?, daemon_meta(&resp, started)));
            }
            let mut store = LocalStore::open(data_dir)?;
            let dto = store.rename_buffer(&args.buf, &args.new_name, actor)?;
            Ok((encode_json(&dto)?, store_meta(&store, started, None)))
        }
        "mynote_ls" => {
            let args: LsArgs = parse_args(raw_args)?;
            let limit = parse_limit(args.limit, DEFAULT_LIST_LIMIT)?;
            let store = LocalStore::open(data_dir)?;
            let items = store.list_blocks(args.buf.as_deref(), limit)?;
            let redacted = items.iter().filter(|b| b.redacted).count();
            Ok((encode_json(&items)?, store_meta(&store, started, Some(redacted))))
        }
        "mynote_search" => {
            let args: SearchArgs = parse_args(raw_args)?;
            let limit = parse_limit(args.limit, DEFAULT_LIST_LIMIT)?;
            let store = LocalStore::open(data_dir)?;
            let items = store.search_blocks(&args.query, args.buf.as_deref(), limit)?;
            Ok((encode_json(&items)?, store_meta(&store, started, Some(0))))
        }
        "mynote_block_get" => {
            let args: BlockGetArgs = parse_args(raw_args)?;
            let max_chars = parse_positive_usize(args.max_chars, "max_chars")?;
            let store = LocalStore::open(data_dir)?;
            let mut detail = store.get_block(&args.id)?;
            if let Some(limit) = max_chars {
                if let Some(ref mut c) = detail.content {
                    *c = c.chars().take(limit).collect();
                }
                for v in &mut detail.versions {
                    if let Some(ref mut c) = v.content {
                        *c = c.chars().take(limit).collect();
                    }
                }
            }
            let redacted = usize::from(detail.redacted);
            Ok((encode_json(&detail)?, store_meta(&store, started, Some(redacted))))
        }
        "mynote_block_history" => {
            let args: BlockHistoryArgs = parse_args(raw_args)?;
            let limit = parse_limit(args.limit, DEFAULT_HISTORY_LIMIT)?;
            let store = LocalStore::open(data_dir)?;
            let entries = store.block_history(&args.id, limit)?;
            Ok((encode_json(&entries)?, store_meta(&store, started, None)))
        }
        "mynote_add" => {
            let args: AddArgs = parse_args(raw_args)?;
            let buf = args.buf.unwrap_or_else(|| "scratch".to_string());
            let mut effective_lang = args
                .lang
                .clone()
                .unwrap_or_else(|| mynote_store::store::sniff_language(&args.content));
            let mut effective_actor = actor.to_string();
            let final_text = if args.format {
                let host = WasmPluginHost::with_data_dir(data_dir.to_path_buf());
                let outcome =
                    crate::formatters::format_content_with_host(&args.content, &effective_lang, None, &host)?;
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
                args.content
            };

            if let Some(resp) = try_daemon_apply(
                data_dir,
                ApplyMeta {
                    actor: effective_actor.clone(),
                    idempotency_key: args.idempotency_key.clone(),
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::AddBlock {
                    buffer: buf.clone(),
                    content: final_text.clone(),
                    lang: Some(effective_lang.clone()),
                    after_id: args.after_id.clone(),
                    create_named_buffer_if_missing: false,
                },
                true,
            )? {
                let receipt: WriteReceipt = decode_daemon_data(&resp)?;
                return Ok((encode_json(&receipt)?, daemon_meta(&resp, started)));
            }

            let mut store = LocalStore::open(data_dir)?;
            let receipt = store.add_block(
                &buf,
                &final_text,
                Some(&effective_lang),
                args.after_id.as_deref(),
                &effective_actor,
                args.idempotency_key.as_deref(),
            )?;
            Ok((encode_json(&receipt)?, store_meta(&store, started, None)))
        }
        "mynote_block_update" => {
            let args: BlockUpdateArgs = parse_args(raw_args)?;
            if args.expected_heads.is_empty() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "missing required expected_heads",
                    "Call mynote_block_get to fetch head_op_ids, then pass all leaves in expected_heads",
                ));
            }
            if args.content.is_empty() && !args.allow_empty {
                let detail = check_unlocked_block(data_dir, &args.id)?;
                if detail.content.as_deref().is_some_and(|c| !c.is_empty()) {
                    return Err(CoreError::new(
                        ErrorCode::EmptyStdinRefused,
                        "refusing to overwrite non-empty block with empty content",
                        "Pass allow_empty: true to clear content, or use mynote_block_delete to move it to trash",
                    ));
                }
            }
            if let Some(resp) = try_daemon_apply(
                data_dir,
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: args.allow_empty,
                    force: false,
                },
                ApplyRequest::UpdateBlock {
                    id: args.id.clone(),
                    content: args.content.clone(),
                    expected_heads: args.expected_heads.clone(),
                    lang: None,
                },
                true,
            )? {
                let receipt: WriteReceipt = decode_daemon_data(&resp)?;
                return Ok((encode_json(&receipt)?, daemon_meta(&resp, started)));
            }
            let mut store = LocalStore::open(data_dir)?;
            let receipt = store.update_block(&args.id, &args.content, &args.expected_heads, false, actor)?;
            Ok((encode_json(&receipt)?, store_meta(&store, started, None)))
        }
        "mynote_block_append" => {
            let args: BlockAppendArgs = parse_args(raw_args)?;
            if let Some(resp) = try_daemon_apply(
                data_dir,
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::AppendBlock {
                    id: args.id.clone(),
                    text: args.text.clone(),
                    expected_heads: args.expected_heads.clone(),
                },
                true,
            )? {
                let receipt: WriteReceipt = decode_daemon_data(&resp)?;
                return Ok((encode_json(&receipt)?, daemon_meta(&resp, started)));
            }
            let mut store = LocalStore::open(data_dir)?;
            let exp_opt = if args.expected_heads.is_empty() {
                None
            } else {
                Some(args.expected_heads.as_slice())
            };
            let receipt = store.append_block(&args.id, &args.text, exp_opt, actor)?;
            Ok((encode_json(&receipt)?, store_meta(&store, started, None)))
        }
        "mynote_block_move" => {
            let args: BlockMoveArgs = parse_args(raw_args)?;
            if args.to_buf.is_none()
                && args.after_id.is_none()
                && args.before_id.is_none()
                && args.lang.is_none()
            {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "specify at least one of to_buf, after_id, before_id, or lang",
                    "Provide at least one move or language field",
                ));
            }
            let _ = check_unlocked_block(data_dir, &args.id)?;
            if let Some(resp) = try_daemon_apply(
                data_dir,
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::MoveBlock {
                    id: args.id.clone(),
                    to_buf: args.to_buf.clone(),
                    after_id: args.after_id.clone(),
                    before_id: args.before_id.clone(),
                    lang: args.lang.clone(),
                },
                true,
            )? {
                let receipt: WriteReceipt = decode_daemon_data(&resp)?;
                return Ok((encode_json(&receipt)?, daemon_meta(&resp, started)));
            }
            let mut store = LocalStore::open(data_dir)?;
            let receipt = store.move_block(
                &args.id,
                args.to_buf.as_deref(),
                args.after_id.as_deref(),
                args.before_id.as_deref(),
                args.lang.as_deref(),
                actor,
            )?;
            Ok((encode_json(&receipt)?, store_meta(&store, started, None)))
        }
        "mynote_block_revert" => {
            let args: BlockRevertArgs = parse_args(raw_args)?;
            if args.to_op.is_none() && args.undo_actor.is_none() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "specify either to_op or undo_actor",
                    "Call mynote_block_history first to inspect historical op_ids",
                ));
            }
            if args.to_op.is_some() && args.undo_actor.is_some() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "specify either to_op or undo_actor, not both",
                    "Pass only one revert selector",
                ));
            }
            let _ = check_unlocked_block(data_dir, &args.id)?;
            if args.dry_run {
                let store = LocalStore::open(data_dir)?;
                let preview = store.preview_revert_block(
                    &args.id,
                    args.to_op.as_deref(),
                    args.undo_actor.as_deref(),
                )?;
                return Ok((encode_json(&preview)?, store_meta(&store, started, None)));
            }
            if let Some(resp) = try_daemon_apply(
                data_dir,
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::RevertBlock {
                    id: args.id.clone(),
                    to_op: args.to_op.clone(),
                    undo_actor: args.undo_actor.clone(),
                },
                true,
            )? {
                let receipt: WriteReceipt = decode_daemon_data(&resp)?;
                return Ok((encode_json(&receipt)?, daemon_meta(&resp, started)));
            }
            let mut store = LocalStore::open(data_dir)?;
            let resolved =
                store.resolve_revert_target(&args.id, args.to_op.as_deref(), args.undo_actor.as_deref())?;
            let receipt = store.revert_block(&args.id, &resolved.target.op_id, actor)?;
            Ok((encode_json(&receipt)?, store_meta(&store, started, None)))
        }
        "mynote_block_delete" => {
            let args: BlockDeleteArgs = parse_args(raw_args)?;
            if args.expected_heads.is_empty() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "missing required expected_heads",
                    "Call mynote_block_get to fetch head_op_ids, then pass all leaves in expected_heads",
                ));
            }
            {
                let store = LocalStore::open(data_dir)?;
                let detail = store.get_block(&args.id)?;
                if detail.is_locked {
                    return Err(CoreError::new(
                        ErrorCode::BlockLocked,
                        format!("block '{}' is locked (Tier 2 Vault)", args.id),
                        "Unlock the block interactively in desktop UI before deleting",
                    ));
                }
                if args.dry_run {
                    let exp_set: BTreeSet<String> = args.expected_heads.iter().cloned().collect();
                    let act_set: BTreeSet<String> = detail.head_op_ids.iter().cloned().collect();
                    if exp_set != act_set {
                        return Err(CoreError::new(
                            ErrorCode::HeadMismatch,
                            format!("block {} heads changed concurrently", args.id),
                            format!("Call mynote_block_get on {} and retry", args.id),
                        )
                        .with_details(json!({
                            "expected_heads": args.expected_heads,
                            "actual_heads": detail.head_op_ids,
                        })));
                    }
                    let preview = json!({
                        "dry_run": true,
                        "block_id": detail.id,
                        "buffer_id": detail.buffer_id,
                        "head_op_ids": detail.head_op_ids,
                        "in_trash": true,
                        "shred_not_before_ms": Value::Null,
                        "shred_state": "pending_sync",
                    });
                    return Ok((preview, store_meta(&store, started, None)));
                }
            }
            if let Some(resp) = try_daemon_apply(
                data_dir,
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::DeleteBlock {
                    id: args.id.clone(),
                    expected_heads: args.expected_heads.clone(),
                    dry_run: false,
                },
                true,
            )? {
                let receipt: DeleteReceipt = decode_daemon_data(&resp)?;
                return Ok((encode_json(&receipt)?, daemon_meta(&resp, started)));
            }
            let mut store = LocalStore::open(data_dir)?;
            let receipt = store.delete_block(&args.id, Some(&args.expected_heads), actor)?;
            Ok((encode_json(&receipt)?, store_meta(&store, started, None)))
        }
        "mynote_trash_ls" => {
            let _: EmptyArgs = parse_args(raw_args)?;
            let store = LocalStore::open(data_dir)?;
            let items = store.list_trash()?;
            let redacted = items.iter().filter(|i| i.is_locked).count();
            Ok((encode_json(&items)?, store_meta(&store, started, Some(redacted))))
        }
        "mynote_trash_restore" => {
            let args: TrashRestoreArgs = parse_args(raw_args)?;
            if args.dry_run {
                let store = LocalStore::open(data_dir)?;
                let trash = store.list_trash()?;
                let found = trash.into_iter().find(|t| t.id == args.id).ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::NotFound,
                        format!("block '{}' is not in the recycle bin", args.id),
                        "Call mynote_trash_ls to list restorable blocks",
                    )
                })?;
                let preview = json!({
                    "dry_run": true,
                    "block_id": found.id,
                    "buffer_id": found.buffer_id,
                    "shred_state": found.shred_state,
                });
                return Ok((preview, store_meta(&store, started, None)));
            }
            if let Some(resp) = try_daemon_apply(
                data_dir,
                ApplyMeta {
                    actor: actor.to_string(),
                    idempotency_key: None,
                    allow_empty: true,
                    force: false,
                },
                ApplyRequest::RestoreTrash { id: args.id.clone() },
                true,
            )? {
                let receipt: WriteReceipt = decode_daemon_data(&resp)?;
                return Ok((encode_json(&receipt)?, daemon_meta(&resp, started)));
            }
            let mut store = LocalStore::open(data_dir)?;
            let receipt = store.restore_trash(&args.id, actor)?;
            Ok((encode_json(&receipt)?, store_meta(&store, started, None)))
        }
        _ => Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("unknown tool: {name}"),
            "Call tools/list to inspect available tools",
        )),
    }
}

fn tool_def(
    name: &str,
    description: &str,
    properties: Value,
    required: &[&str],
    read_only: bool,
    destructive: bool,
    idempotent: bool,
) -> Value {
    let mut schema = serde_json::Map::new();
    schema.insert("type".to_string(), json!("object"));
    schema.insert("properties".to_string(), properties);
    if !required.is_empty() {
        schema.insert("required".to_string(), json!(required));
    }
    schema.insert("additionalProperties".to_string(), json!(false));

    json!({
        "name": name,
        "description": description,
        "inputSchema": Value::Object(schema),
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "idempotentHint": idempotent,
            "openWorldHint": false,
        }
    })
}

fn tool_definitions() -> Vec<Value> {
    vec![
        tool_def(
            "mynote_buf_ls",
            "List active notebook buffers in display order with active block counts.",
            json!({}),
            &[],
            true,
            false,
            true,
        ),
        tool_def(
            "mynote_buf_create",
            "Create a new notebook buffer.",
            json!({
                "name": { "type": "string", "description": "Display name for the new buffer." },
                "after": { "type": "string", "description": "Optional buffer name or ULID to insert after." }
            }),
            &["name"],
            false,
            false,
            false,
        ),
        tool_def(
            "mynote_buf_rename",
            "Rename an existing notebook buffer.",
            json!({
                "buf": { "type": "string", "description": "Target buffer name or ULID." },
                "new_name": { "type": "string", "description": "New buffer display name." }
            }),
            &["buf", "new_name"],
            false,
            false,
            true,
        ),
        tool_def(
            "mynote_ls",
            "List recent active blocks (summary-first). Locked Tier 2 blocks are redacted.",
            json!({
                "buf": { "type": "string", "description": "Optional buffer name or ULID filter." },
                "limit": { "type": "integer", "description": "Maximum blocks to return (1-200, default 20)." }
            }),
            &[],
            true,
            false,
            true,
        ),
        tool_def(
            "mynote_search",
            "Full-text search across unlocked active blocks using SQLite FTS5.",
            json!({
                "query": { "type": "string", "description": "FTS5 search query." },
                "buf": { "type": "string", "description": "Optional buffer name or ULID filter." },
                "limit": { "type": "integer", "description": "Maximum results to return (1-200, default 20)." }
            }),
            &["query"],
            true,
            false,
            true,
        ),
        tool_def(
            "mynote_block_get",
            "Read a single block's content, versions, and head_op_ids. Locked Tier 2 blocks return redacted metadata only.",
            json!({
                "id": { "type": "string", "description": "Target block ULID." },
                "max_chars": { "type": "integer", "description": "Optional maximum Unicode characters to return per content field." }
            }),
            &["id"],
            true,
            false,
            true,
        ),
        tool_def(
            "mynote_block_history",
            "List historical op metadata for a block (without exposing Tier 2 locked plaintext).",
            json!({
                "id": { "type": "string", "description": "Target block ULID." },
                "limit": { "type": "integer", "description": "Maximum history entries (1-200, default 50)." }
            }),
            &["id"],
            true,
            false,
            true,
        ),
        tool_def(
            "mynote_add",
            "Create a new note block in a buffer (default \"scratch\"). Offline writes succeed locally.",
            json!({
                "content": { "type": "string", "description": "UTF-8 block text content." },
                "buf": { "type": "string", "description": "Target buffer name or ULID (default \"scratch\")." },
                "lang": { "type": "string", "description": "Optional language tag (auto-detected when omitted)." },
                "format": { "type": "boolean", "description": "Format content before saving (fails with zero writes on syntax error)." },
                "after_id": { "type": "string", "description": "Optional block ULID to insert immediately after." },
                "idempotency_key": { "type": "string", "description": "Optional idempotency key to avoid duplicate inserts on retry." }
            }),
            &["content"],
            false,
            false,
            false,
        ),
        tool_def(
            "mynote_block_update",
            "Replace a block's content or merge multi-leaf conflicts. Must pass all current head_op_ids in expected_heads.",
            json!({
                "id": { "type": "string", "description": "Target block ULID." },
                "content": { "type": "string", "description": "Replacement UTF-8 content." },
                "expected_heads": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "All current leaf op_ids from mynote_block_get."
                },
                "allow_empty": { "type": "boolean", "description": "Set true to explicitly allow clearing a non-empty block." }
            }),
            &["id", "content", "expected_heads"],
            false,
            false,
            false,
        ),
        tool_def(
            "mynote_block_append",
            "Append text to a single-leaf unlocked block.",
            json!({
                "id": { "type": "string", "description": "Target block ULID." },
                "text": { "type": "string", "description": "UTF-8 text to append." },
                "expected_heads": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional expected head op_id(s) for optimistic concurrency."
                }
            }),
            &["id", "text"],
            false,
            false,
            false,
        ),
        tool_def(
            "mynote_block_move",
            "Move an unlocked block to another buffer, reorder it, or update its language tag.",
            json!({
                "id": { "type": "string", "description": "Target block ULID." },
                "to_buf": { "type": "string", "description": "Destination buffer name or ULID." },
                "after_id": { "type": "string", "description": "Place after this block ULID." },
                "before_id": { "type": "string", "description": "Place before this block ULID." },
                "lang": { "type": "string", "description": "New language tag." }
            }),
            &["id"],
            false,
            false,
            false,
        ),
        tool_def(
            "mynote_block_revert",
            "Revert a single-leaf unlocked block to an earlier op_id or before a specific actor's edits.",
            json!({
                "id": { "type": "string", "description": "Target block ULID." },
                "to_op": { "type": "string", "description": "Target historical op_id to revert to (mutually exclusive with undo_actor)." },
                "undo_actor": { "type": "string", "description": "Revert to the latest version not authored by this actor (mutually exclusive with to_op)." },
                "dry_run": { "type": "boolean", "description": "Preview revert target without modifying the database." }
            }),
            &["id"],
            false,
            false,
            false,
        ),
        tool_def(
            "mynote_block_delete",
            "Soft-delete an unlocked block to the recycle bin (recoverable via mynote_trash_restore).",
            json!({
                "id": { "type": "string", "description": "Target block ULID." },
                "expected_heads": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "All current leaf op_ids from mynote_block_get."
                },
                "dry_run": { "type": "boolean", "description": "Preview deletion without modifying the database." }
            }),
            &["id", "expected_heads"],
            false,
            true,
            false,
        ),
        tool_def(
            "mynote_trash_ls",
            "List soft-deleted blocks in the recycle bin.",
            json!({}),
            &[],
            true,
            false,
            true,
        ),
        tool_def(
            "mynote_trash_restore",
            "Restore a soft-deleted block from the recycle bin back to its buffer.",
            json!({
                "id": { "type": "string", "description": "Trashed block ULID." },
                "dry_run": { "type": "boolean", "description": "Preview restoration without modifying the database." }
            }),
            &["id"],
            false,
            false,
            false,
        ),
    ]
}
