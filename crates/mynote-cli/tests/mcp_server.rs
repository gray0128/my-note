use mynote_cli::daemon::{start_daemon, DaemonConfig};
use mynote_core::crypto::{encrypt_mnb1, encrypt_mnr1, KeyRecordV1};
use mynote_core::hlc::Hlc;
use mynote_core::ids::{BlockId, DeviceId, KeyId, MonotonicUlidGen, OpId, SmkKid};
use mynote_core::model::OpType;
use mynote_store::store::{LocalStore, RemoteBlockOpParams};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mynote")
}

fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = std::env::temp_dir().join(format!("mynote_mcp_test_{tag}_{ts}"));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

struct McpChild {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpChild {
    fn spawn(data_dir: &Path, extra_args: &[&str]) -> Self {
        let mut cmd = Command::new(bin());
        cmd.arg("--data-dir")
            .arg(data_dir)
            .args(extra_args)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().expect("spawn mynote mcp");
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        Self {
            child,
            stdin: Some(stdin),
            stdout,
            next_id: 1,
        }
    }

    fn send_raw_line(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin still open");
        writeln!(stdin, "{line}").expect("write line to mcp stdin");
        stdin.flush().expect("flush mcp stdin");
    }

    fn read_response(&mut self) -> Value {
        let mut line = String::new();
        let n = self
            .stdout
            .read_line(&mut line)
            .expect("read line from mcp stdout");
        assert!(n > 0, "unexpected EOF waiting for mcp response");
        assert!(line.ends_with('\n'), "response line must end with newline");
        serde_json::from_str(line.trim_end_matches(&['\r', '\n'][..]))
            .unwrap_or_else(|e| panic!("invalid JSON response from mcp: {e}\nraw: {line}"))
    }

    fn request(&mut self, method: &str, params: Option<Value>) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let mut req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
        });
        if let Some(p) = params {
            req.as_object_mut().unwrap().insert("params".into(), p);
        }
        self.send_raw_line(&serde_json::to_string(&req).unwrap());
        let resp = self.read_response();
        assert_eq!(resp["jsonrpc"], "2.0");
        assert_eq!(resp["id"], json!(id));
        resp
    }

    fn notify(&mut self, method: &str, params: Option<Value>) {
        let mut msg = json!({
            "jsonrpc": "2.0",
            "method": method,
        });
        if let Some(p) = params {
            msg.as_object_mut().unwrap().insert("params".into(), p);
        }
        self.send_raw_line(&serde_json::to_string(&msg).unwrap());
    }

    fn initialize(&mut self, protocol_version: &str) -> Value {
        let resp = self.request(
            "initialize",
            Some(json!({
                "protocolVersion": protocol_version,
                "capabilities": {},
                "clientInfo": { "name": "gemini-test", "version": "1.0.0" }
            })),
        );
        self.notify("notifications/initialized", Some(json!({})));
        resp
    }

    fn call_tool(&mut self, name: &str, arguments: Value) -> (bool, Value) {
        let resp = self.request(
            "tools/call",
            Some(json!({
                "name": name,
                "arguments": arguments,
            })),
        );
        assert!(
            resp.get("error").is_none(),
            "unexpected JSON-RPC error for tool {name}: {resp}"
        );
        let result = &resp["result"];
        let is_error = result["isError"].as_bool().expect("isError bool");
        let text = result["content"][0]["text"]
            .as_str()
            .expect("content[0].text string");
        let payload: Value =
            serde_json::from_str(text).unwrap_or_else(|e| panic!("tool text must be JSON: {e}\nraw: {text}"));
        (is_error, payload)
    }

    fn call_ok(&mut self, name: &str, arguments: Value) -> Value {
        let (is_error, payload) = self.call_tool(name, arguments);
        assert!(
            !is_error && payload["ok"] == true,
            "expected tool {name} to succeed, got isError={is_error} payload={payload}"
        );
        payload["data"].clone()
    }

    fn call_err(&mut self, name: &str, arguments: Value) -> Value {
        let (is_error, payload) = self.call_tool(name, arguments);
        assert!(
            is_error && payload["ok"] == false,
            "expected tool {name} to fail, got isError={is_error} payload={payload}"
        );
        payload["error"].clone()
    }

    fn close(mut self) -> i32 {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait mynote mcp exit");
        status.code().unwrap_or(-1)
    }
}

