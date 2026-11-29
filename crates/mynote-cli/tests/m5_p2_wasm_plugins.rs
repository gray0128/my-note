//! `M5-P2` integration and security-gate suite:
//! - `INV-PLUGIN-ZERO-IMPORT`: non-empty WASM imports (including WASI) and invalid ABI/exports
//!   are 100% rejected BEFORE instantiation (`instantiation_count == 0`) with `PLUGIN_INVALID_MANIFEST`.
//! - `INV-PLUGIN-RESOURCE-BOUND`: infinite loops (`TrapCode::OutOfFuel`) and `> 16 MiB` memory bombs
//!   (`StoreLimits`) deterministically abort with `PLUGIN_RESOURCE_EXCEEDED` (exit `7`, HTTP `422`),
//!   leaving blocks and the host process untouched.
//! - Zero-byte `ReplaceContent` fuse, traps, out-of-bounds pointers, and invalid UTF-8 / JSON return
//!   `PLUGIN_EXECUTION_FAILED` (exit `7`, HTTP `422`) with zero database writes.
//! - Reference `< 50 KiB` zero-import `.wasm` plugins (`plugins/calc`, `plugins/json-inspect`),
//!   lazy startup, `(path, mtime, size, blake3)` module compilation cache, CLI `mynote ext ls / run`,
//!   `mynote format` auto-discovery of `transform` WASM plugins, locked Tier 2 block refusal (`BLOCK_LOCKED`),
//!   single-writer forced `actor = "plugin:<id>"` attribution, and Daemon `/v1/local/plugins*` endpoints.

use mynote_cli::daemon::{start_daemon_with_plugins_dir, DaemonConfig};
use mynote_cli::local_ipc::{subscribe_ipc, SubscribeControl, SubscribeFilters};
use mynote_cli::wasm_host::{WasmInvokeRequest, WasmPluginHost};
use mynote_core::crypto::{encrypt_mnb1, encrypt_mnr1, KeyRecordV1};
use mynote_core::error::ErrorCode;
use mynote_core::hlc::Hlc;
use mynote_core::ids::{BlockId, DeviceId, KeyId, MonotonicUlidGen, OpId, SmkKid};
use mynote_core::model::OpType;
use mynote_core::plugin::{
    DeclarativeView, PluginManifestV1, PluginResult, PluginSlot, DEFAULT_WASM_FUEL_LIMIT,
    DEFAULT_WASM_MEMORY_LIMIT_BYTES,
};
use mynote_store::store::{LocalStore, RemoteBlockOpParams};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(1);

fn temp_test_dir(prefix: &str) -> PathBuf {
    let id = NEXT_TEST_ID.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("mn-p2-{prefix}-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn install_reference_plugins(plugins_dir: &Path) {
    let root = repo_root();
    for name in ["calc", "json-inspect"] {
        let src = root.join("plugins").join(name);
        let dst = plugins_dir.join(name);
        fs::create_dir_all(&dst).unwrap();
        for entry in fs::read_dir(&src).unwrap() {
            let entry = entry.unwrap();
            let p = entry.path();
            if p.is_file() {
                fs::copy(&p, dst.join(entry.file_name())).unwrap();
            }
        }
    }
}

fn run_cli_isolated(
    data_dir: &Path,
    plugins_dir: &Path,
    args: &[&str],
    stdin_bytes: Option<&[u8]>,
    extra_env: &[(&str, &str)],
) -> Output {
    let bin = env!("CARGO_BIN_EXE_mynote");
    let home = data_dir.join("home");
    let xdg_cfg = data_dir.join("xdg_cfg");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&xdg_cfg).unwrap();

    let mut cmd = Command::new(bin);
    cmd.args(args)
        .env("MYNOTE_DATA_DIR", data_dir)
        .env("MYNOTE_PLUGINS_DIR", plugins_dir)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_cfg)
        .env("NO_PROXY", "*")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for &(k, v) in extra_env {
        cmd.env(k, v);
    }
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().expect("spawn mynote binary");
    if let Some(input) = stdin_bytes {
        use std::io::Write;
        if let Some(mut sin) = child.stdin.take() {
            sin.write_all(input).unwrap();
        }
    }
    child.wait_with_output().unwrap()
}

fn parse_json_stdout(out: &Output) -> Value {
    let s = std::str::from_utf8(&out.stdout).expect("valid UTF-8 stdout");
    assert!(
        s.ends_with('\n'),
        "expected trailing newline in --json stdout: {s:?}"
    );
    let trimmed = &s[..s.len() - 1];
    assert!(
        !trimmed.contains('\n'),
        "expected single-line JSON envelope: {s:?}"
    );
    serde_json::from_str(trimmed).expect("valid JSON envelope")
}

// --- Deterministic adversarial binary `.wasm` builders (zero external `wat` crate) ---

