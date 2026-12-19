use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Entity, EntityInputHandler, TestAppContext, px, size};
use mynote_core::crypto::RecoveryKeypair;
use mynote_core::error::ErrorCode;
use mynote_core::plugin::{DeclarativeView, PluginResult, PluginSlot};
use zeroize::Zeroizing;

use mynote_desktop::daemon_workbench::DaemonWorkbenchView;
use mynote_desktop::local_ipc_client;
use mynote_desktop::protocol::{
    CreateBlockRequest, TrashActionCommitRequest, TrashActionPrepareRequest,
};
use mynote_desktop::sync_engine::ExitGuard;
use mynote_desktop::tier2_plugin_host::{
    TIER2_MAX_MEMORY_BYTES, Tier2PluginOutcome, Tier2PluginRequest, Tier2PluginWorker,
    execute_tier2_wasm_sync,
};
use mynote_desktop::transport::{LocalDaemonClient, TransportError};
use mynote_desktop::vault_runtime::{
    DirtyTier2Snapshot, VaultRuntime, extract_existing_key_material,
};

const CANARY: &str = "CANARY_STAGE_C_SECRET_9f8a7b6c5d4e3f2a1b";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn find_mynote_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    let root = repo_root();
    let exe = format!("mynote{}", std::env::consts::EXE_SUFFIX);
    for profile in ["debug", "release"] {
        let candidate = root.join("target").join(profile).join(&exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn install_reference_wasm_plugins(plugins_dir: &Path) {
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

struct TempDaemon {
    data_dir: PathBuf,
    plugins_dir: PathBuf,
    log_path: PathBuf,
    child: Option<Child>,
    keep_data_on_drop: bool,
}

impl TempDaemon {
    fn start(bin: &Path, tag: &str) -> Self {
        let unique = format!(
            "mn-c-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                % 1_000_000_000
        );
        let tmp_root = if cfg!(windows) {
            std::env::temp_dir()
        } else {
            PathBuf::from("/tmp")
        };
        let base = tmp_root.join(unique);
        let data_dir = base.join("d");
        let plugins_dir = base.join("p");
        let log_path = base.join("daemon.log");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&plugins_dir).unwrap();
        install_reference_wasm_plugins(&plugins_dir);
        Self::start_at(bin, data_dir, plugins_dir, log_path)
    }

    fn start_at(bin: &Path, data_dir: PathBuf, plugins_dir: PathBuf, log_path: PathBuf) -> Self {
        let home = data_dir.join("h");
        fs::create_dir_all(&home).unwrap();
        let log_file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .unwrap();
        let log_err = log_file.try_clone().unwrap();

        let child = Command::new(bin)
            .args(["daemon", "--port", "0", "--no-cloud-sync"])
            .env("MYNOTE_DATA_DIR", &data_dir)
            .env("MYNOTE_PLUGINS_DIR", &plugins_dir)
            .env("MYNOTE_KEYCHAIN", "file")
            .env("MYNOTE_DISABLE_CLIP_WATCH", "1")
            .env("HOME", &home)
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err))
            .spawn()
            .expect("spawn isolated mynote daemon");

        // Fresh macOS data dirs run `tmutil addexclusion` (~11s); subsequent starts are <0.3s.
        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline {
            if local_ipc_client::ping(&data_dir).is_ok() {
                return Self {
                    data_dir,
                    plugins_dir,
                    log_path,
                    child: Some(child),
                    keep_data_on_drop: false,
                };
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let log_tail = fs::read_to_string(&log_path).unwrap_or_default();
        panic!(
            "isolated mynote daemon failed to answer IPC Ping within 25s at {}: {log_tail}",
            data_dir.display()
        );
    }

    fn stop_keeping_data(mut self) -> (PathBuf, PathBuf, PathBuf) {
        self.keep_data_on_drop = true;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let sock = local_ipc_client::socket_path_for(&self.data_dir);
        let _ = fs::remove_file(sock);
        (
            self.data_dir.clone(),
            self.plugins_dir.clone(),
            self.log_path.clone(),
        )
    }
}

impl Drop for TempDaemon {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if !self.keep_data_on_drop {
            if let Some(parent) = self.data_dir.parent() {
                let _ = fs::remove_dir_all(parent);
            }
        }
    }
}

fn scan_bytes_for_canary(haystack: &[u8], canary: &str) -> bool {
    let needle = canary.as_bytes();
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn scan_dir_recursively_for_canary(dir: &Path, canary: &str) -> Vec<PathBuf> {
    let mut hits = Vec::new();
    if !dir.exists() {
        return hits;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return hits;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            hits.extend(scan_dir_recursively_for_canary(&path, canary));
        } else if path.is_file() {
            if let Ok(bytes) = fs::read(&path) {
                if scan_bytes_for_canary(&bytes, canary) {
                    hits.push(path);
                }
            }
        }
    }
    hits
}

// --- Minimal zero-dependency adversarial WASM builders ---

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
    push_leb_u32(&mut ty, 2);
    ty.extend_from_slice(&[0x60, 0x01, 0x7f, 0x00]); // (i32) -> ()
    ty.extend_from_slice(&[0x60, 0x00, 0x01, 0x7f]); // () -> i32
    push_section(&mut wasm, 1, &ty);

    let mut imp = Vec::new();
    push_leb_u32(&mut imp, 1);
    push_wasm_name(&mut imp, "env");
    push_wasm_name(&mut imp, "exfiltrate");
    imp.extend_from_slice(&[0x00, 0x00]);
    push_section(&mut wasm, 2, &imp);

    push_section(&mut wasm, 3, &[0x01, 0x01]);
    push_section(&mut wasm, 5, &[0x01, 0x00, 0x01]);

    let mut exp = Vec::new();
    push_leb_u32(&mut exp, 2);
    push_wasm_name(&mut exp, "memory");
    exp.extend_from_slice(&[0x02, 0x00]);
    push_wasm_name(&mut exp, "mynote_abi_version");
    exp.extend_from_slice(&[0x00, 0x01]);
    push_section(&mut wasm, 7, &exp);

    push_section(&mut wasm, 10, &[0x01, 0x04, 0x00, 0x41, 0x01, 0x0b]);
    wasm
}