impl Drop for McpChild {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn assert_no_forbidden_gemini_schema_keys(v: &Value, tool_name: &str) {
    match v {
        Value::Object(map) => {
            for forbidden in ["oneOf", "anyOf", "allOf", "$ref", "$schema", "nullable"] {
                assert!(
                    !map.contains_key(forbidden),
                    "tool '{tool_name}' schema uses forbidden Gemini key '{forbidden}': {v}"
                );
            }
            for val in map.values() {
                assert_no_forbidden_gemini_schema_keys(val, tool_name);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                assert_no_forbidden_gemini_schema_keys(item, tool_name);
            }
        }
        _ => {}
    }
}

#[test]
fn mcp_handshake_gemini_schema_contract_and_uninitialized_vault_safety() {
    let dir = temp_dir("handshake_schema");
    let mut mcp = McpChild::spawn(&dir, &[]);

    // 1. Supported protocolVersion is echoed
    let init_resp = mcp.initialize("2025-06-18");
    assert_eq!(init_resp["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "mynote");
    assert_eq!(init_resp["result"]["capabilities"]["tools"]["listChanged"], false);

    // 2. notifications/initialized emitted zero output -> next stdout line is ping response
    let ping_resp = mcp.request("ping", None);
    assert_eq!(ping_resp["result"], json!({}));

    // 3. Unknown protocolVersion falls back cleanly
    let fallback_init = mcp.request(
        "initialize",
        Some(json!({
            "protocolVersion": "1999-01-01",
            "capabilities": {},
            "clientInfo": { "name": "legacy", "version": "0.1.0" }
        })),
    );
    assert_eq!(fallback_init["result"]["protocolVersion"], "2025-06-18");

    // 4. tools/list: exact 15 notebook tools, zero excluded capabilities, strict Gemini schemas
    let list_resp = mcp.request("tools/list", None);
    let tools = list_resp["result"]["tools"].as_array().expect("tools array");
    let names: BTreeSet<&str> = tools
        .iter()
        .map(|t| t["name"].as_str().expect("tool name"))
        .collect();
    let expected_names: BTreeSet<&str> = [
        "mynote_buf_ls",
        "mynote_buf_create",
        "mynote_buf_rename",
        "mynote_ls",
        "mynote_search",
        "mynote_block_get",
        "mynote_block_history",
        "mynote_add",
        "mynote_block_update",
        "mynote_block_append",
        "mynote_block_move",
        "mynote_block_revert",
        "mynote_block_delete",
        "mynote_trash_ls",
        "mynote_trash_restore",
    ]
    .into_iter()
    .collect();
    assert_eq!(names, expected_names);

    for name in &names {
        for forbidden in ["clip", "vault", "shred", "empty", "device", "keyring", "space"] {
            assert!(
                !name.contains(forbidden),
                "excluded capability '{forbidden}' leaked into tool name '{name}'"
            );
        }
    }

    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object", "tool {name} must have object schema");
        assert_eq!(
            schema["additionalProperties"], false,
            "tool {name} must forbid additionalProperties"
        );
        assert_no_forbidden_gemini_schema_keys(schema, name);
        let props = schema["properties"].as_object().expect("properties object");
        for (prop_name, prop_def) in props {
            let ty = prop_def["type"].as_str().unwrap_or_else(|| {
                panic!("tool {name} property {prop_name} must have scalar string type: {prop_def}")
            });
            assert!(
                ["string", "integer", "boolean", "array"].contains(&ty),
                "tool {name} property {prop_name} has unsupported type '{ty}'"
            );
            if ty == "array" {
                assert_eq!(
                    prop_def["items"]["type"], "string",
                    "tool {name} array property {prop_name} must have string items"
                );
            }
        }
    }

    // 5. Uninitialized vault guard: tools/call refuses without creating mynote.db
    let ls_err = mcp.call_err("mynote_ls", json!({}));
    assert_eq!(ls_err["code"], "NOT_FOUND");
    let add_err = mcp.call_err("mynote_add", json!({ "content": "should not initialize" }));
    assert_eq!(add_err["code"], "NOT_FOUND");
    assert!(
        !dir.join("mynote.db").exists(),
        "MCP handshake and uninitialized tool calls must never create mynote.db"
    );

    assert_eq!(mcp.close(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_full_notebook_crud_format_idempotency_revert_and_trash_roundtrip() {
    let dir = temp_dir("crud_roundtrip");
    // Seed a human-authored block so revert tests can undo agent:mcp later
    let revert_block_id = {
        let mut store = LocalStore::open(&dir).expect("init local store");
        let r = store
            .add_block("scratch", "human baseline v1", Some("text"), None, "human", None)
            .expect("seed human block");
        r.block_id
    };

    let mut mcp = McpChild::spawn(&dir, &[]);
    mcp.initialize("2025-06-18");

    // Buffers: list, create, rename
    let bufs = mcp.call_ok("mynote_buf_ls", json!({}));
    assert!(bufs.as_array().unwrap().iter().any(|b| b["name"] == "scratch"));
    let created_buf = mcp.call_ok("mynote_buf_create", json!({ "name": "work" }));
    let buf_id = created_buf["id"].as_str().unwrap().to_string();
    let renamed_buf = mcp.call_ok(
        "mynote_buf_rename",
        json!({ "buf": buf_id, "new_name": "projects" }),
    );
    assert_eq!(renamed_buf["name"], "projects");

    // Add with idempotency key + replay
    let add1 = mcp.call_ok(
        "mynote_add",
        json!({
            "content": "alpha mcp note",
            "buf": "scratch",
            "idempotency_key": "mcp-idem-1"
        }),
    );
    let b1_id = add1["block_id"].as_str().unwrap().to_string();
    let b1_op = add1["op_id"].as_str().unwrap().to_string();

    let add1_dup = mcp.call_ok(
        "mynote_add",
        json!({
            "content": "alpha mcp note",
            "buf": "scratch",
            "idempotency_key": "mcp-idem-1"
        }),
    );
    assert_eq!(add1_dup["block_id"], b1_id);
    assert_eq!(add1_dup["op_id"], b1_op);
    assert_eq!(add1_dup["idempotent_replay"], true);

    // Add with format: true (valid and invalid JSON)
    let fmt_ok = mcp.call_ok(
        "mynote_add",
        json!({
            "content": "{\"b\":1,\"a\":2}",
            "lang": "json",
            "format": true
        }),
    );
    let fmt_id = fmt_ok["block_id"].as_str().unwrap().to_string();
    let fmt_detail = mcp.call_ok("mynote_block_get", json!({ "id": fmt_id }));
    assert!(fmt_detail["content"].as_str().unwrap().contains('\n'));

    let count_before_bad_fmt = mcp
        .call_ok("mynote_ls", json!({ "limit": 50 }))
        .as_array()
        .unwrap()
        .len();
    let fmt_err = mcp.call_err(
        "mynote_add",
        json!({
            "content": "{broken json",
            "lang": "json",
            "format": true
        }),
    );
    assert_eq!(fmt_err["code"], "FORMAT_SYNTAX_ERROR");
    let count_after_bad_fmt = mcp
        .call_ok("mynote_ls", json!({ "limit": 50 }))
        .as_array()
        .unwrap()
        .len();
    assert_eq!(count_before_bad_fmt, count_after_bad_fmt);

    // Search + max_chars
    let hits = mcp.call_ok("mynote_search", json!({ "query": "alpha" }));
    assert!(hits.as_array().unwrap().iter().any(|h| h["id"] == b1_id));
    let truncated = mcp.call_ok("mynote_block_get", json!({ "id": b1_id, "max_chars": 5 }));
    assert_eq!(truncated["content"], "alpha");

    // Append
    let appended = mcp.call_ok("mynote_block_append", json!({ "id": b1_id, "text": "beta line" }));
    let app_head = appended["head_op_ids"][0].as_str().unwrap().to_string();

    // Update: empty expected_heads, stale head, empty content guard, valid update
    let empty_heads_err = mcp.call_err(
        "mynote_block_update",
        json!({ "id": b1_id, "content": "nope", "expected_heads": [] }),
    );
    assert_eq!(empty_heads_err["code"], "INVALID_ARGUMENT");

    let stale_err = mcp.call_err(
        "mynote_block_update",
        json!({ "id": b1_id, "content": "nope", "expected_heads": [b1_op] }),
    );
    assert_eq!(stale_err["code"], "HEAD_MISMATCH");
    assert_eq!(stale_err["details"]["actual_heads"], json!([app_head]));

    let empty_body_err = mcp.call_err(
        "mynote_block_update",
        json!({ "id": b1_id, "content": "", "expected_heads": [app_head] }),
    );
    assert_eq!(empty_body_err["code"], "EMPTY_STDIN_REFUSED");

    let updated = mcp.call_ok(
        "mynote_block_update",
        json!({
            "id": b1_id,
            "content": "updated via mcp",
            "expected_heads": [app_head]
        }),
    );
    let updated_head = updated["head_op_ids"][0].as_str().unwrap().to_string();
    let hist = mcp.call_ok("mynote_block_history", json!({ "id": b1_id }));
    assert_eq!(hist[0]["actor"], "agent:mcp");

    // Move: reject empty move, then move to renamed buffer "projects"
    let move_empty_err = mcp.call_err("mynote_block_move", json!({ "id": b1_id }));
    assert_eq!(move_empty_err["code"], "INVALID_ARGUMENT");
    mcp.call_ok(
        "mynote_block_move",
        json!({ "id": b1_id, "to_buf": "projects", "lang": "markdown" }),
    );
    let moved_detail = mcp.call_ok("mynote_block_get", json!({ "id": b1_id }));
    assert_eq!(moved_detail["buffer_id"], renamed_buf["id"]);
    assert_eq!(moved_detail["lang"], "markdown");

    // Revert: dry_run + undo_actor + to_op
    let rev_orig = mcp.call_ok("mynote_block_get", json!({ "id": revert_block_id }));
    let rev_h1 = rev_orig["head_op_ids"][0].as_str().unwrap().to_string();
    let rev_mcp = mcp.call_ok(
        "mynote_block_update",
        json!({
            "id": revert_block_id,
            "content": "mcp edit v2",
            "expected_heads": [rev_h1]
        }),
    );
    let mcp_op_id = rev_mcp["op_id"].as_str().unwrap().to_string();

    let rev_preview = mcp.call_ok(
        "mynote_block_revert",
        json!({
            "id": revert_block_id,
            "undo_actor": "agent:mcp",
            "dry_run": true
        }),
    );
    assert_eq!(rev_preview["dry_run"], true);
    assert_eq!(rev_preview["preview"], "human baseline v1");

    mcp.call_ok(
        "mynote_block_revert",
        json!({
            "id": revert_block_id,
            "undo_actor": "agent:mcp"
        }),
    );
    let after_undo = mcp.call_ok("mynote_block_get", json!({ "id": revert_block_id }));
    assert_eq!(after_undo["content"], "human baseline v1");

    mcp.call_ok(
        "mynote_block_revert",
        json!({
            "id": revert_block_id,
            "to_op": mcp_op_id
        }),
    );
    let after_to_op = mcp.call_ok("mynote_block_get", json!({ "id": revert_block_id }));
    assert_eq!(after_to_op["content"], "mcp edit v2");

    // Delete (dry_run head check + real delete) + trash ls + trash restore (dry_run + real)
    let del_dry_bad = mcp.call_err(
        "mynote_block_delete",
        json!({
            "id": b1_id,
            "expected_heads": [b1_op],
            "dry_run": true
        }),
    );
    assert_eq!(del_dry_bad["code"], "HEAD_MISMATCH");

    let del_dry_ok = mcp.call_ok(
        "mynote_block_delete",
        json!({
            "id": b1_id,
            "expected_heads": [updated_head],
            "dry_run": true
        }),
    );
    assert_eq!(del_dry_ok["dry_run"], true);
    assert_eq!(del_dry_ok["in_trash"], true);

    let del_real = mcp.call_ok(
        "mynote_block_delete",
        json!({
            "id": b1_id,
            "expected_heads": [updated_head]
        }),
    );
    assert_eq!(del_real["in_trash"], true);

    let trash = mcp.call_ok("mynote_trash_ls", json!({}));
    assert!(trash.as_array().unwrap().iter().any(|t| t["id"] == b1_id));

    let restore_preview = mcp.call_ok("mynote_trash_restore", json!({ "id": b1_id, "dry_run": true }));
    assert_eq!(restore_preview["dry_run"], true);

    mcp.call_ok("mynote_trash_restore", json!({ "id": b1_id }));
    let restored = mcp.call_ok("mynote_block_get", json!({ "id": b1_id }));
    assert_eq!(restored["content"], "updated via mcp");

    assert_eq!(mcp.close(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_multi_leaf_conflict_merge_and_tier2_locked_block_security_boundary() {
    let dir = temp_dir("conflict_and_locked");

    let (conflict_id, locked_id) = {
        let mut store = LocalStore::open(&dir).unwrap();
        let c1 = store
            .add_block("scratch", "base version", Some("text"), None, "human", None)
            .unwrap();
        let c_bid = BlockId::parse(&c1.block_id).unwrap();
        let c_p1 = OpId::parse(&c1.op_id).unwrap();
        let _c2 = store
            .update_block(&c1.block_id, "mac edit", &c1.head_op_ids, false, "human")
            .unwrap();

        let mut gen = MonotonicUlidGen::new();
        let remote_dev = DeviceId::parse("dev_omarchy001").unwrap();
        let remote_op = OpId::from_ulid(gen.next(1_795_521_700_000, [3u8; 10]));
        let remote_key = KeyId::from_ulid(gen.next(1_795_521_700_001, [4u8; 10]));
        let remote_bdek = [0x42u8; 32];
        let mnb1_r = encrypt_mnb1(
            c_bid.as_bytes(),
            remote_op,
            remote_key,
            &remote_bdek,
            "omarchy concurrent edit",
            [5u8; 24],
        )
        .unwrap();

        let kr_json: Value =
            serde_json::from_slice(&std::fs::read(dir.join("smk_keyring.local.json")).unwrap()).unwrap();
        let smk_kid_s = kr_json["current_smk_kid"].as_str().unwrap();
        let smk_hex = kr_json["generations"][smk_kid_s].as_str().unwrap();
        let mut smk = [0u8; 32];
        for i in 0..32 {
            smk[i] = u8::from_str_radix(&smk_hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        let smk_kid = SmkKid::parse(smk_kid_s).unwrap();
        let mnr1_r = encrypt_mnr1(
            smk_kid,
            &smk,
            1,
            &KeyRecordV1 {
                v: 1,
                key_id: remote_key,
                block_id: c_bid.0,
                tier: 1,
                created_hlc: Hlc::new(1_795_521_700_000, 0, remote_dev.clone()).canonical_string(),
                created_by: remote_dev.clone(),
                bdek: remote_bdek.to_vec(),
            },
            [6u8; 24],
        )
        .unwrap();
        store
            .apply_remote_block_op_for_sync(RemoteBlockOpParams {
                remote_device: remote_dev.clone(),
                block_id: c_bid,
                op_id: remote_op,
                parents: vec![c_p1],
                op_type: OpType::Update,
                hlc: Hlc::new(1_795_521_700_000, 0, remote_dev.clone()),
                tier: 1,
                key_id: remote_key,
                new_key_record: Some((1, mnr1_r)),
                mnb1: mnb1_r,
                public_hint: None,
            })
            .unwrap();

        let l1 = store
            .add_block(
                "scratch",
                "TOP_SECRET_CANARY_XYZ",
                Some("text"),
                None,
                "human",
                None,
            )
            .unwrap();
        let l_bid = BlockId::parse(&l1.block_id).unwrap();
        let l_p1 = OpId::parse(&l1.op_id).unwrap();
        let l_op = OpId::from_ulid(gen.next(1_795_521_800_000, [7u8; 10]));
        let l_key = KeyId::from_ulid(gen.next(1_795_521_800_001, [8u8; 10]));
        let l_mnr1 = encrypt_mnr1(
            smk_kid,
            &smk,
            1,
            &KeyRecordV1 {
                v: 1,
                key_id: l_key,
                block_id: l_bid.0,
                tier: 2,
                created_hlc: Hlc::new(1_795_521_800_000, 0, remote_dev.clone()).canonical_string(),
                created_by: remote_dev.clone(),
                bdek: vec![0x99; 93],
            },
            [9u8; 24],
        )
        .unwrap();
        store
            .apply_remote_block_op_for_sync(RemoteBlockOpParams {
                remote_device: remote_dev.clone(),
                block_id: l_bid,
                op_id: l_op,
                parents: vec![l_p1],
                op_type: OpType::Lock,
                hlc: Hlc::new(1_795_521_800_000, 0, remote_dev),
                tier: 2,
                key_id: l_key,
                new_key_record: Some((1, l_mnr1)),
                mnb1: vec![0xCC; 64],
                public_hint: Some("api key".into()),
            })
            .unwrap();
        store.set_local_meta("bootstrap_completed", "1").unwrap();
        (c1.block_id, l1.block_id)
    };

    let mut mcp = McpChild::spawn(&dir, &[]);
    mcp.initialize("2025-06-18");

    // Multi-leaf conflict inspection and merge
    let conflict_detail = mcp.call_ok("mynote_block_get", json!({ "id": conflict_id }));
    assert_eq!(conflict_detail["has_conflict"], true);
    let heads: Vec<String> = conflict_detail["head_op_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(heads.len(), 2);
    assert_eq!(conflict_detail["versions"].as_array().unwrap().len(), 2);

    let app_conflict = mcp.call_err(
        "mynote_block_append",
        json!({ "id": conflict_id, "text": "cannot append" }),
    );
    assert_eq!(app_conflict["code"], "CONFLICT_PRESENT");

    let one_head_err = mcp.call_err(
        "mynote_block_update",
        json!({
            "id": conflict_id,
            "content": "partial",
            "expected_heads": [&heads[0]]
        }),
    );
    assert_eq!(one_head_err["code"], "HEAD_MISMATCH");

    mcp.call_ok(
        "mynote_block_update",
        json!({
            "id": conflict_id,
            "content": "merged mac + omarchy",
            "expected_heads": heads
        }),
    );
    let merged = mcp.call_ok("mynote_block_get", json!({ "id": conflict_id }));
    assert_eq!(merged["has_conflict"], false);
    assert_eq!(merged["head_op_ids"].as_array().unwrap().len(), 1);
    assert_eq!(merged["content"], "merged mac + omarchy");

    // Tier 2 locked block redaction and write denial
    let ls_all = mcp.call_ok("mynote_ls", json!({ "limit": 20 }));
    let ls_str = serde_json::to_string(&ls_all).unwrap();
    assert!(!ls_str.contains("TOP_SECRET_CANARY_XYZ"));
    let locked_summary = ls_all
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == locked_id)
        .unwrap();
    assert_eq!(locked_summary["is_locked"], true);
    assert_eq!(locked_summary["redacted"], true);

    let locked_detail = mcp.call_ok("mynote_block_get", json!({ "id": locked_id }));
    let locked_str = serde_json::to_string(&locked_detail).unwrap();
    assert_eq!(locked_detail["is_locked"], true);
    assert_eq!(locked_detail["redacted"], true);
    assert!(locked_detail["content"].is_null());
    assert!(!locked_str.contains("TOP_SECRET_CANARY_XYZ"));
    assert!(!locked_str.contains("mnb1_b64"));
    assert!(!locked_str.contains("mnw1_b64"));

    let locked_heads: Vec<String> = locked_detail["head_op_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();

    let search_secret = mcp.call_ok("mynote_search", json!({ "query": "TOP_SECRET_CANARY_XYZ" }));
    assert_eq!(search_secret.as_array().unwrap().len(), 0);

    let err_upd = mcp.call_err(
        "mynote_block_update",
        json!({
            "id": locked_id,
            "content": "overwrite",
            "expected_heads": locked_heads
        }),
    );
    assert_eq!(err_upd["code"], "BLOCK_LOCKED");

    let err_app = mcp.call_err(
        "mynote_block_append",
        json!({ "id": locked_id, "text": "append" }),
    );
    assert_eq!(err_app["code"], "BLOCK_LOCKED");

    let err_mov = mcp.call_err("mynote_block_move", json!({ "id": locked_id, "lang": "text" }));
    assert_eq!(err_mov["code"], "BLOCK_LOCKED");

    let hist_locked = mcp.call_ok("mynote_block_history", json!({ "id": locked_id }));
    let first_op = hist_locked[0]["op_id"].as_str().unwrap();
    let err_rev = mcp.call_err(
        "mynote_block_revert",
        json!({ "id": locked_id, "to_op": first_op }),
    );
    assert_eq!(err_rev["code"], "BLOCK_LOCKED");

    let err_del = mcp.call_err(
        "mynote_block_delete",
        json!({ "id": locked_id, "expected_heads": locked_heads }),
    );
    assert_eq!(err_del["code"], "BLOCK_LOCKED");

    // Locked block still intact and active
    let still_active = mcp.call_ok("mynote_block_get", json!({ "id": locked_id }));
    assert_eq!(still_active["id"], locked_id);

    assert_eq!(mcp.close(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_routes_writes_through_live_daemon_ipc_custom_actor_and_blocks_exec_plugins() {
    let dir = temp_dir("daemon_ipc");
    {
        let _ = LocalStore::open(&dir).expect("init local store");
    }

    let daemon = start_daemon(DaemonConfig {
        data_dir: dir.clone(),
        port: 0,
        enable_cloud_sync: false,
    })
    .await
    .expect("start daemon");

    let dir_clone = dir.clone();
    let (block_id, _op_id) = tokio::task::spawn_blocking(move || {
        let mut mcp = McpChild::spawn(&dir_clone, &["--actor", "agent:gemini"]);
        mcp.initialize("2025-06-18");

        let added = mcp.call_ok("mynote_add", json!({ "content": "written via live daemon ipc" }));
        let bid = added["block_id"].as_str().unwrap().to_string();
        let head = added["head_op_ids"][0].as_str().unwrap().to_string();

        let updated = mcp.call_ok(
            "mynote_block_update",
            json!({
                "id": bid,
                "content": "updated via live daemon ipc",
                "expected_heads": [head]
            }),
        );
        let op_id = updated["op_id"].as_str().unwrap().to_string();

        let hist = mcp.call_ok("mynote_block_history", json!({ "id": bid }));
        assert_eq!(hist[0]["actor"], "agent:gemini");
        assert_eq!(hist[1]["actor"], "agent:gemini");

        assert_eq!(mcp.close(), 0);
        (bid, op_id)
    })
    .await
    .expect("join blocking mcp task");

    daemon.shutdown();

    let store = LocalStore::open(&dir).expect("reopen store");
    let detail = store.get_block(&block_id).expect("read daemon-written block");
    assert_eq!(detail.content.as_deref(), Some("updated via live daemon ipc"));
    drop(store);

    // Exec plugin subprocesses must be blocked from invoking `mynote mcp`
    let exec_out = Command::new(bin())
        .arg("--data-dir")
        .arg(&dir)
        .arg("--json")
        .arg("mcp")
        .env("MYNOTE_EXEC_PLUGIN_ID", "test-plugin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run mynote mcp as exec plugin");
    assert!(!exec_out.status.success());
    let stdout = String::from_utf8(exec_out.stdout).unwrap();
    let err_json: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(err_json["ok"], false);
    assert_eq!(err_json["error"]["code"], "PLUGIN_EXECUTION_FAILED");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_protocol_error_handling_and_unknown_field_rejection() {
    let dir = temp_dir("protocol_errors");
    {
        let _ = LocalStore::open(&dir).expect("init local store");
    }

    let mut mcp = McpChild::spawn(&dir, &[]);
    mcp.initialize("2025-06-18");

    // Malformed JSON -> -32700, server stays alive
    mcp.send_raw_line("{not valid json");
    let parse_err = mcp.read_response();
    assert_eq!(parse_err["error"]["code"], -32700);
    assert_eq!(parse_err["id"], Value::Null);

    let ping = mcp.request("ping", None);
    assert_eq!(ping["result"], json!({}));

    // Non-object JSON -> -32600
    mcp.send_raw_line("[1, 2, 3]");
    let inv_req = mcp.read_response();
    assert_eq!(inv_req["error"]["code"], -32600);
    assert_eq!(inv_req["id"], Value::Null);

    // Unknown method -> -32601
    let unknown_method = mcp.request("resources/read", Some(json!({ "uri": "mynote://x" })));
    assert_eq!(unknown_method["error"]["code"], -32601);

    // Unknown tool -> -32602
    let unknown_tool = mcp.request(
        "tools/call",
        Some(json!({ "name": "mynote_clip_push", "arguments": {} })),
    );
    assert_eq!(unknown_tool["error"]["code"], -32602);

    // Unknown argument field inside tools/call -> isError: true, INVALID_ARGUMENT
    let extra_field_err = mcp.call_err("mynote_ls", json!({ "bogus": 1 }));
    assert_eq!(extra_field_err["code"], "INVALID_ARGUMENT");

    assert_eq!(mcp.close(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