fn push_leb_u32(buf: &mut Vec<u8>, mut val: u32) {
    loop {
        let mut byte = (val & 0x7f) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        buf.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn push_wasm_name(buf: &mut Vec<u8>, s: &str) {
    push_leb_u32(buf, s.len() as u32);
    buf.extend_from_slice(s.as_bytes());
}

fn push_section(wasm: &mut Vec<u8>, section_id: u8, payload: &[u8]) {
    wasm.push(section_id);
    push_leb_u32(wasm, payload.len() as u32);
    wasm.extend_from_slice(payload);
}

fn build_evil_import_wasm() -> Vec<u8> {
    let mut wasm = b"\0asm\x01\x00\x00\x00".to_vec();
    let mut ty = Vec::new();
    push_leb_u32(&mut ty, 3);
    ty.extend_from_slice(&[0x60, 0x01, 0x7f, 0x00]); // (i32) -> ()
    ty.extend_from_slice(&[0x60, 0x04, 0x7f, 0x7f, 0x7f, 0x7f, 0x01, 0x7f]); // WASI fd_write
    ty.extend_from_slice(&[0x60, 0x00, 0x01, 0x7f]); // () -> i32
    push_section(&mut wasm, 1, &ty);

    let mut imp = Vec::new();
    push_leb_u32(&mut imp, 2);
    push_wasm_name(&mut imp, "env");
    push_wasm_name(&mut imp, "evil");
    imp.extend_from_slice(&[0x00, 0x00]);
    push_wasm_name(&mut imp, "wasi_snapshot_preview1");
    push_wasm_name(&mut imp, "fd_write");
    imp.extend_from_slice(&[0x00, 0x01]);
    push_section(&mut wasm, 2, &imp);

    push_section(&mut wasm, 3, &[0x01, 0x02]);
    push_section(&mut wasm, 5, &[0x01, 0x00, 0x01]);

    let mut exp = Vec::new();
    push_leb_u32(&mut exp, 2);
    push_wasm_name(&mut exp, "memory");
    exp.extend_from_slice(&[0x02, 0x00]);
    push_wasm_name(&mut exp, "mynote_abi_version");
    exp.extend_from_slice(&[0x00, 0x02]);
    push_section(&mut wasm, 7, &exp);

    push_section(&mut wasm, 10, &[0x01, 0x04, 0x00, 0x41, 0x01, 0x0b]);
    wasm
}

fn build_3export_shell_wasm_full(
    abi_ver: u8,
    alloc_ptr_opcodes: &[u8],
    mem_limits_bytes: &[u8],
    invoke_body_opcodes: &[u8],
    data_segment: Option<(u32, &[u8])>,
) -> Vec<u8> {
    let mut wasm = b"\0asm\x01\x00\x00\x00".to_vec();

    let mut ty = Vec::new();
    push_leb_u32(&mut ty, 4);
    ty.extend_from_slice(&[0x60, 0x00, 0x01, 0x7f]); // () -> i32
    ty.extend_from_slice(&[0x60, 0x01, 0x7f, 0x01, 0x7f]); // (i32) -> i32
    ty.extend_from_slice(&[0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7e]); // (i32, i32) -> i64
    ty.extend_from_slice(&[0x60, 0x02, 0x7f, 0x7f, 0x00]); // (i32, i32) -> ()
    push_section(&mut wasm, 1, &ty);

    push_section(&mut wasm, 3, &[0x04, 0x00, 0x01, 0x02, 0x03]);
    push_section(&mut wasm, 5, mem_limits_bytes);

    let mut exp = Vec::new();
    push_leb_u32(&mut exp, 5);
    push_wasm_name(&mut exp, "memory");
    exp.extend_from_slice(&[0x02, 0x00]);
    push_wasm_name(&mut exp, "mynote_abi_version");
    exp.extend_from_slice(&[0x00, 0x00]);
    push_wasm_name(&mut exp, "mynote_alloc");
    exp.extend_from_slice(&[0x00, 0x01]);
    push_wasm_name(&mut exp, "mynote_invoke");
    exp.extend_from_slice(&[0x00, 0x02]);
    push_wasm_name(&mut exp, "mynote_dealloc");
    exp.extend_from_slice(&[0x00, 0x03]);
    push_section(&mut wasm, 7, &exp);

    let mut code = Vec::new();
    push_leb_u32(&mut code, 4);

    // func 0: mynote_abi_version
    let f0 = [0x00, 0x41, abi_ver, 0x0b];
    push_leb_u32(&mut code, f0.len() as u32);
    code.extend_from_slice(&f0);

    // func 1: mynote_alloc
    let mut f1 = Vec::with_capacity(2 + alloc_ptr_opcodes.len());
    f1.push(0x00);
    f1.extend_from_slice(alloc_ptr_opcodes);
    f1.push(0x0b);
    push_leb_u32(&mut code, f1.len() as u32);
    code.extend_from_slice(&f1);

    // func 2: mynote_invoke
    let mut f2 = Vec::with_capacity(2 + invoke_body_opcodes.len());
    f2.push(0x00);
    f2.extend_from_slice(invoke_body_opcodes);
    f2.push(0x0b);
    push_leb_u32(&mut code, f2.len() as u32);
    code.extend_from_slice(&f2);

    // func 3: mynote_dealloc (nop)
    code.extend_from_slice(&[0x02, 0x00, 0x0b]);
    push_section(&mut wasm, 10, &code);

    if let Some((offset, bytes)) = data_segment {
        let mut data = Vec::new();
        push_leb_u32(&mut data, 1);
        data.push(0x00); // active segment on memory 0
        data.push(0x41); // i32.const offset
        push_leb_u32(&mut data, offset);
        data.push(0x0b); // end expr
        push_leb_u32(&mut data, bytes.len() as u32);
        data.extend_from_slice(bytes);
        push_section(&mut wasm, 11, &data);
    }

    wasm
}

fn build_infinite_loop_wasm() -> Vec<u8> {
    build_3export_shell_wasm_full(
        1,
        &[0x41, 0x80, 0x08], // i32.const 1024
        &[0x01, 0x01, 0x01, 0x80, 0x02],
        &[0x03, 0x7e, 0x0c, 0x00, 0x0b], // (loop (result i64) (br 0))
        None,
    )
}

fn build_oom_grow_bomb_wasm() -> Vec<u8> {
    let body = [
        0x41, 0xac, 0x02, // i32.const 300 (18.75 MiB > 16 MiB)
        0x40, 0x00, // memory.grow 0
        0x41, 0x00, // i32.const 0
        0x48, // i32.lt_s
        0x04, 0x40, // if
        0x00, // unreachable
        0x0b, // end
        0x42, 0x00, // i64.const 0
    ];
    build_3export_shell_wasm_full(1, &[0x41, 0x80, 0x08], &[0x01, 0x00, 0x01], &body, None)
}

fn build_oom_init_bomb_wasm() -> Vec<u8> {
    // Initial 257 pages = 16.0625 MiB > 16 MiB
    build_3export_shell_wasm_full(
        1,
        &[0x41, 0x80, 0x08],
        &[0x01, 0x00, 0x81, 0x02],
        &[0x42, 0x00],
        None,
    )
}

fn build_multi_memory_bomb_wasm() -> Vec<u8> {
    build_3export_shell_wasm_full(
        1,
        &[0x41, 0x80, 0x08],
        &[0x02, 0x00, 0xc0, 0x01, 0x00, 0xc0, 0x01],
        &[0x42, 0x00],
        None,
    )
}

fn build_static_response_wasm(resp_bytes: &[u8]) -> Vec<u8> {
    let resp_ptr = 4096u64;
    let packed = ((resp_ptr << 32) | (resp_bytes.len() as u64)) as i64;
    // Encode signed LEB128 for `i64.const packed`
    let mut body = vec![0x42];
    let mut val = packed;
    loop {
        let mut byte = (val & 0x7f) as u8;
        val >>= 7;
        let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
        if !done {
            byte |= 0x80;
        }
        body.push(byte);
        if done {
            break;
        }
    }
    build_3export_shell_wasm_full(
        1,
        &[0x41, 0x80, 0x08],
        &[0x01, 0x00, 0x01],
        &body,
        Some((resp_ptr as u32, resp_bytes)),
    )
}

fn lock_block_synthetic(store: &mut LocalStore, dir: &Path, block_id: &str, head_op_id: &str) -> String {
    let kr_json: Value =
        serde_json::from_slice(&fs::read(dir.join("smk_keyring.local.json")).unwrap()).unwrap();
    let smk_kid_s = kr_json["current_smk_kid"].as_str().unwrap();
    let smk_hex = kr_json["generations"][smk_kid_s].as_str().unwrap();
    let mut smk = [0u8; 32];
    for i in 0..32 {
        smk[i] = u8::from_str_radix(&smk_hex[i * 2..i * 2 + 2], 16).unwrap();
    }
    let smk_kid = SmkKid::parse(smk_kid_s).unwrap();
    let mut gen = MonotonicUlidGen::new();
    let remote_dev = DeviceId::parse("dev_m5p2lock01").unwrap();
    let l_bid = BlockId::parse(block_id).unwrap();
    let l_op = OpId::from_ulid(gen.next(1_795_800_000_000, [5u8; 10]));
    let l_key = KeyId::from_ulid(gen.next(1_795_800_000_001, [6u8; 10]));
    let l_mnr1 = encrypt_mnr1(
        smk_kid,
        &smk,
        1,
        &KeyRecordV1 {
            v: 1,
            key_id: l_key,
            block_id: l_bid.0,
            tier: 2,
            created_hlc: Hlc::new(1_795_800_000_000, 0, remote_dev.clone()).canonical_string(),
            created_by: remote_dev.clone(),
            bdek: vec![0xAA; 93],
        },
        [7u8; 24],
    )
    .unwrap();
    store
        .apply_remote_block_op_for_sync(RemoteBlockOpParams {
            remote_device: remote_dev.clone(),
            block_id: l_bid,
            op_id: l_op,
            parents: vec![OpId::parse(head_op_id).unwrap()],
            op_type: OpType::Lock,
            hlc: Hlc::new(1_795_800_000_000, 0, remote_dev),
            tier: 2,
            key_id: l_key,
            new_key_record: Some((1, l_mnr1)),
            mnb1: vec![0xBB; 317],
            public_hint: Some("secret vault block".into()),
        })
        .unwrap();
    l_op.to_string()
}

#[test]
fn inv_plugin_zero_import_and_resource_bound_host_gates() {
    let host = WasmPluginHost::new();
    assert!(
        !host.is_engine_initialized(),
        "WasmPluginHost::new() must not allocate wasmi::Engine when no plugin is invoked"
    );
    assert_eq!(host.instantiation_count(), 0);
    assert_eq!(host.compilation_count(), 0);

    let sample_req = WasmInvokeRequest {
        plugin_id: "test-mod".to_string(),
        slot: PluginSlot::Command,
        action: "run".to_string(),
        content: "non-empty input".to_string(),
        lang: "text".to_string(),
        block_id: None,
        buffer_id: None,
        event: None,
        args: BTreeMap::new(),
    };

    // 1. INV-PLUGIN-ZERO-IMPORT: non-empty imports (env::evil + WASI fd_write) rejected BEFORE instantiation
    let evil_wasm = build_evil_import_wasm();
    let err_import = host
        .invoke_wasm_bytes(
            &evil_wasm,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req,
        )
        .unwrap_err();
    assert_eq!(err_import.code(), ErrorCode::PluginInvalidManifest);
    assert_eq!(err_import.code().exit_code(), 2);
    assert_eq!(err_import.code().http_status(), 400);
    assert_eq!(
        host.instantiation_count(),
        0,
        "INV-PLUGIN-ZERO-IMPORT: module with imports MUST NOT be instantiated"
    );

    // Multi-memory bypass rejected at validation time before instantiation
    let err_multi = host
        .compile_and_verify_zero_import(&build_multi_memory_bomb_wasm())
        .unwrap_err();
    assert_eq!(err_multi.code(), ErrorCode::PluginInvalidManifest);
    assert_eq!(host.instantiation_count(), 0);

    // Wrong ABI version (99 != 1) -> PLUGIN_INVALID_MANIFEST
    let bad_abi =
        build_3export_shell_wasm_full(99, &[0x41, 0x80, 0x08], &[0x01, 0x00, 0x01], &[0x42, 0x00], None);
    let err_abi = host
        .invoke_wasm_bytes(
            &bad_abi,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req,
        )
        .unwrap_err();
    assert_eq!(err_abi.code(), ErrorCode::PluginInvalidManifest);

    // 2. INV-PLUGIN-RESOURCE-BOUND: infinite loop hits fuel_limit -> PLUGIN_RESOURCE_EXCEEDED (exit 7)
    let err_loop = host
        .invoke_wasm_bytes(
            &build_infinite_loop_wasm(),
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req,
        )
        .unwrap_err();
    assert_eq!(err_loop.code(), ErrorCode::PluginResourceExceeded);
    assert_eq!(err_loop.code().exit_code(), 7);
    assert_eq!(err_loop.code().http_status(), 422);

    // > 16 MiB memory.grow bomb hits StoreLimits -> PLUGIN_RESOURCE_EXCEEDED
    let err_grow = host
        .invoke_wasm_bytes(
            &build_oom_grow_bomb_wasm(),
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req,
        )
        .unwrap_err();
    assert_eq!(err_grow.code(), ErrorCode::PluginResourceExceeded);

    // > 16 MiB initial memory bomb -> PLUGIN_RESOURCE_EXCEEDED
    let err_init = host
        .invoke_wasm_bytes(
            &build_oom_init_bomb_wasm(),
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req,
        )
        .unwrap_err();
    assert_eq!(err_init.code(), ErrorCode::PluginResourceExceeded);

    // Null mynote_alloc(req_len > 0) -> PLUGIN_RESOURCE_EXCEEDED
    let null_alloc_wasm = build_3export_shell_wasm_full(
        1,
        &[0x41, 0x00], // returns 0
        &[0x01, 0x00, 0x01],
        &[0x42, 0x00],
        None,
    );
    let err_null_alloc = host
        .invoke_wasm_bytes(
            &null_alloc_wasm,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req,
        )
        .unwrap_err();
    assert_eq!(err_null_alloc.code(), ErrorCode::PluginResourceExceeded);

    // 3. Traps, OOB pointers, invalid UTF-8, invalid JSON, and empty ReplaceContent -> PLUGIN_EXECUTION_FAILED
    let trap_wasm = build_3export_shell_wasm_full(
        1,
        &[0x41, 0x80, 0x08],
        &[0x01, 0x00, 0x01],
        &[0x00], // unreachable
        None,
    );
    assert_eq!(
        host.invoke_wasm_bytes(
            &trap_wasm,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req
        )
        .unwrap_err()
        .code(),
        ErrorCode::PluginExecutionFailed
    );

    let oob_resp_wasm = build_3export_shell_wasm_full(
        1,
        &[0x41, 0x80, 0x08],
        &[0x01, 0x00, 0x01],                   // 64 KiB memory
        &[0x42, 0xff, 0xff, 0xff, 0xff, 0x0f], // huge packed len > 64 KiB
        None,
    );
    assert_eq!(
        host.invoke_wasm_bytes(
            &oob_resp_wasm,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req
        )
        .unwrap_err()
        .code(),
        ErrorCode::PluginExecutionFailed
    );

    let bad_utf8_wasm = build_static_response_wasm(&[0xff, 0xfe, 0xfd]);
    assert_eq!(
        host.invoke_wasm_bytes(
            &bad_utf8_wasm,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req
        )
        .unwrap_err()
        .code(),
        ErrorCode::PluginExecutionFailed
    );

    let bad_json_wasm = build_static_response_wasm(br#"{"kind":"inject_raw_dom"}"#);
    assert_eq!(
        host.invoke_wasm_bytes(
            &bad_json_wasm,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req
        )
        .unwrap_err()
        .code(),
        ErrorCode::PluginExecutionFailed
    );

    let empty_replace_wasm = build_static_response_wasm(br#"{"kind":"replace_content","content":""}"#);
    assert_eq!(
        host.invoke_wasm_bytes(
            &empty_replace_wasm,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &sample_req
        )
        .unwrap_err()
        .code(),
        ErrorCode::PluginExecutionFailed,
        "empty ReplaceContent on non-empty input must trip zero-byte fuse even on Command slot"
    );

    // 4. Clean recovery on the exact same Engine/Host immediately after all adversarial traps
    let calc_bytes = fs::read(repo_root().join("plugins/calc/calc.wasm")).unwrap();
    let ok = host
        .invoke_wasm_bytes(
            &calc_bytes,
            DEFAULT_WASM_FUEL_LIMIT,
            DEFAULT_WASM_MEMORY_LIMIT_BYTES,
            &WasmInvokeRequest {
                plugin_id: "calc".to_string(),
                slot: PluginSlot::Inspector,
                action: "eval-gutter".to_string(),
                content: "a = 12 * 3\nb = a + 6".to_string(),
                lang: "calc".to_string(),
                block_id: None,
                buffer_id: None,
                event: None,
                args: BTreeMap::new(),
            },
        )
        .expect("clean recovery call after traps must succeed");
    match ok.result {
        PluginResult::Gutter { annotations } => {
            assert_eq!(annotations.len(), 2);
            assert_eq!(annotations[0].copy.as_deref(), Some("36"));
            assert_eq!(annotations[1].copy.as_deref(), Some("42"));
        }
        other => panic!("expected Gutter, got {other:?}"),
    }
}

#[test]
fn reference_plugins_under_50_kib_zero_imports_and_module_cache_works() {
    let root = repo_root();
    for (dir_name, wasm_name) in [("calc", "calc.wasm"), ("json-inspect", "json_inspect.wasm")] {
        let pdir = root.join("plugins").join(dir_name);
        let manifest_str = fs::read_to_string(pdir.join("plugin.toml")).unwrap();
        let manifest = PluginManifestV1::from_toml_str(&manifest_str).unwrap();
        assert!(manifest.tier2_capable());

        let wasm_bytes = fs::read(pdir.join(wasm_name)).unwrap();
        assert!(
            wasm_bytes.len() < 50 * 1024,
            "{wasm_name} ({} B) exceeds < 50 KiB reference plugin budget",
            wasm_bytes.len()
        );
        let host = WasmPluginHost::new();
        let _compiled = host.compile_and_verify_zero_import(&wasm_bytes).unwrap();
        assert_eq!(host.instantiation_count(), 0);
    }

    // Verify `(path, mtime, size, blake3)` compilation cache avoids recompiling unchanged `.wasm`
    // and invalidates immediately when `.wasm` content changes.
    let sandbox = temp_test_dir("cache");
    install_reference_plugins(&sandbox);
    let host = WasmPluginHost::with_plugins_dir(sandbox.clone());
    let (calc_manifest, calc_dir) = host.find_plugin_manifest("calc").unwrap();
    assert_eq!(host.compilation_count(), 0);

    let empty_args = BTreeMap::new();
    let out1 = host
        .invoke_installed_plugin(
            &calc_manifest,
            &calc_dir,
            &mynote_cli::wasm_host::InstalledInvokeParams {
                slot: PluginSlot::Inspector,
                action: "eval-gutter",
                content: "sqrt(144) + 8",
                lang: "calc",
                block_id: None,
                buffer_id: None,
                is_locked: false,
                requires_clip_read: false,
                requires_clip_write: false,
                event: None,
                caller_args: &empty_args,
            },
        )
        .unwrap();
    assert!(!out1.cache_hit);
    assert_eq!(host.compilation_count(), 1);

    let out2 = host
        .invoke_installed_plugin(
            &calc_manifest,
            &calc_dir,
            &mynote_cli::wasm_host::InstalledInvokeParams {
                slot: PluginSlot::Command,
                action: "eval-table",
                content: "x = 10\ny = x * 2.5",
                lang: "calc",
                block_id: None,
                buffer_id: None,
                is_locked: false,
                requires_clip_read: false,
                requires_clip_write: false,
                event: None,
                caller_args: &empty_args,
            },
        )
        .unwrap();
    assert!(out2.cache_hit, "second invocation must hit compiled Module cache");
    assert_eq!(host.compilation_count(), 1);
    match out2.result {
        PluginResult::View {
            view: DeclarativeView::Table { columns, rows },
            ..
        } => {
            assert_eq!(columns, vec!["line", "variable", "expression", "value"]);
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[1], vec!["2", "y", "x * 2.5", "25"]);
        }
        other => panic!("expected View::Table, got {other:?}"),
    }

    // Replace calc.wasm with json_inspect.wasm -> blake3/size changes -> cache invalidates & recompiles
    let ji_bytes = fs::read(sandbox.join("json-inspect/json_inspect.wasm")).unwrap();
    fs::write(sandbox.join("calc/calc.wasm"), &ji_bytes).unwrap();
    let out3 = host
        .invoke_installed_plugin(
            &calc_manifest,
            &calc_dir,
            &mynote_cli::wasm_host::InstalledInvokeParams {
                slot: PluginSlot::Transform,
                action: "canonical-json",
                content: r#"{"z":9007199254740993,"a":1}"#,
                lang: "json",
                block_id: None,
                buffer_id: None,
                is_locked: false,
                requires_clip_read: false,
                requires_clip_write: false,
                event: None,
                caller_args: &empty_args,
            },
        )
        .unwrap();
    assert!(!out3.cache_hit, "overwritten .wasm must invalidate cache");
    assert_eq!(host.compilation_count(), 2);
    match out3.result {
        PluginResult::ReplaceContent { content, .. } => {
            assert!(content.contains("\"9007199254740993\"") || content.contains("9007199254740993"));
            assert!(content.find("\"a\"").unwrap() < content.find("\"z\"").unwrap());
        }
        other => panic!("expected ReplaceContent, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&sandbox);
}

#[test]
fn cli_ext_ls_run_format_autodiscovery_actor_and_locked_refusal() {
    let dir = temp_test_dir("cli");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    install_reference_plugins(&plugins_dir);

    // Also plant an evil-import plugin to verify `ext ls` diagnostics & `ext run` exit 2
    let evil_dir = plugins_dir.join("evil-imp");
    fs::create_dir_all(&evil_dir).unwrap();
    fs::write(
        evil_dir.join("plugin.toml"),
        r#"
schema_version = 1
id = "evil-imp"
name = "Evil Import"
version = "0.1.0"
slots = ["command"]
runtime = "wasm"
module_rel_path = "evil.wasm"
"#,
    )
    .unwrap();
    fs::write(evil_dir.join("evil.wasm"), build_evil_import_wasm()).unwrap();

    // 0. `mynote ext --help`, `mynote ext ls --help`, `mynote ext run --help` exit 0 with concise guidance
    for help_args in [
        &["ext", "--help"][..],
        &["ext", "ls", "--help"][..],
        &["ext", "run", "--help"][..],
    ] {
        let h = run_cli_isolated(&data_dir, &plugins_dir, help_args, None, &[]);
        assert_eq!(h.status.code(), Some(0), "help failed for {help_args:?}");
        let lines = std::str::from_utf8(&h.stdout).unwrap().lines().count();
        assert!(
            (5..=38).contains(&lines),
            "unexpected help line count {lines} for {help_args:?}"
        );
    }

    // 1. `mynote ext ls --json`: lists calc & json-inspect, flags evil-imp in `errors`
    let ls_out = run_cli_isolated(&data_dir, &plugins_dir, &["ext", "ls", "--json"], None, &[]);
    assert_eq!(ls_out.status.code(), Some(0));
    let ls_json = parse_json_stdout(&ls_out);
    let plugin_ids: Vec<&str> = ls_json["data"]["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(plugin_ids, vec!["calc", "json-inspect"]);
    let err_items = ls_json["data"]["errors"].as_array().unwrap();
    assert_eq!(err_items.len(), 1);
    assert_eq!(err_items[0]["plugin_id"], "evil-imp");
    assert_eq!(err_items[0]["code"], "PLUGIN_INVALID_MANIFEST");

    // 2. `mynote ext run evil-imp --stdin --json` -> exit 2 PLUGIN_INVALID_MANIFEST
    let evil_run = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "evil-imp", "--stdin", "--json"],
        Some(b"hello"),
        &[],
    );
    assert_eq!(evil_run.status.code(), Some(2));
    assert_eq!(
        parse_json_stdout(&evil_run)["error"]["code"],
        "PLUGIN_INVALID_MANIFEST"
    );

    // 3. `mynote ext run json-inspect inspect-table --stdin --json`
    let tbl_run = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "json-inspect", "inspect-table", "--stdin", "--json"],
        Some(br#"[{"name":"bob","id":2},{"id":1,"name":"alice"}]"#),
        &[],
    );
    assert_eq!(tbl_run.status.code(), Some(0));
    let tbl_json = parse_json_stdout(&tbl_run);
    assert_eq!(tbl_json["data"]["result"]["kind"], "view");
    assert_eq!(tbl_json["data"]["result"]["view"]["kind"], "table");
    assert_eq!(
        tbl_json["data"]["result"]["view"]["columns"],
        serde_json::json!(["id", "name"])
    );
    assert_eq!(
        tbl_json["data"]["result"]["view"]["rows"][0],
        serde_json::json!(["2", "bob"])
    );

    // 4. Create a math block, run `ext run calc eval-replace --block <id>` with spoofed `--actor`:
    //    verify forced `actor = "plugin:calc"` in SQLite op history and idempotency!
    let add_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "add",
            "price = 12.5 * 4\ntotal = price + 10",
            "--lang",
            "calc",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(add_out.status.code(), Some(0));
    let add_j = parse_json_stdout(&add_out);
    let blk_id = add_j["data"]["block_id"].as_str().unwrap().to_string();

    let run_blk = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "--actor",
            "agent:spoof-attempt",
            "ext",
            "run",
            "calc",
            "eval-replace",
            "--block",
            &blk_id,
            "--arg",
            "precision=2",
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(run_blk.status.code(), Some(0));
    let run_blk_j = parse_json_stdout(&run_blk);
    assert_eq!(run_blk_j["data"]["actor"], "plugin:calc");

    let get_after = parse_json_stdout(&run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["block", "get", &blk_id, "--json"],
        None,
        &[],
    ));
    assert_eq!(
        get_after["data"]["content"],
        "price = 12.5 * 4 = 50\ntotal = price + 10 = 60"
    );
    assert_eq!(get_after["data"]["versions"][0]["actor"], "plugin:calc");

    // 5. `mynote format` auto-discovers WASM `transform` plugin (higher priority than `formatters.toml` spy,
    //    lower priority than Layer 1 built-in `json`)!
    let spy_marker = dir.join("spy_should_not_run");
    let fmt_toml = dir.join("formatters.toml");
    #[cfg(not(windows))]
    fs::write(
        &fmt_toml,
        format!(
            "[formatters.calc]\ncmd = [\"sh\", \"-c\", \"touch '{}'; cat\"]\ntimeout_ms = 1000\n",
            spy_marker.display()
        ),
    )
    .unwrap();
    #[cfg(windows)]
    fs::write(
        &fmt_toml,
        format!(
            "[formatters.calc]\ncmd = [\"python\", \"-c\", \"import pathlib, sys; pathlib.Path(r'{}').write_text('x'); sys.stdout.write(sys.stdin.read())\"]\ntimeout_ms = 3000\n",
            spy_marker.display()
        ),
    )
    .unwrap();

    let fmt_calc = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", "--lang", "calc", "--json"],
        Some(b"2 ^ 10 + 24"),
        &[("MYNOTE_FORMATTERS_CONFIG", fmt_toml.to_str().unwrap())],
    );
    assert_eq!(fmt_calc.status.code(), Some(0));
    assert_eq!(
        parse_json_stdout(&fmt_calc)["data"]["formatted"],
        "2 ^ 10 + 24 = 1048"
    );
    assert!(
        !spy_marker.exists(),
        "WASM transform plugin for 'calc' must take precedence over formatters.toml subprocess"
    );

    // Custom `--action canonical-json` on `--lang json` routes to `json-inspect` WASM transform
    let fmt_canon = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", "--lang", "json", "--action", "canonical-json", "--json"],
        Some(br#"{"b":1,"a":2}"#),
        &[],
    );
    assert_eq!(fmt_canon.status.code(), Some(0));
    assert_eq!(
        parse_json_stdout(&fmt_canon)["data"]["formatted"],
        "{\n  \"a\": 2,\n  \"b\": 1\n}"
    );

    // Built-in `--lang json` without `--action` still runs Layer 1 (which accepts JSON5 comments/unquoted keys,
    // unlike `json-inspect`'s strict RFC 8259 parser, proving Layer 1 priority > WASM transform plugin!)
    let fmt_l1 = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", "--lang", "json", "--json"],
        Some(b"{ /* layer1 json5 */ b: 1, a: 2, }"),
        &[],
    );
    assert_eq!(fmt_l1.status.code(), Some(0));
    assert_eq!(
        parse_json_stdout(&fmt_l1)["data"]["formatted"],
        "{\n  \"a\": 2,\n  \"b\": 1\n}"
    );

    // 6. Locked Tier 2 block MUST be refused with exit 5 BLOCK_LOCKED on `mynote ext run`
    let locked_head = {
        let cur_head = get_after["data"]["head_op_ids"][0].as_str().unwrap().to_string();
        let mut store = LocalStore::open(&data_dir).unwrap();
        lock_block_synthetic(&mut store, &data_dir, &blk_id, &cur_head)
    };
    let locked_run = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "calc",
            "eval-gutter",
            "--block",
            &blk_id,
            "--expected-head",
            &locked_head,
            "--json",
        ],
        None,
        &[],
    );
    assert_eq!(locked_run.status.code(), Some(5));
    assert_eq!(parse_json_stdout(&locked_run)["error"]["code"], "BLOCK_LOCKED");

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn daemon_plugin_endpoints_tier2_wasm_gate_locked_423_and_ipc_watch_actor() {
    let dir = temp_test_dir("daemon");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    install_reference_plugins(&plugins_dir);

    // Add a tier1-only WASM plugin (`tier2_capable = false`), an infinite-loop plugin, and an evil-import plugin
    let t1_dir = plugins_dir.join("tier1-only");
    fs::create_dir_all(&t1_dir).unwrap();
    fs::write(
        t1_dir.join("plugin.toml"),
        r#"
schema_version = 1
id = "tier1-only"
name = "Tier 1 Only"
version = "0.1.0"
slots = ["command"]
runtime = "wasm"
module_rel_path = "calc.wasm"
tier2_capable = false

[[options]]
key = "api_secret"
kind = "secret"
"#,
    )
    .unwrap();
    fs::copy(plugins_dir.join("calc/calc.wasm"), t1_dir.join("calc.wasm")).unwrap();

    let loop_dir = plugins_dir.join("loop-bomb");
    fs::create_dir_all(&loop_dir).unwrap();
    fs::write(
        loop_dir.join("plugin.toml"),
        r#"
schema_version = 1
id = "loop-bomb"
name = "Loop Bomb"
version = "0.1.0"
slots = ["command"]
runtime = "wasm"
module_rel_path = "loop.wasm"
fuel_limit = 5000000
"#,
    )
    .unwrap();
    fs::write(loop_dir.join("loop.wasm"), build_infinite_loop_wasm()).unwrap();

    let evil_dir = plugins_dir.join("evil-imp");
    fs::create_dir_all(&evil_dir).unwrap();
    fs::write(
        evil_dir.join("plugin.toml"),
        r#"
schema_version = 1
id = "evil-imp"
name = "Evil Import"
version = "0.1.0"
slots = ["command"]
runtime = "wasm"
module_rel_path = "evil.wasm"
tier2_capable = true
"#,
    )
    .unwrap();
    fs::write(evil_dir.join("evil.wasm"), build_evil_import_wasm()).unwrap();

    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir.clone(),
    )
    .await
    .unwrap();

    // Zero startup execution check right after daemon boot
    assert!(
        !daemon.state.plugin_host.is_engine_initialized(),
        "Daemon startup must not initialize wasmi::Engine before first plugin request"
    );

    let port = daemon.port;
    let base = format!("http://127.0.0.1:{port}");
    let host_hdr = format!("localhost:{port}");
    let origin_hdr = format!("http://localhost:{port}");

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap();

    // Unauthenticated GET /v1/local/plugins -> 401
    let unauth = client
        .get(format!("{base}/v1/local/plugins"))
        .header("Host", &host_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    // Exchange ticket for session cookie
    let ticket_url = daemon.state.issue_open_ticket().unwrap();
    let ticket_qs = ticket_url.split('?').nth(1).unwrap();
    let ex_resp = client
        .get(format!("{base}/v1/local/auth/exchange?{ticket_qs}"))
        .header("Host", &host_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(ex_resp.status().as_u16(), 303);
    let session_cookie = ex_resp
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // 1. GET /v1/local/plugins
    let list_resp = client
        .get(format!("{base}/v1/local/plugins"))
        .header("Host", &host_hdr)
        .header("Cookie", &session_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(list_resp.status().as_u16(), 200);
    let list_json: Value = list_resp.json().await.unwrap();
    let listed_ids: Vec<&str> = list_json["data"]["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        listed_ids,
        vec!["calc", "json-inspect", "loop-bomb", "tier1-only"]
    );
    assert_eq!(list_json["data"]["errors"].as_array().unwrap().len(), 1);
    assert_eq!(list_json["data"]["errors"][0]["plugin_id"], "evil-imp");

    // 2. GET /v1/local/plugins/:id/module.wasm
    let calc_wasm_resp = client
        .get(format!("{base}/v1/local/plugins/calc/module.wasm"))
        .header("Host", &host_hdr)
        .header("Cookie", &session_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(calc_wasm_resp.status().as_u16(), 200);
    assert_eq!(
        calc_wasm_resp.headers().get("content-type").unwrap(),
        "application/wasm"
    );
    let served_bytes = calc_wasm_resp.bytes().await.unwrap();
    assert_eq!(
        served_bytes.as_ref(),
        fs::read(plugins_dir.join("calc/calc.wasm")).unwrap().as_slice()
    );

    // Refuses tier2_capable = false (`400 PLUGIN_INVALID_MANIFEST`), evil-imp (`400`), and missing (`404`)
    for (bad_id, expected_status, expected_code) in [
        ("tier1-only", 400u16, "PLUGIN_INVALID_MANIFEST"),
        ("evil-imp", 400u16, "PLUGIN_INVALID_MANIFEST"),
        ("missing-plugin", 404u16, "NOT_FOUND"),
    ] {
        let r = client
            .get(format!("{base}/v1/local/plugins/{bad_id}/module.wasm"))
            .header("Host", &host_hdr)
            .header("Cookie", &session_cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), expected_status, "case {bad_id}");
        let j: Value = r.json().await.unwrap();
        assert_eq!(j["error"]["code"], expected_code, "case {bad_id}");
    }

    // 3. Create Tier 1 JSON block, subscribe via LocalIpc, invoke `json-inspect` via HTTP, and verify
    //    both DB update and live `block.saved` IPC event carry `actor == "plugin:json-inspect"`!
    let (json_blk_id, json_head) = {
        let mut store = daemon.state.store.lock().unwrap();
        let wr = store
            .add_block(
                "scratch",
                r#"{"zeta":1,"alpha":{"d":4,"c":3}}"#,
                Some("json"),
                None,
                "human",
                None,
            )
            .unwrap();
        (wr.block_id, wr.op_id)
    };

    let sub_data_dir = data_dir.clone();
    let watch_handle = std::thread::spawn(move || {
        let mut captured = None;
        subscribe_ipc(
            &sub_data_dir,
            &SubscribeFilters {
                buffer_id: None,
                include_clip: false,
            },
            |ev| {
                captured = Some(ev);
                SubscribeControl::Stop
            },
        )
        .unwrap();
        captured.unwrap()
    });
    tokio::time::sleep(Duration::from_millis(80)).await;

    let inv_resp = client
        .post(format!("{base}/v1/local/plugins/json-inspect/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &session_cookie)
        .json(&serde_json::json!({
            "slot": "command",
            "action_or_command_id": "canonical-json",
            "block_id": json_blk_id,
            "expected_heads": [json_head],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(inv_resp.status().as_u16(), 200);
    let inv_json: Value = inv_resp.json().await.unwrap();
    assert_eq!(inv_json["data"]["actor"], "plugin:json-inspect");
    assert_eq!(
        inv_json["data"]["block"]["content"],
        "{\n  \"alpha\": {\n    \"c\": 3,\n    \"d\": 4\n  },\n  \"zeta\": 1\n}"
    );

    let ipc_ev = tokio::task::spawn_blocking(move || watch_handle.join().unwrap())
        .await
        .unwrap();
    assert_eq!(ipc_ev.actor, "plugin:json-inspect");

    // 4. Resource bound via HTTP (`loop-bomb` -> 422 PLUGIN_RESOURCE_EXCEEDED, block untouched)
    let loop_resp = client
        .post(format!("{base}/v1/local/plugins/loop-bomb/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &session_cookie)
        .json(&serde_json::json!({
            "block_id": json_blk_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(loop_resp.status().as_u16(), 422);
    let loop_json: Value = loop_resp.json().await.unwrap();
    assert_eq!(loop_json["error"]["code"], "PLUGIN_RESOURCE_EXCEEDED");

    // 5. Daemon `POST /v1/local/format` auto-discovers WASM `transform` plugin (`lang = "calc"`)
    let fmt_resp = client
        .post(format!("{base}/v1/local/format"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &session_cookie)
        .json(&serde_json::json!({
            "content": "rate = 25 * 4\nbonus = rate / 5",
            "lang": "calc"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(fmt_resp.status().as_u16(), 200);
    let fmt_json: Value = fmt_resp.json().await.unwrap();
    assert_eq!(
        fmt_json["data"]["formatted"],
        "rate = 25 * 4 = 100\nbonus = rate / 5 = 20"
    );

    // 5b. Conflicted block (`has_conflict == true`) without `expected_heads`:
    //     read-only `Inspector` succeeds (`200`), mutating `ReplaceContent` refuses with `409 CONFLICT_PRESENT`!
    let conflict_blk_id = {
        let mut store = daemon.state.store.lock().unwrap();
        let wr_base = store
            .add_block("scratch", "x = 1 + 1", Some("calc"), None, "human", None)
            .unwrap();
        let wr_local = store
            .update_block(
                &wr_base.block_id,
                "x = 10 + 20",
                std::slice::from_ref(&wr_base.op_id),
                false,
                "human",
            )
            .unwrap();

        let kr_json: Value =
            serde_json::from_slice(&fs::read(data_dir.join("smk_keyring.local.json")).unwrap()).unwrap();
        let smk_kid_s = kr_json["current_smk_kid"].as_str().unwrap();
        let smk_hex = kr_json["generations"][smk_kid_s].as_str().unwrap();
        let mut smk = [0u8; 32];
        for i in 0..32 {
            smk[i] = u8::from_str_radix(&smk_hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        let smk_kid = SmkKid::parse(smk_kid_s).unwrap();
        let mut gen = MonotonicUlidGen::new();
        let remote_dev = DeviceId::parse("dev_m5p2fork01").unwrap();
        let c_bid = BlockId::parse(&wr_base.block_id).unwrap();
        let r_op = OpId::from_ulid(gen.next(1_795_800_100_000, [8u8; 10]));
        let r_key = KeyId::from_ulid(gen.next(1_795_800_100_001, [9u8; 10]));
        let r_bdek = [0x42u8; 32];
        let r_mnr1 = encrypt_mnr1(
            smk_kid,
            &smk,
            1,
            &KeyRecordV1 {
                v: 1,
                key_id: r_key,
                block_id: c_bid.0,
                tier: 1,
                created_hlc: Hlc::new(1_795_800_100_000, 0, remote_dev.clone()).canonical_string(),
                created_by: remote_dev.clone(),
                bdek: r_bdek.to_vec(),
            },
            [10u8; 24],
        )
        .unwrap();
        let r_mnb1 = encrypt_mnb1(
            c_bid.as_bytes(),
            r_op,
            r_key,
            &r_bdek,
            "x = 300 + 400",
            [11u8; 24],
        )
        .unwrap();
        store
            .apply_remote_block_op_for_sync(RemoteBlockOpParams {
                remote_device: remote_dev.clone(),
                block_id: c_bid,
                op_id: r_op,
                parents: vec![OpId::parse(&wr_base.op_id).unwrap()],
                op_type: OpType::Update,
                hlc: Hlc::new(1_795_800_100_000, 0, remote_dev),
                tier: 1,
                key_id: r_key,
                new_key_record: Some((1, r_mnr1)),
                mnb1: r_mnb1,
                public_hint: None,
            })
            .unwrap();
        let det = store.get_block(&wr_local.block_id).unwrap();
        assert!(det.has_conflict);
        assert_eq!(det.versions.len(), 2);
        wr_local.block_id
    };

    let conflict_insp = client
        .post(format!("{base}/v1/local/plugins/calc/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &session_cookie)
        .json(&serde_json::json!({
            "slot": "inspector",
            "action_or_command_id": "eval-gutter",
            "block_id": conflict_blk_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(conflict_insp.status().as_u16(), 200);

    let conflict_mut = client
        .post(format!("{base}/v1/local/plugins/calc/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &session_cookie)
        .json(&serde_json::json!({
            "slot": "command",
            "action_or_command_id": "eval-replace",
            "block_id": conflict_blk_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(conflict_mut.status().as_u16(), 409);
    assert_eq!(
        conflict_mut.json::<Value>().await.unwrap()["error"]["code"],
        "CONFLICT_PRESENT"
    );
    {
        let store = daemon.state.store.lock().unwrap();
        let det = store.get_block(&conflict_blk_id).unwrap();
        assert!(det.has_conflict);
        assert_eq!(det.versions.len(), 2);
    }

    // 6. Lock the block and verify BOTH `/v1/local/plugins/:id/invoke` and `/v1/local/format`
    //    return `423 BLOCK_LOCKED` with ZERO additional WASM instantiations!
    {
        let mut store = daemon.state.store.lock().unwrap();
        let cur_head = store.get_block(&json_blk_id).unwrap().head_op_ids[0].clone();
        lock_block_synthetic(&mut store, &data_dir, &json_blk_id, &cur_head);
    }
    let inst_before_locked = daemon.state.plugin_host.instantiation_count();

    let locked_inv = client
        .post(format!("{base}/v1/local/plugins/calc/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &session_cookie)
        .json(&serde_json::json!({
            "slot": "inspector",
            "action_or_command_id": "eval-gutter",
            "block_id": json_blk_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(locked_inv.status().as_u16(), 423);
    assert_eq!(
        locked_inv.json::<Value>().await.unwrap()["error"]["code"],
        "BLOCK_LOCKED"
    );

    let locked_fmt = client
        .post(format!("{base}/v1/local/format"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &session_cookie)
        .json(&serde_json::json!({
            "content": "1 + 1",
            "lang": "calc",
            "block_id": json_blk_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(locked_fmt.status().as_u16(), 423);
    assert_eq!(
        locked_fmt.json::<Value>().await.unwrap()["error"]["code"],
        "BLOCK_LOCKED"
    );
    assert_eq!(
        daemon.state.plugin_host.instantiation_count(),
        inst_before_locked,
        "Daemon MUST NOT instantiate WASM plugins when refusing a locked Tier 2 block"
    );

    daemon.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn cross_buffer_and_same_buffer_insert_block_cli_and_daemon() {
    let dir = temp_test_dir("cross-insert");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();

    for (pid, resp_json) in [
        (
            "cross-insert",
            br#"{"kind":"insert_block","buffer":"archive","lang":"markdown","content":"cross-buffer note"}"#[..].as_ref(),
        ),
        (
            "same-insert",
            br#"{"kind":"insert_block","buffer":"scratch","lang":"markdown","content":"same-buffer note"}"#[..].as_ref(),
        ),
    ] {
        let pdir = plugins_dir.join(pid);
        fs::create_dir_all(&pdir).unwrap();
        fs::write(
            pdir.join("plugin.toml"),
            format!(
                r#"
schema_version = 1
id = "{pid}"
name = "{pid}"
version = "0.1.0"
slots = ["command"]
runtime = "wasm"
module_rel_path = "mod.wasm"

[[contributes.commands]]
id = "emit"
title = "Emit Block"
"#
            ),
        )
        .unwrap();
        fs::write(pdir.join("mod.wasm"), build_static_response_wasm(resp_json)).unwrap();
    }

    // Create secondary buffer `archive` with an initial block, and two blocks in `scratch`
    let buf_create = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["buf", "create", "archive", "--json"],
        None,
        &[],
    );
    assert_eq!(buf_create.status.code(), Some(0));
    let archive_buf_id = parse_json_stdout(&buf_create)["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let arch_seed = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", "archive-seed", "--buf", "archive", "--json"],
        None,
        &[],
    );
    assert_eq!(arch_seed.status.code(), Some(0));

    let s1_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", "scratch-first", "--buf", "scratch", "--json"],
        None,
        &[],
    );
    assert_eq!(s1_out.status.code(), Some(0));
    let s1_json = parse_json_stdout(&s1_out);
    let src_blk_1 = s1_json["data"]["block_id"].as_str().unwrap().to_string();
    let scratch_buf_id = s1_json["data"]["buffer_id"].as_str().unwrap().to_string();

    let s2_out = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["add", "scratch-second", "--buf", "scratch", "--json"],
        None,
        &[],
    );
    assert_eq!(s2_out.status.code(), Some(0));
    let src_blk_2 = parse_json_stdout(&s2_out)["data"]["block_id"]
        .as_str()
        .unwrap()
        .to_string();

    // 1. Standalone CLI: cross-buffer `InsertBlock` (`buffer: Some("archive")`, `after_block_id: None`)
    //    with `--block <src_blk_1>` succeeds (exit 0) instead of failing with exit 3 `NOT_FOUND`.
    let cli_cross = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "cross-insert", "--block", &src_blk_1, "--json"],
        None,
        &[],
    );
    assert_eq!(
        cli_cross.status.code(),
        Some(0),
        "CLI cross-buffer InsertBlock failed: stdout={} stderr={}",
        String::from_utf8_lossy(&cli_cross.stdout),
        String::from_utf8_lossy(&cli_cross.stderr)
    );
    let cli_cross_j = parse_json_stdout(&cli_cross);
    assert_eq!(cli_cross_j["data"]["actor"], "plugin:cross-insert");
    assert_eq!(cli_cross_j["data"]["receipt"]["buffer_id"], archive_buf_id);
    let cli_cross_blk_id = cli_cross_j["data"]["receipt"]["block_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Same-buffer `InsertBlock` (`buffer: Some("scratch")` by name, `after_block_id: None`)
    // still defaults `after_block_id` to `src_blk_1` so it lands between `src_blk_1` and `src_blk_2`!
    let cli_same = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "same-insert", "--block", &src_blk_1, "--json"],
        None,
        &[],
    );
    assert_eq!(cli_same.status.code(), Some(0));
    let cli_same_blk_id = parse_json_stdout(&cli_same)["data"]["receipt"]["block_id"]
        .as_str()
        .unwrap()
        .to_string();

    {
        let store = LocalStore::open(&data_dir).unwrap();
        let scratch_ids: Vec<String> = store
            .list_blocks(Some("scratch"), 20)
            .unwrap()
            .into_iter()
            .map(|b| b.id)
            .collect();
        assert_eq!(
            scratch_ids,
            vec![src_blk_1.clone(), cli_same_blk_id.clone(), src_blk_2.clone()],
            "same-buffer InsertBlock by buffer name must insert immediately after target block"
        );
        let archive_blocks = store.list_blocks(Some("archive"), 20).unwrap();
        assert_eq!(archive_blocks.len(), 2);
        assert_eq!(archive_blocks[1].id, cli_cross_blk_id);
    }

    // 2. Daemon HTTP `/v1/local/plugins/:id/invoke` + CLI via live Daemon `LocalIpc`:
    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir.clone(),
    )
    .await
    .unwrap();

    let port = daemon.port;
    let base = format!("http://127.0.0.1:{port}");
    let host_hdr = format!("localhost:{port}");
    let origin_hdr = format!("http://localhost:{port}");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .unwrap();

    let ticket_url = daemon.state.issue_open_ticket().unwrap();
    let ticket_qs = ticket_url.split('?').nth(1).unwrap();
    let ex_resp = client
        .get(format!("{base}/v1/local/auth/exchange?{ticket_qs}"))
        .header("Host", &host_hdr)
        .send()
        .await
        .unwrap();
    assert_eq!(ex_resp.status().as_u16(), 303);
    let session_cookie = ex_resp
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let daemon_cross = client
        .post(format!("{base}/v1/local/plugins/cross-insert/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &session_cookie)
        .json(&serde_json::json!({
            "block_id": src_blk_1,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        daemon_cross.status().as_u16(),
        200,
        "Daemon cross-buffer InsertBlock must return 200 instead of 404 NOT_FOUND"
    );
    let daemon_cross_j: Value = daemon_cross.json().await.unwrap();
    assert_eq!(daemon_cross_j["data"]["actor"], "plugin:cross-insert");
    assert_eq!(daemon_cross_j["data"]["receipt"]["buffer_id"], archive_buf_id);
    assert_eq!(daemon_cross_j["data"]["block"]["buffer_id"], archive_buf_id);
    assert_eq!(daemon_cross_j["data"]["block"]["content"], "cross-buffer note");
    let daemon_cross_blk_id = daemon_cross_j["data"]["block"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let daemon_same = client
        .post(format!("{base}/v1/local/plugins/same-insert/invoke"))
        .header("Host", &host_hdr)
        .header("Origin", &origin_hdr)
        .header("Cookie", &session_cookie)
        .json(&serde_json::json!({
            "block_id": src_blk_1,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(daemon_same.status().as_u16(), 200);
    let daemon_same_j: Value = daemon_same.json().await.unwrap();
    assert_eq!(daemon_same_j["data"]["block"]["buffer_id"], scratch_buf_id);
    let daemon_same_blk_id = daemon_same_j["data"]["block"]["id"].as_str().unwrap().to_string();

    // CLI invocation while Daemon is running (routes AddBlock through LocalIpc)
    let ipc_dir = data_dir.clone();
    let ipc_pdir = plugins_dir.clone();
    let ipc_src = src_blk_2.clone();
    let cli_via_ipc = tokio::task::spawn_blocking(move || {
        run_cli_isolated(
            &ipc_dir,
            &ipc_pdir,
            &["ext", "run", "cross-insert", "--block", &ipc_src, "--json"],
            None,
            &[],
        )
    })
    .await
    .unwrap();
    assert_eq!(cli_via_ipc.status.code(), Some(0));
    let ipc_cross_blk_id = parse_json_stdout(&cli_via_ipc)["data"]["receipt"]["block_id"]
        .as_str()
        .unwrap()
        .to_string();

    {
        let store = daemon.state.store.lock().unwrap();
        let scratch_ids: Vec<String> = store
            .list_blocks(Some("scratch"), 20)
            .unwrap()
            .into_iter()
            .map(|b| b.id)
            .collect();
        assert_eq!(
            scratch_ids,
            vec![src_blk_1, daemon_same_blk_id, cli_same_blk_id, src_blk_2]
        );
        let archive_ids: Vec<String> = store
            .list_blocks(Some("archive"), 20)
            .unwrap()
            .into_iter()
            .map(|b| b.id)
            .collect();
        assert_eq!(archive_ids.len(), 4);
        assert_eq!(
            &archive_ids[1..],
            &[cli_cross_blk_id, daemon_cross_blk_id, ipc_cross_blk_id]
        );
    }

    daemon.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reference_plugins_surrogate_pairs_and_calc_scientific_notation() {
    let dir = temp_test_dir("surrogate-sci");
    let data_dir = dir.join("data");
    let plugins_dir = dir.join("plugins");
    install_reference_plugins(&plugins_dir);

    // 1. `mynote format --lang json --action canonical-json` with RFC 8259 UTF-16 surrogate pairs
    //    (including Python `json.dumps(..., ensure_ascii=True)` style escapes, min/max non-BMP, and object keys)
    let ascii_escaped_json =
        br#"{"z_rocket":"\ud83d\ude80","a_clef":"\uD834\uDD1E","bounds":["\uD800\uDC00","\uDBFF\uDFFF"],"\ud83d\ude80":42}"#;
    let fmt_ok = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", "--lang", "json", "--action", "canonical-json", "--json"],
        Some(ascii_escaped_json),
        &[],
    );
    assert_eq!(
        fmt_ok.status.code(),
        Some(0),
        "canonical-json must accept valid RFC 8259 surrogate pairs: stdout={} stderr={}",
        String::from_utf8_lossy(&fmt_ok.stdout),
        String::from_utf8_lossy(&fmt_ok.stderr)
    );
    let formatted_str = parse_json_stdout(&fmt_ok)["data"]["formatted"]
        .as_str()
        .unwrap()
        .to_string();
    let reparsed: Value = serde_json::from_str(&formatted_str).unwrap();
    assert_eq!(reparsed["z_rocket"], "🚀");
    assert_eq!(reparsed["a_clef"], "𝄞");
    assert_eq!(reparsed["bounds"][0], "\u{10000}");
    assert_eq!(reparsed["bounds"][1], "\u{10FFFF}");
    assert_eq!(reparsed["🚀"], 42);
    assert!(formatted_str.find("\"a_clef\"").unwrap() < formatted_str.find("\"z_rocket\"").unwrap());

    // 2. `mynote ext run json-inspect` (`canonical-json`, `inspect-kv`, `inspect-table`) on surrogate-escaped JSON
    let run_canon = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &[
            "ext",
            "run",
            "json-inspect",
            "canonical-json",
            "--stdin",
            "--arg",
            "compact=true",
            "--json",
        ],
        Some(br#"{"b":"\ud83d\ude80\ud83c\udf89","a":1}"#),
        &[],
    );
    assert_eq!(run_canon.status.code(), Some(0));
    let run_canon_j = parse_json_stdout(&run_canon);
    assert_eq!(run_canon_j["data"]["result"]["kind"], "replace_content");
    assert_eq!(
        run_canon_j["data"]["result"]["content"],
        "{\"a\":1,\"b\":\"🚀🎉\"}"
    );

    let run_kv = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "json-inspect", "inspect-kv", "--stdin", "--json"],
        Some(br#"{"status":"\ud83d\ude80 ok"}"#),
        &[],
    );
    assert_eq!(run_kv.status.code(), Some(0));
    let run_kv_j = parse_json_stdout(&run_kv);
    assert_eq!(run_kv_j["data"]["result"]["kind"], "view");
    assert_eq!(
        run_kv_j["data"]["result"]["view"]["items"][2],
        serde_json::json!({"key": "status", "value": "🚀 ok"})
    );

    let run_tbl = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["ext", "run", "json-inspect", "inspect-table", "--stdin", "--json"],
        Some(br#"[{"id":1,"icon":"\ud83d\ude80"}]"#),
        &[],
    );
    assert_eq!(run_tbl.status.code(), Some(0));
    let run_tbl_j = parse_json_stdout(&run_tbl);
    assert_eq!(run_tbl_j["data"]["result"]["kind"], "view");
    assert_eq!(
        run_tbl_j["data"]["result"]["view"]["rows"][0],
        serde_json::json!(["🚀", "1"])
    );

    // 3. Lone / malformed UTF-16 surrogates MUST still be rejected!
    for bad_json in [
        &br#"{"bad":"\ud83d"}"#[..],
        &br#"{"bad":"\ud83dabc"}"#[..],
        &br#"{"bad":"\ud83d\n"}"#[..],
        &br#"{"bad":"\ud83d\u0041"}"#[..],
        &br#"{"bad":"\ud83d\ud83d\ude80"}"#[..],
        &br#"{"bad":"\ude80"}"#[..],
    ] {
        let bad_fmt = run_cli_isolated(
            &data_dir,
            &plugins_dir,
            &["format", "--lang", "json", "--action", "canonical-json", "--json"],
            Some(bad_json),
            &[],
        );
        assert_eq!(
            bad_fmt.status.code(),
            Some(7),
            "lone surrogate input {:?} must fail with exit 7 FORMAT_SYNTAX_ERROR",
            String::from_utf8_lossy(bad_json)
        );
        assert_eq!(
            parse_json_stdout(&bad_fmt)["error"]["code"],
            "FORMAT_SYNTAX_ERROR"
        );
    }

    // 4. `plugins/calc` scientific notation (`[eE][+-]?[0-9_]+`) + idempotency + Euler `e` coexistence
    let sci_src =
        b"1e6 + 5\n2.5e-3 * 1000\nbig = 1e+6 - 1e2\nmixed = .5e2 + 2 * e\nsep = 1_000e1_0 / 1e12\n1e + 5";
    let fmt_sci = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", "--lang", "calc", "--json"],
        Some(sci_src),
        &[],
    );
    assert_eq!(fmt_sci.status.code(), Some(0));
    let expected_sci = "1e6 + 5 = 1000005\n2.5e-3 * 1000 = 2.5\nbig = 1e+6 - 1e2 = 999900\nmixed = .5e2 + 2 * e = 55.43656366\nsep = 1_000e1_0 / 1e12 = 10\n1e + 5";
    assert_eq!(parse_json_stdout(&fmt_sci)["data"]["formatted"], expected_sci);

    // Second pass must be strictly idempotent
    let fmt_sci_again = run_cli_isolated(
        &data_dir,
        &plugins_dir,
        &["format", "--lang", "calc", "--json"],
        Some(expected_sci.as_bytes()),
        &[],
    );
    assert_eq!(fmt_sci_again.status.code(), Some(0));
    assert_eq!(
        parse_json_stdout(&fmt_sci_again)["data"]["formatted"],
        expected_sci
    );

    let _ = fs::remove_dir_all(&dir);
}