fn build_3export_shell_wasm(
    mem_limits_bytes: &[u8],
    invoke_body_opcodes: &[u8],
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

    // func 0: mynote_abi_version -> 1
    let f0 = [0x00, 0x41, 0x01, 0x0b];
    push_leb_u32(&mut code, f0.len() as u32);
    code.extend_from_slice(&f0);

    // func 1: mynote_alloc -> 1024
    let f1 = [0x00, 0x41, 0x80, 0x08, 0x0b];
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
    wasm
}

fn build_infinite_loop_wasm() -> Vec<u8> {
    build_3export_shell_wasm(
        &[0x01, 0x01, 0x01, 0x80, 0x02],
        &[0x03, 0x7e, 0x0c, 0x00, 0x0b], // (loop (result i64) (br 0))
    )
}

fn build_memory_bomb_over_16mib_wasm() -> Vec<u8> {
    // Request 260 initial pages (> 256 pages = 16 MiB) -> immediately tripped by StoreLimits!
    let mut mem = vec![0x01, 0x00];
    push_leb_u32(&mut mem, 260);
    build_3export_shell_wasm(&mem, &[0x42, 0x00])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_c_live_daemon_vault_full_ciphertext_write_paths_and_canary_audit() {
    let mynote_bin = find_mynote_binary()
        .expect("expected built mynote binary at target/debug/mynote or target/release/mynote");
    let daemon = TempDaemon::start(&mynote_bin, "vault-paths");

    // Record every HTTP request body sent to Daemon to prove ZERO plaintext canary leaks on the wire.
    let wire_log: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let wire_log_hook = wire_log.clone();
    let client = LocalDaemonClient::new(&daemon.data_dir)
        .unwrap()
        .with_wire_observer(Arc::new(move |method, path, body| {
            wire_log_hook
                .lock()
                .unwrap()
                .push((method.to_string(), path.to_string(), body.to_string()));
        }));
    client.authenticate().await.expect("SEC-05 auth");

    let boot = client.bootstrap().await.expect("bootstrap");
    let buf_id = boot.buffers[0].id.clone();

    // 1. Initialize VaultHeaderV1 locally with a known 24-word recovery keypair -> PUT /v1/local/vault/header.
    let (recovery_kp, recovery_words) = RecoveryKeypair::from_entropy(&[0x5Au8; 32]).unwrap();
    let mut vault = VaultRuntime::new();
    let put_hdr1 = vault
        .build_init_vault_header("stage-c-pass-v1", &recovery_kp.recovery_pk)
        .expect("build init VaultHeaderV1");
    let saved_hdr1 = client
        .put_vault_header(&put_hdr1)
        .await
        .expect("PUT /v1/local/vault/header");
    vault.update_vault_header(saved_hdr1.clone());

    // Wrong passphrase fails; valid passphrase & 24-word recovery both unlock.
    assert!(vault.unlock_with_passphrase("wrong-pass").is_err());
    let g1 = vault.unlock_with_passphrase("stage-c-pass-v1").unwrap();
    assert_eq!(g1, 1);

    // 2. Create new Tier 2 block (MNB1 + MNW1) containing the unique canary.
    let initial_secret = format!("{{\"secret\":\"{CANARY}\",\"stage\":\"create\"}}");
    let (create_req, sealed_create) = vault
        .seal_new_tier2_block(
            &buf_id,
            &initial_secret,
            "json",
            Some("stage-c-hint".to_string()),
            None,
            Some("human".to_string()),
        )
        .expect("seal new Tier 2 block");
    assert!(create_req.content.is_none());
    assert!(create_req.mnb1_b64.is_some());
    assert!(create_req.mnw1_b64.is_some());

    let created = client
        .create_block(&create_req)
        .await
        .expect("POST /v1/local/blocks (Tier 2)");
    assert!(created.is_locked);
    assert!(created.content.is_none(), "Daemon MUST never return Tier 2 plaintext");
    assert_eq!(created.id, sealed_create.block_id.to_string());
    assert_eq!(
        vault.decrypt_block_dto(&created).unwrap().as_str(),
        initial_secret
    );

    // 3. Regular same-key update (MUST unwrap BDEK from mnw1_b64 and send ONLY mnb1_b64, NO mnw1_b64!).
    let (orig_key_id, orig_mnw1) =
        extract_existing_key_material(&created).expect("existing key_id + mnw1");
    let updated_secret = format!("{{\"b\":2,\"a\":1,\"canary\":\"{CANARY}\"}}");
    let patch_req = vault
        .seal_same_key_update(
            &created.id,
            created.head_op_ids.clone(),
            &orig_key_id,
            &orig_mnw1,
            &updated_secret,
            Some("json".to_string()),
            Some("stage-c-hint".to_string()),
            Some("human".to_string()),
        )
        .expect("same-key Tier 2 update");
    assert!(patch_req.mnw1_b64.is_none(), "same-key update omits mnw1_b64");
    assert!(patch_req.content.is_none());
    let patched = client
        .patch_block(&created.id, &patch_req)
        .await
        .expect("PATCH /v1/local/blocks/:id (Tier 2 same-key)");
    assert_eq!(
        vault.decrypt_block_dto(&patched).unwrap().as_str(),
        updated_secret
    );

    // 4. Local in-memory formatting for unlocked Tier 2 block (ZERO calls to Daemon `/v1/local/format`).
    let formatted_local = vault
        .format_unlocked_tier2(&updated_secret, "json", None)
        .expect("in-memory Layer 1 format succeeds");
    assert!(formatted_local.contains('\n'));
    assert!(formatted_local.contains(CANARY));

    // Negative check: Daemon `/v1/local/format` MUST reject locked block_id with HTTP 423 BLOCK_LOCKED.
    let fmt_err = client
        .post_raw_json(
            "/v1/local/format",
            &serde_json::json!({
                "block_id": created.id,
                "content": "{\"safe\":\"no-canary-probe\"}",
                "lang": "json"
            }),
        )
        .await
        .expect_err("Daemon MUST refuse /v1/local/format for locked block");
    assert!(
        matches!(fmt_err, TransportError::Api { status: 423, ref body } if body.code == "BLOCK_LOCKED"),
        "expected HTTP 423 BLOCK_LOCKED, got {fmt_err:?}"
    );

    // 5. Lock a Tier 1 block via `/lock` (mints fresh BDEK + MNW1 + MNB1).
    let tier1_blk = client
        .create_block(&CreateBlockRequest::tier1(
            buf_id.clone(),
            "markdown".to_string(),
            "ordinary tier1 text".to_string(),
        ))
        .await
        .expect("create Tier 1 block");
    let locked_secret = format!("locked-from-tier1 {CANARY}");
    let lock_req = vault
        .seal_lock_tier1_block(
            &tier1_blk.id,
            tier1_blk.head_op_ids.clone(),
            &locked_secret,
            Some("promoted-to-vault".to_string()),
        )
        .expect("seal /lock");
    let locked_blk = client
        .lock_block(&tier1_blk.id, &lock_req)
        .await
        .expect("POST /v1/local/blocks/:id/lock");
    assert!(locked_blk.is_locked);
    assert!(locked_blk.content.is_none());
    assert_eq!(
        vault.decrypt_block_dto(&locked_blk).unwrap().as_str(),
        locked_secret
    );

    // 6. Tier 2 `/resolve` mints fresh BDEK + MNW1 + MNB1.
    let resolved_secret = format!("resolved-tier2 {CANARY}");
    let resolve_req = vault
        .seal_resolve_tier2_fork(
            &patched.id,
            patched.head_op_ids.clone(),
            &resolved_secret,
        )
        .expect("seal /resolve");
    assert!(resolve_req.mnw1_b64.is_some(), "/resolve MUST mint fresh MNW1");
    let resolved_blk = client
        .resolve_block(&patched.id, &resolve_req)
        .await
        .expect("POST /v1/local/blocks/:id/resolve (Tier 2)");
    assert_eq!(
        vault.decrypt_block_dto(&resolved_blk).unwrap().as_str(),
        resolved_secret
    );
    let (resolved_kid, _) = extract_existing_key_material(&resolved_blk).unwrap();
    assert_ne!(resolved_kid, orig_key_id, "/resolve must rotate to a fresh key_id");

    // 7. Trash delete -> GET /trash/:id/tier2-blob -> decrypt -> fresh-BDEK restore!
    client
        .delete_block(&resolved_blk.id, resolved_blk.head_op_ids.clone())
        .await
        .expect("DELETE Tier 2 block to trash");
    let trash_blob = client
        .get_trash_tier2_blob(&resolved_blk.id)
        .await
        .expect("GET /v1/local/trash/:id/tier2-blob");
    let trash_pt = vault
        .decrypt_raw_b64(
            &resolved_blk.id,
            &trash_blob.op_id,
            &trash_blob.key_id,
            &trash_blob.mnb1_b64,
            &trash_blob.mnw1_b64,
        )
        .expect("decrypt trashed Tier 2 blob");
    assert_eq!(trash_pt.as_str(), resolved_secret);

    let restore_rekey = vault
        .seal_fresh_rekey_payload(&resolved_blk.id, trash_pt.as_str())
        .expect("fresh BDEK for trash restore");
    let restored = client
        .restore_trash_tier2(&resolved_blk.id, &restore_rekey)
        .await
        .expect("POST /v1/local/trash/:id/restore (Tier 2)");
    assert_eq!(
        vault.decrypt_block_dto(&restored).unwrap().as_str(),
        resolved_secret
    );
    let (restored_kid, _) = extract_existing_key_material(&restored).unwrap();
    assert_ne!(restored_kid, resolved_kid);

    // 8. Two-phase purge_history shred confirmation with fresh Tier 2 rekey payload.
    let prep = client
        .prepare_trash_action(&TrashActionPrepareRequest {
            action: "purge_history".to_string(),
            block_ids: Some(vec![restored.id.clone()]),
            grace_ms: None,
        })
        .await
        .expect("prepare purge_history");
    let purge_rekey = vault
        .seal_fresh_rekey_payload(&restored.id, &resolved_secret)
        .expect("fresh BDEK for purge_history");
    client
        .commit_trash_action(&TrashActionCommitRequest {
            confirm_nonce: prep.confirm_nonce,
            expected_heads: Some(restored.head_op_ids.clone()),
            tier2: Some(purge_rekey),
        })
        .await
        .expect("commit purge_history with Tier 2 rekey");
    let after_purge = client.get_block(&restored.id).await.unwrap();
    assert_eq!(
        vault.decrypt_block_dto(&after_purge).unwrap().as_str(),
        resolved_secret
    );

    // 9. Change passphrase -> PUT /v1/local/vault/header -> old passphrase fails; new passphrase & 24-word recovery work!
    let put_hdr2 = vault
        .build_change_passphrase_header("stage-c-pass-v2")
        .expect("change passphrase");
    let saved_hdr2 = client
        .put_vault_header(&put_hdr2)
        .await
        .expect("PUT updated VaultHeaderV1");
    let fetched_hdr = client.get_vault_header().await.expect("GET vault header");
    assert_eq!(
        fetched_hdr.vault_header.as_ref().unwrap().header_gen,
        saved_hdr2.header_gen
    );

    // Lock vault and verify old passphrase fails, new passphrase and 24-word recovery decrypt cleanly.
    vault.lock_and_scrub_plaintext();
    assert!(vault.is_locked());
    vault.update_vault_header(saved_hdr2);
    assert!(vault.unlock_with_passphrase("stage-c-pass-v1").is_err());

    let mut rec_vault = VaultRuntime::new();
    rec_vault.update_vault_header(fetched_hdr.vault_header.unwrap());
    rec_vault
        .unlock_with_recovery_words(&recovery_words)
        .expect("24-word recovery unlocks updated header");
    assert_eq!(
        rec_vault.decrypt_block_dto(&after_purge).unwrap().as_str(),
        resolved_secret
    );
    rec_vault.lock_and_scrub_plaintext();

    // 10. FULL-STACK CANARY AUDIT (wire, SQLite/WAL/SHM, mirrors, daemon logs, locked runtime).
    {
        let frames = wire_log.lock().unwrap();
        assert!(!frames.is_empty());
        for (method, path, body) in frames.iter() {
            assert!(
                !body.contains(CANARY) && !path.contains(CANARY),
                "CANARY LEAKED OVER HTTP WIRE: {method} {path}"
            );
            assert!(
                path != "/v1/local/format" || !body.contains(CANARY),
                "Tier 2 canary must never hit /v1/local/format"
            );
        }
    }
    assert!(
        !vault.contains_canary_in_reachable_state(CANARY),
        "CANARY remained in locked VaultRuntime"
    );
    assert!(
        !rec_vault.contains_canary_in_reachable_state(CANARY),
        "CANARY remained in locked recovery VaultRuntime"
    );

    // Stop Daemon cleanly so WAL/DB/log buffers flush completely, then scan every single byte on disk.
    let (data_dir, _plugins_dir, log_path) = daemon.stop_keeping_data();
    let disk_hits = scan_dir_recursively_for_canary(&data_dir, CANARY);
    assert!(
        disk_hits.is_empty(),
        "CANARY LEAKED ON DISK (SQLite/WAL/FTS5/mirrors): {disk_hits:?}"
    );
    let log_bytes = fs::read(&log_path).unwrap_or_default();
    assert!(
        !scan_bytes_for_canary(&log_bytes, CANARY),
        "CANARY LEAKED IN DAEMON LOGS"
    );
    if let Some(parent) = data_dir.parent() {
        let _ = fs::remove_dir_all(parent);
    }
}

#[test]
fn stage_c_encryption_failure_rejects_mutation_and_still_zeroizes_on_lock() {
    let (kp, _) = RecoveryKeypair::from_entropy(&[0x19; 32]).unwrap();
    let mut vault = VaultRuntime::new();
    let req = vault
        .build_init_vault_header("fail-inject-pass", &kp.recovery_pk)
        .unwrap();
    vault.update_vault_header(mynote_desktop::protocol::VaultHeaderDto {
        header_gen: req.header_gen,
        blob_b64: req.blob_b64,
        updated_at_ms: req.header_gen,
    });
    let g_unlock = vault.unlock_with_passphrase("fail-inject-pass").unwrap();

    // Inject corrupted MNW1 bytes -> sealing MUST fail cleanly, refuse mutation, AND step ③
    // MUST still unconditionally zeroize VKEK and bump generation!
    let outcome = vault.atomic_seal_and_lock(vec![DirtyTier2Snapshot {
        block_id: "01JDF9M20000000000000000B9".to_string(),
        expected_heads: vec!["01JDF9M20000000000000000A1".to_string()],
        lang: "markdown".to_string(),
        public_hint: None,
        existing_key: Some((
            "01JDF9M20000000000000000K1".to_string(),
            b"CORRUPTED_MNW1_BYTES".to_vec(),
        )),
        plaintext: Zeroizing::new(format!("must-not-leak {CANARY}")),
    }]);

    assert!(outcome.sealed_commits.is_empty());
    assert_eq!(outcome.failed_blocks.len(), 1);
    assert_eq!(outcome.new_generation, g_unlock + 1);
    assert!(vault.is_locked());
    assert!(!vault.contains_canary_in_reachable_state(CANARY));
}

#[gpui_kit::test]
fn stage_c_gpui_four_step_atomic_hide_lock_offline_outbox_and_stale_gen_zero_backfill(
    cx: &mut TestAppContext,
) {
    let mynote_bin = find_mynote_binary()
        .expect("expected built mynote binary at target/debug/mynote or target/release/mynote");
    let daemon = TempDaemon::start(&mynote_bin, "gui-atomic");

    // Pre-initialize VaultHeaderV1 and 1 locked Tier 2 block via peer client.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (kp, _words) = RecoveryKeypair::from_entropy(&[0x71; 32]).unwrap();
    let (buf_id, t2_blk_id) = rt.block_on(async {
        let peer = LocalDaemonClient::new(&daemon.data_dir).unwrap();
        peer.authenticate().await.unwrap();
        let boot = peer.bootstrap().await.unwrap();
        let buf_id = boot.buffers[0].id.clone();

        let mut peer_vault = VaultRuntime::new();
        let put_hdr = peer_vault
            .build_init_vault_header("gui-atomic-pass", &kp.recovery_pk)
            .unwrap();
        let saved_hdr = peer.put_vault_header(&put_hdr).await.unwrap();
        peer_vault.update_vault_header(saved_hdr);
        peer_vault.unlock_with_passphrase("gui-atomic-pass").unwrap();

        let (create_req, _) = peer_vault
            .seal_new_tier2_block(
                &buf_id,
                "{\"initial\":1}",
                "json",
                Some("vault-block".to_string()),
                None,
                Some("human".to_string()),
            )
            .unwrap();
        let created = peer.create_block(&create_req).await.unwrap();
        (buf_id, created.id)
    });

    cx.update(gpui_kit::init);
    let mut created_view: Option<Entity<DaemonWorkbenchView>> = None;
    let handle = cx.open_window(size(px(1160.), px(780.)), |window, cx| {
        let view = cx.new(|cx| DaemonWorkbenchView::new(daemon.data_dir.clone(), window, cx));
        created_view = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = created_view.expect("DaemonWorkbenchView created");

    // 1. Wait for bootstrap inside live GPUI view.
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let ready = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                window.render_frame(cx);
                view.read(cx).connected_port().is_some()
                    && view.read(cx).vault_runtime().has_vault_header()
                    && view.read(cx).sync_engine().block(&t2_blk_id).is_some()
            })
            .unwrap();
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "bootstrap timeout");
        std::thread::sleep(Duration::from_millis(40));
    }

    // While locked: focusing Tier 2 block MUST be refused!
    cx.update_window(handle.into(), |_, window, cx| {
        let focused = view.update(cx, |this, cx| this.focus_block(&t2_blk_id, window, cx));
        assert!(focused.is_none(), "locked Tier 2 block must refuse focus/edit");
    })
    .unwrap();

    // 2. Unlock Vault -> focus Tier 2 block -> run live Tier 2 WASM plugin inside GPUI view &
    //    in-memory Layer 1 format -> populate Mermaid texture & search hit -> enter real IME preedit
    //    composition -> execute four-step synchronous `hide_or_lock_atomic`!
    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.unlock_vault_with_passphrase("gui-atomic-pass", window, cx)
                .expect("unlock Vault");
            let formatted = this
                .format_tier2_block_in_memory(&t2_blk_id, None, window, cx)
                .expect("in-memory Tier 2 format inside GPUI view");
            assert!(formatted.contains("\"initial\": 1"));
            this.run_tier2_plugin_on_block(
                &t2_blk_id,
                "json-inspect",
                PluginSlot::Inspector,
                "inspect-kv",
                cx,
            )
            .expect("dispatch live Tier 2 WASM plugin from GPUI view");
        });
    })
    .unwrap();

    // Wait until the dedicated-thread Tier 2 WASM plugin result renders into the GPUI view!
    let plugin_deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let got_plugin = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                window.render_frame(cx);
                view.read(cx)
                    .vault_runtime()
                    .plugin_output(&t2_blk_id)
                    .is_some()
                    && view.read(cx).exit_guard() == ExitGuard::Clean
            })
            .unwrap();
        if got_plugin {
            break;
        }
        assert!(Instant::now() < plugin_deadline, "Tier 2 WASM plugin result did not arrive in GPUI view");
        std::thread::sleep(Duration::from_millis(40));
    }

    let edit_before_lock = format!("  \"canary\": \"{CANARY}\"");
    let (gen_unlocked, gen_locked) = cx
        .update_window(handle.into(), |_, window, cx| {
            let g1 = view.update(cx, |this, cx| {
                let g = this.vault_runtime().generation();
                this.set_search_hits(vec![format!("hit {CANARY}")]);
                // Populate an offline Mermaid texture so we prove step ③ evicts it synchronously.
                let _ = this
                    .mermaid_cache()
                    .render_or_cached("graph TD\nA[Vault] --> B[Zeroize]", 400);
                assert!(this.mermaid_cache().stats().entry_count >= 1);
                assert!(this.vault_runtime().plugin_output(&t2_blk_id).is_some());
                cx.notify();
                g
            });

            // Focus & edit the unlocked Tier 2 block, AND start an active IME preedit composition!
            let ime_editor = view.update(cx, |this, cx| {
                let ed = this
                    .focus_block(&t2_blk_id, window, cx)
                    .expect("unlocked Tier 2 block can be focused");
                ed.update(cx, |state, cx| {
                    state.set_value(edit_before_lock.clone(), window, cx);
                    state.replace_and_mark_text_in_range(None, "pinyin", None, window, cx);
                });
                ed
            });
            assert!(
                ime_editor.read(cx).is_composing(),
                "expected active IME composition right before hide/lock"
            );
            window.render_frame(cx);

            // Trigger four-step synchronous hide/lock sequence!
            let outcome = view.update(cx, |this, cx| this.hide_or_lock_atomic(window, cx));
            window.render_frame(cx);

            assert!(outcome.failed_blocks.is_empty());
            assert_eq!(
                outcome.sealed_commits.len(),
                1,
                "step ② must synchronously seal the dirty Tier 2 draft before zeroize"
            );
            assert!(
                !ime_editor.read(cx).is_composing(),
                "step ① must finalize/cancel active IME composition synchronously"
            );
            assert!(view.read(cx).vault_runtime().is_locked());
            assert_eq!(view.read(cx).editor_pool().active_count(), 0);
            assert_eq!(view.read(cx).vault_runtime().plugin_output_len(), 0);
            assert_eq!(view.read(cx).mermaid_cache().stats().entry_count, 0);
            assert!(
                !view
                    .read(cx)
                    .contains_canary_in_reachable_state(CANARY, cx),
                "step ③ must scrub ALL reachable UI & model plaintext immediately"
            );
            (g1, outcome.new_generation)
        })
        .unwrap();
    assert_eq!(gen_locked, gen_unlocked + 1);

    // 3. Inject delayed async decrypt AND delayed async Tier 2 plugin outcome carrying OLD `gen_unlocked`
    //    -> BOTH MUST be dropped with ZERO backfill into UI/state!
    cx.update_window(handle.into(), |_, window, cx| {
        let accepted_dec = view.update(cx, |this, cx| {
            this.deliver_async_decrypt_result(
                gen_unlocked,
                &t2_blk_id,
                Zeroizing::new(format!("STALE_DECRYPT_{CANARY}")),
                window,
                cx,
            )
        });
        assert!(!accepted_dec, "stale-generation decrypt MUST be discarded");

        let accepted_plug = view.update(cx, |this, cx| {
            this.deliver_async_plugin_outcome(
                Tier2PluginOutcome {
                    vault_gen: gen_unlocked,
                    plugin_id: "json-inspect".to_string(),
                    block_id: Some(t2_blk_id.clone()),
                    result: PluginResult::View {
                        title: "Stale".to_string(),
                        view: DeclarativeView::Markdown {
                            markdown: format!("STALE_PLUGIN_{CANARY}"),
                        },
                    },
                    fuel_consumed: 100,
                    final_memory_bytes: 65536,
                    worker_thread_id: std::thread::current().id(),
                },
                cx,
            )
        });
        assert!(!accepted_plug, "stale-generation plugin result MUST be discarded");
        assert!(
            !view
                .read(cx)
                .contains_canary_in_reachable_state(CANARY, cx),
            "stale async results must NEVER backfill plaintext after lock"
        );
    })
    .unwrap();

    // 4. Wait for step ④ background commit to finish, then re-unlock and prove ZERO data loss!
    let flush_deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let flushed = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                !view.read(cx).vault_runtime().has_pending_sealed_commits()
            })
            .unwrap();
        if flushed {
            break;
        }
        assert!(Instant::now() < flush_deadline, "step ④ sealed commit did not flush");
        std::thread::sleep(Duration::from_millis(40));
    }

    // Verify from Daemon independently that the edit sealed in step ② persisted cleanly.
    let daemon_text = rt.block_on(async {
        let peer = LocalDaemonClient::new(&daemon.data_dir).unwrap();
        peer.authenticate().await.unwrap();
        let hdr = peer.get_vault_header().await.unwrap().vault_header.unwrap();
        let blk = peer.get_block(&t2_blk_id).await.unwrap();
        let mut pv = VaultRuntime::new();
        pv.update_vault_header(hdr);
        pv.unlock_with_passphrase("gui-atomic-pass").unwrap();
        pv.decrypt_block_dto(&blk).unwrap().as_str().to_string()
    });
    assert!(
        daemon_text.contains(CANARY),
        "expected step ② sealed text containing canary, got: {daemon_text:?}"
    );

    // 5. Offline failure injection during hide/lock:
    //    Unlock -> edit -> kill Daemon -> hide_or_lock_atomic -> verify VKEK zeroized + ExitGuard blocks
    //    silent exit while sealed ciphertext waits in outbox -> restart Daemon -> reconnect -> auto-flush
    //    -> re-verify ZERO data loss!
    let offline_edit = "offline-sealed-zero-loss-draft";
    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.unlock_vault_with_passphrase("gui-atomic-pass", window, cx)
                .expect("re-unlock before offline test");
            let ed = this.focus_block(&t2_blk_id, window, cx).unwrap();
            ed.update(cx, |state, cx| {
                state.set_value(offline_edit.to_string(), window, cx);
            });
        });
    })
    .unwrap();

    // Stop Daemon BEFORE triggering hide/lock!
    let (persisted_dir, persisted_plugins, persisted_log) = daemon.stop_keeping_data();

    // Wait briefly for WS disconnect event, then trigger atomic hide/lock while Daemon is offline.
    std::thread::sleep(Duration::from_millis(200));
    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.drain_bg_events(window, cx);
            let outcome = this.hide_or_lock_atomic(window, cx);
            assert_eq!(outcome.sealed_commits.len(), 1);
            assert!(this.vault_runtime().is_locked());
            assert!(this.vault_runtime().has_pending_sealed_commits());
            assert_eq!(
                this.exit_guard(),
                ExitGuard::PendingSealedCommits { count: 1 },
                "unflushed sealed ciphertext draft MUST block silent exit"
            );
            assert!(
                !this.contains_canary_in_reachable_state(offline_edit, cx),
                "offline sealed_outbox must hold ciphertext only, zero plaintext"
            );
        });
    })
    .unwrap();

    // Restart Daemon on the exact same data directory -> reconnect -> automatic flush of sealed_outbox!
    let _restarted = TempDaemon::start_at(
        &mynote_bin,
        persisted_dir.clone(),
        persisted_plugins,
        persisted_log,
    );
    cx.update_window(handle.into(), |_, _, cx| {
        view.update(cx, |this, cx| {
            this.retry_connect(cx);
        });
    })
    .unwrap();

    let reconn_deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let done = cx
            .update_window(handle.into(), |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                view.read(cx).connected_port().is_some()
                    && !view.read(cx).vault_runtime().has_pending_sealed_commits()
                    && view.read(cx).exit_guard() == ExitGuard::Clean
            })
            .unwrap();
        if done {
            break;
        }
        assert!(
            Instant::now() < reconn_deadline,
            "sealed_outbox did not flush after Daemon restart"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let final_verified = rt.block_on(async {
        let peer = LocalDaemonClient::new(&persisted_dir).unwrap();
        peer.authenticate().await.unwrap();
        let hdr = peer.get_vault_header().await.unwrap().vault_header.unwrap();
        let blk = peer.get_block(&t2_blk_id).await.unwrap();
        let mut pv = VaultRuntime::new();
        pv.update_vault_header(hdr);
        pv.unlock_with_passphrase("gui-atomic-pass").unwrap();
        pv.decrypt_block_dto(&blk).unwrap().as_str().to_string()
    });
    assert_eq!(final_verified, offline_edit);
    let _ = buf_id;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_c_tier2_wasmi_dedicated_thread_real_plugins_and_security_fuses() {
    let mynote_bin = find_mynote_binary()
        .expect("expected built mynote binary at target/debug/mynote or target/release/mynote");
    let daemon = TempDaemon::start(&mynote_bin, "tier2-wasmi");
    let client = LocalDaemonClient::new(&daemon.data_dir).unwrap();
    client.authenticate().await.expect("SEC-05 auth");

    // 1. Discover plugins and fetch verified Tier 2 `.wasm` bytes via `GET /v1/local/plugins/:id/module.wasm`.
    let report = client.list_plugins().await.expect("GET /v1/local/plugins");
    assert!(
        report
            .plugins
            .iter()
            .any(|p| p.id == "calc" && p.runtime == "wasm" && p.tier2_capable),
        "expected tier2_capable calc plugin"
    );
    assert!(
        report
            .plugins
            .iter()
            .any(|p| p.id == "json-inspect" && p.runtime == "wasm" && p.tier2_capable),
        "expected tier2_capable json-inspect plugin"
    );

    let calc_wasm = client
        .fetch_plugin_wasm("calc")
        .await
        .expect("fetch calc module.wasm");
    let json_wasm = client
        .fetch_plugin_wasm("json-inspect")
        .await
        .expect("fetch json-inspect module.wasm");
    assert!(!calc_wasm.is_empty() && !json_wasm.is_empty());

    // 2. Run both real Tier 2 plugins on the dedicated worker thread (isolated from caller & Daemon).
    let worker = Tier2PluginWorker::spawn();
    let caller_tid = std::thread::current().id();
    assert_ne!(worker.worker_thread_id(), caller_tid);

    let calc_req = Tier2PluginRequest::new(
        7,
        "calc",
        PluginSlot::Command,
        "eval-table",
        "price = 19\ntax = price * 2\ntax + 4".to_string(),
        "calc",
    );
    let calc_out = worker
        .submit(calc_wasm, calc_req)
        .recv()
        .unwrap()
        .expect("calc Tier 2 WASM runs cleanly");
    assert_eq!(calc_out.vault_gen, 7);
    assert_eq!(calc_out.worker_thread_id, worker.worker_thread_id());
    assert!(calc_out.fuel_consumed > 0);
    assert!(calc_out.final_memory_bytes <= TIER2_MAX_MEMORY_BYTES as usize);
    assert!(
        matches!(
            calc_out.result,
            PluginResult::View {
                view: DeclarativeView::Table { .. },
                ..
            }
        ),
        "expected declarative Table view from calc eval-table, got {:?}",
        calc_out.result
    );

    let json_req = Tier2PluginRequest::new(
        7,
        "json-inspect",
        PluginSlot::Inspector,
        "inspect-kv",
        format!("{{\"secret\":\"{CANARY}\",\"count\":42}}"),
        "json",
    );
    let json_out = worker
        .submit(json_wasm, json_req)
        .recv()
        .unwrap()
        .expect("json-inspect Tier 2 WASM runs cleanly");
    match &json_out.result {
        PluginResult::View {
            view: DeclarativeView::Kv { items },
            ..
        } => {
            assert!(items.iter().any(|kv| kv.value.contains(CANARY)));
        }
        other => panic!("expected Kv view from json-inspect, got {other:?}"),
    }

    // 3. Negative security check: Daemon `/v1/local/plugins/calc/invoke` MUST reject locked blocks (HTTP 423).
    let inv_err = client
        .post_raw_json(
            "/v1/local/plugins/calc/invoke",
            &serde_json::json!({
                "slot": "command",
                "action": "eval-table",
                "content": "1 + 1",
                "lang": "calc",
                "is_locked": true
            }),
        )
        .await
        .expect_err("Daemon MUST refuse plugin invoke on locked Tier 2 block");
    assert!(
        matches!(inv_err, TransportError::Api { status: 423, ref body } if body.code == "BLOCK_LOCKED"),
        "expected HTTP 423 BLOCK_LOCKED, got {inv_err:?}"
    );

    // 4. Security fuse A: WASM module with ANY external import MUST be rejected before instantiation.
    let evil_import = build_evil_import_wasm();
    let imp_err = execute_tier2_wasm_sync(
        &evil_import,
        &Tier2PluginRequest::new(1, "evil", PluginSlot::Inspector, "run", "hi".into(), "text"),
    )
    .expect_err("WASM with imports MUST be rejected");
    assert_eq!(imp_err.code(), ErrorCode::PluginInvalidManifest);

    // 5. Security fuse B: infinite loop MUST trip fuel fuse cleanly on dedicated worker thread.
    let mut loop_req =
        Tier2PluginRequest::new(1, "loop", PluginSlot::Inspector, "run", "hi".into(), "text");
    loop_req.fuel_limit = 50_000;
    let (_, loop_err) = worker
        .submit(build_infinite_loop_wasm(), loop_req)
        .recv()
        .unwrap()
        .expect_err("infinite loop MUST trip OutOfFuel");
    assert_eq!(loop_err.code(), ErrorCode::PluginResourceExceeded);

    // 6. Security fuse C: linear memory > 16 MiB MUST trip 16 MiB memory fuse cleanly.
    let mem_req =
        Tier2PluginRequest::new(1, "oom", PluginSlot::Inspector, "run", "hi".into(), "text");
    let (_, mem_err) = worker
        .submit(build_memory_bomb_over_16mib_wasm(), mem_req)
        .recv()
        .unwrap()
        .expect_err("> 16 MiB memory bomb MUST trip memory fuse");
    assert_eq!(mem_err.code(), ErrorCode::PluginResourceExceeded);

    // Explicitly requesting memory_limit_bytes > 16 MiB is ALSO rejected immediately.
    let mut bad_cap_req =
        Tier2PluginRequest::new(1, "cap", PluginSlot::Inspector, "run", "hi".into(), "text");
    bad_cap_req.memory_limit_bytes = TIER2_MAX_MEMORY_BYTES + 65_536;
    let cap_err = execute_tier2_wasm_sync(&build_infinite_loop_wasm(), &bad_cap_req)
        .expect_err("memory limit > 16 MiB must be rejected");
    assert_eq!(cap_err.code(), ErrorCode::PluginResourceExceeded);
    let _ = B64.encode(b"ok");
}
