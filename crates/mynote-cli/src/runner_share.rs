//! CLI handler for `mynote share {create,sync,ls,info,revoke,destroy-all,rm,sweep,preview,target}`.
//!
//! Security rules:
//! - Passwords and Cloudflare publish tokens are read strictly via `--password-stdin` / `--token-stdin`,
//!   never argv flags.
//! - Locked Tier 2 blocks fail closed with exit `5` (`BLOCK_LOCKED`).
//! - `#k=<master_key>` is emitted strictly in one-time output and never saved in SQLite (stored in OS
//!   Keyring only for same-URL re-sync, wiped on revoke / destroy-all).

use crate::cli::{ShareCommand, ShareTargetCommand};
use crate::output::{emit_error, emit_json, CliMeta, OutputMode};
use crate::share_drivers::{
    destroy_all_on_cloudflare, fetch_cloudflare_share_info, load_target_config, load_target_token,
    now_epoch_ms, probe_cloudflare_share_health, publish_to_cloudflare, resync_on_cloudflare,
    revoke_on_cloudflare, save_target_token, validate_share_endpoint, RevocationHandle, ShareTargetConfig,
};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::ids::MonotonicUlidGen;
use mynote_core::share::{
    compile_share_bundle, decode_fragment_key_b64u, decode_share_setup_code, encode_share_setup_code,
    format_share_url, strip_url_fragment, CompileShareInput, ShareDriverKind, ShareLifecycleStatus,
    ShareProtectionMode, ShareSetupCodeV1, ShareStorageBackend, ShareThemePreset, ShareTtlPreset,
};
use mynote_store::{
    normalize_share_profile_id, share_manage_token_key, share_master_key_secret_key, LocalStore,
    NewBlockShareInput, ShareDriverProfileRecord, ShareListFilter, UpdateBlockShareSyncInput,
};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::time::Instant;
use zeroize::Zeroizing;

fn emit_ok<T: serde::Serialize>(data: &T, human: &str, mode: OutputMode, meta: CliMeta) -> i32 {
    match mode {
        OutputMode::Json | OutputMode::Jsonl => emit_json(data, meta),
        OutputMode::Human => {
            print!("{human}");
        }
    }
    0
}

fn store_meta(store: &LocalStore, started: Instant) -> CliMeta {
    let status = store.sync_status().ok();
    CliMeta {
        local_op_count_pending: status.as_ref().map(|s| s.pending_ops).unwrap_or(0),
        sync_state: status
            .map(|s| s.sync_state)
            .unwrap_or_else(|| "local_only".to_string()),
        redacted_locked_count: 0,
        duration_ms: started.elapsed().as_millis() as u64,
    }
}

fn read_secret_from_stdin(label: &str) -> Result<Zeroizing<String>, CoreError> {
    let mut buf = Zeroizing::new(String::new());
    io::stdin().read_to_string(&mut buf).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("failed reading {label} from stdin: {e}"),
            "Pipe the secret into stdin",
        )
    })?;
    let trimmed = buf.trim_end_matches(['\r', '\n']).to_string();
    if trimmed.trim().is_empty() {
        return Err(CoreError::new(
            ErrorCode::EmptyStdinRefused,
            format!("{label} from stdin cannot be empty"),
            "Provide a non-empty value",
        ));
    }
    Ok(Zeroizing::new(trimmed))
}

fn poke_daemon_after_share_mutation(store: &LocalStore) {
    let _ = crate::local_ipc::try_send_ipc(
        store.data_dir(),
        &crate::local_ipc::LocalIpcRequest::Poke { fast_flush: true },
        std::time::Duration::from_secs(2),
    );
}

fn run_async<F: std::future::Future>(fut: F) -> Result<F::Output, CoreError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                e.to_string(),
                "Failed starting tokio runtime",
            )
        })?;
    Ok(rt.block_on(fut))
}

fn resolve_cli_target(
    store: &LocalStore,
    requested: Option<&str>,
) -> Result<ShareDriverProfileRecord, CoreError> {
    let profiles = store.list_share_driver_profiles()?;
    if let Some(pid) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        return profiles.into_iter().find(|p| p.profile_id == pid).ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("Cloudflare Share target '{pid}' not found"),
                "List targets via 'mynote share target ls'",
            )
        });
    }
    profiles
        .iter()
        .find(|p| p.is_default)
        .cloned()
        .or_else(|| profiles.into_iter().next())
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                "no Cloudflare Share target configured",
                "Run: mynote share target set cf https://share.example.com --default --token-stdin",
            )
        })
}

pub(crate) fn handle_share(
    store: &mut LocalStore,
    action: &ShareCommand,
    _non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<i32, CoreError> {
    match action {
        ShareCommand::Create {
            block_id,
            protection,
            password_stdin,
            ttl,
            max_views,
            target,
            storage,
            theme,
        } => {
            let p_mode = ShareProtectionMode::parse(protection)?;
            let ttl_preset = ShareTtlPreset::parse(ttl)?;
            let storage_backend = ShareStorageBackend::parse(storage)?;
            let theme_preset = ShareThemePreset::parse(theme)?;
            let password = if p_mode == ShareProtectionMode::Password {
                if !*password_stdin {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        "password mode requires --password-stdin to avoid argv leakage",
                        "Pipe the share password via --password-stdin",
                    ));
                }
                Some(read_secret_from_stdin("share password")?)
            } else {
                None
            };

            let blk = store.get_block(block_id)?;
            if blk.is_locked {
                return Err(CoreError::new(
                    ErrorCode::BlockLocked,
                    "locked Tier 2 Vault blocks cannot be shared directly from CLI",
                    "Open mynote-desktop, unlock the Vault, and seal the block in client RAM",
                ));
            }
            let Some(content) = blk.content.as_deref() else {
                return Err(CoreError::new(
                    ErrorCode::BlockLocked,
                    "block content unavailable",
                    "Ensure block key is available before sharing",
                ));
            };
            let profile = resolve_cli_target(store, target.as_deref())?;
            let ptok = load_target_token(store, &profile.profile_id)?;
            let now = now_epoch_ms();
            let expires_at_ms = ttl_preset.expires_at_ms(now);
            let mut master_key = [0u8; 32];
            let mut kdf_salt = [0u8; 16];
            let mut iv = [0u8; 12];
            let mut rand_80 = [0u8; 10];
            getrandom::fill(&mut master_key)
                .and_then(|_| getrandom::fill(&mut kdf_salt))
                .and_then(|_| getrandom::fill(&mut iv))
                .and_then(|_| getrandom::fill(&mut rand_80))
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, format!("CSPRNG failed: {e}"), "Retry")
                })?;
            let mut gen = MonotonicUlidGen::default();
            let share_id = gen.next(now.max(0) as u64, rand_80).to_string();
            let compiled = compile_share_bundle(&CompileShareInput {
                share_id: &share_id,
                content,
                lang: &blk.lang,
                mode: p_mode,
                password: password.as_deref().map(String::as_str),
                theme: theme_preset,
                revision: 1,
                created_at_ms: now,
                expires_at_ms,
                max_views: *max_views,
                master_key,
                kdf_salt,
                iv,
            })?;

            let receipt = run_async(publish_to_cloudflare(
                &profile,
                ptok.as_deref().map(String::as_str),
                &compiled.gateway_bundle,
                Some(storage_backend),
                share_manage_token_key(&share_id),
            ))??;
            let clean_url = strip_url_fragment(&receipt.public_url).to_string();
            if let Some(ref mtok) = receipt.manage_token {
                store.save_share_secret(&share_manage_token_key(&share_id), mtok)?;
            }
            if let Some(ref frag) = compiled.url_fragment_key_b64u {
                store.save_share_secret(&share_master_key_secret_key(&share_id), frag)?;
            }
            let rev_json =
                serde_json::to_string(&receipt.revocation_handle).unwrap_or_else(|_| "{}".to_string());
            let saved = store.insert_block_share(&NewBlockShareInput {
                share_id: &share_id,
                block_id,
                buffer_id: &blk.buffer_id,
                lang: &blk.lang,
                title_preview: &compiled.title_preview,
                protection_mode: p_mode,
                driver_kind: ShareDriverKind::CloudflareShare,
                profile_id: &profile.profile_id,
                public_url: &clean_url,
                storage_backend: &receipt.storage_backend,
                object_key: &receipt.object_key,
                revision: receipt.revision,
                theme: theme_preset.as_str(),
                server_enforced_ttl: true,
                max_views: *max_views,
                created_at_ms: now,
                expires_at_ms,
                revocation_json: &rev_json,
                content_sha256: &compiled.content_sha256_hex,
            })?;
            let _ = store.mark_share_ledger_locally_mutated(None);
            poke_daemon_after_share_mutation(store);
            let full_url = format_share_url(
                &clean_url,
                compiled.url_fragment_key_b64u.as_deref().map(String::as_str),
            );
            let data = serde_json::json!({
                "share": saved,
                "share_url": full_url.as_str(),
            });
            let human = format!(
                "{}  v{}  {}  {}\n",
                saved.share_id,
                saved.revision,
                saved.storage_backend,
                full_url.as_str()
            );
            Ok(emit_ok(&data, &human, mode, store_meta(store, started)))
        }
        ShareCommand::Sync {
            share_id,
            password_stdin,
            storage,
            ttl,
        } => {
            let Some(rec) = store.get_block_share(share_id)? else {
                return Err(CoreError::new(
                    ErrorCode::NotFound,
                    format!("share '{share_id}' not found"),
                    "List shares via 'mynote share ls'",
                ));
            };
            if rec.status != ShareLifecycleStatus::Active {
                return Err(CoreError::new(
                    ErrorCode::ConflictPresent,
                    format!(
                        "share '{share_id}' is {} and cannot be synced",
                        rec.status.as_str()
                    ),
                    "Create a new share link instead",
                ));
            }
            let blk = store.get_block(&rec.block_id)?;
            if blk.is_locked {
                return Err(CoreError::new(
                    ErrorCode::BlockLocked,
                    "locked Tier 2 Vault blocks must be re-sealed inside mynote-desktop RAM",
                    "Sync this share from mynote-desktop while Vault is unlocked",
                ));
            }
            let Some(content) = blk.content.as_deref() else {
                return Err(CoreError::new(
                    ErrorCode::BlockLocked,
                    "block content unavailable",
                    "Ensure block key is available",
                ));
            };
            let password = if rec.protection_mode == ShareProtectionMode::Password {
                if !*password_stdin {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        "syncing a password-protected share requires --password-stdin",
                        "Pipe the share password via --password-stdin",
                    ));
                }
                Some(read_secret_from_stdin("share password")?)
            } else {
                None
            };
            let master_key = if rec.protection_mode == ShareProtectionMode::Public {
                [0u8; 32]
            } else {
                let Some(mk_b64) = store.load_share_secret(&share_master_key_secret_key(share_id))? else {
                    return Err(CoreError::new(
                        ErrorCode::NotFound,
                        "share master key missing from OS Keyring; cannot re-sync same URL",
                        "Create a new share link instead",
                    ));
                };
                *decode_fragment_key_b64u(&mk_b64)?
            };
            let now = now_epoch_ms();
            let next_exp = match ttl.as_deref() {
                Some(raw) => ShareTtlPreset::parse(raw)?.expires_at_ms(now),
                None => rec.expires_at_ms,
            };
            let req_storage = storage.as_deref().map(ShareStorageBackend::parse).transpose()?;
            let mut kdf_salt = [0u8; 16];
            let mut iv = [0u8; 12];
            getrandom::fill(&mut kdf_salt)
                .and_then(|_| getrandom::fill(&mut iv))
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, format!("CSPRNG failed: {e}"), "Retry")
                })?;
            let theme = ShareThemePreset::parse(&rec.theme).unwrap_or(ShareThemePreset::Auto);
            let next_rev = rec.revision.saturating_add(1);
            let compiled = compile_share_bundle(&CompileShareInput {
                share_id,
                content,
                lang: &blk.lang,
                mode: rec.protection_mode,
                password: password.as_deref().map(String::as_str),
                theme,
                revision: next_rev,
                created_at_ms: rec.created_at_ms,
                expires_at_ms: next_exp,
                max_views: rec.max_views,
                master_key,
                kdf_salt,
                iv,
            })?;
            let handle: RevocationHandle = serde_json::from_str(&rec.revocation_json).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "Corrupt revocation_json",
                )
            })?;
            let ptok = load_target_token(store, &rec.profile_id)?;
            let mtok = store
                .load_share_secret(&share_manage_token_key(share_id))
                .ok()
                .flatten();
            let receipt = run_async(resync_on_cloudflare(
                &handle,
                ptok.as_deref().map(String::as_str),
                mtok.as_deref().map(String::as_str),
                &compiled.gateway_bundle,
                req_storage,
            ))??;
            let updated_handle = RevocationHandle {
                storage_backend: receipt.storage_backend.clone(),
                object_key: receipt.object_key.clone(),
                ..handle
            };
            let rev_json =
                serde_json::to_string(&updated_handle).unwrap_or_else(|_| rec.revocation_json.clone());
            let updated = store.update_block_share_synced(&UpdateBlockShareSyncInput {
                share_id,
                title_preview: &compiled.title_preview,
                storage_backend: &receipt.storage_backend,
                object_key: &receipt.object_key,
                revision: receipt.revision,
                updated_at_ms: receipt.updated_at_ms,
                expires_at_ms: next_exp,
                revocation_json: &rev_json,
                content_sha256: &compiled.content_sha256_hex,
            })?;
            let _ = store.mark_share_ledger_locally_mutated(None);
            poke_daemon_after_share_mutation(store);
            let human = format!(
                "Synced {} -> v{} ({}) {}\n",
                updated.share_id, updated.revision, updated.storage_backend, updated.public_url
            );
            Ok(emit_ok(&updated, &human, mode, store_meta(store, started)))
        }
        ShareCommand::Ls { block, status, limit } => {
            let st = status.as_deref().map(ShareLifecycleStatus::parse).transpose()?;
            let shares = store.list_block_shares(&ShareListFilter {
                block_id: block.clone(),
                status: st,
                limit: Some(*limit),
            })?;
            let human = if shares.is_empty() {
                "No shares found.\n".to_string()
            } else {
                shares
                    .iter()
                    .map(|s| {
                        format!(
                            "{}  {}  v{}  {}  {}  {}\n",
                            s.share_id,
                            s.status.as_str(),
                            s.revision,
                            s.storage_backend,
                            s.protection_mode.as_str(),
                            s.public_url
                        )
                    })
                    .collect()
            };
            Ok(emit_ok(&shares, &human, mode, store_meta(store, started)))
        }
        ShareCommand::Info { share_id } => {
            let Some(rec) = store.get_block_share(share_id)? else {
                return Err(CoreError::new(
                    ErrorCode::NotFound,
                    format!("share '{share_id}' not found"),
                    "Run 'mynote share ls' to see active shares",
                ));
            };
            let ptok = load_target_token(store, &rec.profile_id)?;
            let mtok = store
                .load_share_secret(&share_manage_token_key(share_id))
                .ok()
                .flatten();
            let remote_info = if let Ok(h) = serde_json::from_str::<RevocationHandle>(&rec.revocation_json) {
                run_async(fetch_cloudflare_share_info(
                    &h,
                    ptok.as_deref().map(String::as_str),
                    mtok.as_deref().map(String::as_str),
                ))?
                .ok()
                .flatten()
            } else {
                None
            };
            let data = serde_json::json!({ "share": rec, "remote_info": remote_info });
            let human = format!(
                "{} ({} v{} {}) {}\n",
                rec.share_id,
                rec.status.as_str(),
                rec.revision,
                rec.storage_backend,
                rec.public_url
            );
            Ok(emit_ok(&data, &human, mode, store_meta(store, started)))
        }
        ShareCommand::Revoke { share_id } => {
            let Some(rec) = store.get_block_share(share_id)? else {
                return Err(CoreError::new(
                    ErrorCode::NotFound,
                    format!("share '{share_id}' not found"),
                    "Run 'mynote share ls'",
                ));
            };
            let handle: RevocationHandle = serde_json::from_str(&rec.revocation_json).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "Corrupt revocation_json",
                )
            })?;
            let ptok = load_target_token(store, &rec.profile_id)?;
            let mtok = store
                .load_share_secret(&share_manage_token_key(share_id))
                .ok()
                .flatten();
            let now = now_epoch_ms();
            match run_async(revoke_on_cloudflare(
                &handle,
                ptok.as_deref().map(String::as_str),
                mtok.as_deref().map(String::as_str),
            ))? {
                Ok(()) => {
                    store.mark_share_revoked(share_id, now)?;
                    let _ = store.mark_share_ledger_locally_mutated(None);
                    poke_daemon_after_share_mutation(store);
                    let updated = store.get_block_share(share_id)?;
                    Ok(emit_ok(
                        &updated,
                        &format!("Revoked & destroyed {share_id}\n"),
                        mode,
                        store_meta(store, started),
                    ))
                }
                Err(e) => {
                    store.mark_share_revoking_error(share_id, e.message())?;
                    let _ = store.mark_share_ledger_locally_mutated(None);
                    poke_daemon_after_share_mutation(store);
                    Ok(emit_error(&e, mode, store_meta(store, started), quiet))
                }
            }
        }
        ShareCommand::DestroyAll { yes } => {
            if !*yes {
                return Err(CoreError::new(
                    ErrorCode::UiConfirmationRequired,
                    "destroy-all permanently deletes all published Cloudflare share files",
                    "Pass --yes to confirm destruction",
                ));
            }
            let now = now_epoch_ms();
            let targets = store.list_share_driver_profiles()?;
            let active_rows = store.list_active_and_revoking_shares()?;
            let mut destroyed_count = 0usize;
            let mut failed_targets = Vec::new();
            let mut cleared_profiles = BTreeSet::new();
            for t in targets {
                let ptok = load_target_token(store, &t.profile_id)?;
                match run_async(destroy_all_on_cloudflare(&t, ptok.as_deref().map(String::as_str)))? {
                    Ok(res) if res.ok => {
                        destroyed_count += res.destroyed_count;
                        cleared_profiles.insert(t.profile_id);
                    }
                    Ok(res) => {
                        destroyed_count += res.destroyed_count;
                        failed_targets.push(
                            serde_json::json!({ "profile_id": t.profile_id, "failed_shares": res.failed }),
                        );
                    }
                    Err(e) => {
                        failed_targets
                            .push(serde_json::json!({ "profile_id": t.profile_id, "error": e.message() }));
                    }
                }
            }
            let mut local_revoked = 0usize;
            for r in active_rows {
                if cleared_profiles.contains(&r.profile_id) {
                    store.mark_share_revoked(&r.share_id, now)?;
                    local_revoked += 1;
                }
            }
            if local_revoked > 0 {
                let _ = store.mark_share_ledger_locally_mutated(None);
                poke_daemon_after_share_mutation(store);
            }
            let data = serde_json::json!({
                "ok": failed_targets.is_empty(),
                "destroyed_count": destroyed_count,
                "local_revoked": local_revoked,
                "failed_targets": failed_targets,
            });
            let human = format!(
                "Destroyed {destroyed_count} remote share files ({local_revoked} local records revoked)\n"
            );
            Ok(emit_ok(&data, &human, mode, store_meta(store, started)))
        }
        ShareCommand::Rm {
            share_id,
            force_abandon,
        } => {
            store.purge_inactive_share_record(share_id, *force_abandon)?;
            let _ = store.mark_share_ledger_locally_mutated(Some((share_id, now_epoch_ms())));
            poke_daemon_after_share_mutation(store);
            let data = serde_json::json!({ "deleted": share_id });
            Ok(emit_ok(
                &data,
                &format!("Removed record {share_id}\n"),
                mode,
                store_meta(store, started),
            ))
        }
        ShareCommand::Sweep => {
            let now = now_epoch_ms();
            let due = store.due_expired_shares_for_sweep(now)?;
            let mut swept = 0usize;
            let mut failed = 0usize;
            for rec in due {
                let is_expiry = rec.status == ShareLifecycleStatus::Active;
                let Ok(handle) = serde_json::from_str::<RevocationHandle>(&rec.revocation_json) else {
                    store.mark_share_revoking_error(&rec.share_id, "corrupt revocation handle")?;
                    failed += 1;
                    continue;
                };
                let ptok = load_target_token(store, &rec.profile_id)?;
                let mtok = store
                    .load_share_secret(&share_manage_token_key(&rec.share_id))
                    .ok()
                    .flatten();
                match run_async(revoke_on_cloudflare(
                    &handle,
                    ptok.as_deref().map(String::as_str),
                    mtok.as_deref().map(String::as_str),
                ))? {
                    Ok(()) => {
                        if is_expiry {
                            store.mark_share_expired(&rec.share_id, now)?;
                        } else {
                            store.mark_share_revoked(&rec.share_id, now)?;
                        }
                        swept += 1;
                    }
                    Err(e) => {
                        store.mark_share_revoking_error(&rec.share_id, e.message())?;
                        failed += 1;
                    }
                }
            }
            if swept > 0 {
                let _ = store.mark_share_ledger_locally_mutated(None);
                poke_daemon_after_share_mutation(store);
            }
            let data = serde_json::json!({ "swept": swept, "failed": failed });
            Ok(emit_ok(
                &data,
                &format!("Swept {swept} shares ({failed} failed)\n"),
                mode,
                store_meta(store, started),
            ))
        }
        ShareCommand::Preview {
            block_id,
            out,
            protection,
            password_stdin,
            theme,
        } => {
            let p_mode = ShareProtectionMode::parse(protection)?;
            let theme_preset = ShareThemePreset::parse(theme)?;
            let password = if p_mode == ShareProtectionMode::Password {
                if !*password_stdin {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        "password preview requires --password-stdin",
                        "Pipe password via --password-stdin",
                    ));
                }
                Some(read_secret_from_stdin("share password")?)
            } else {
                None
            };
            let blk = store.get_block(block_id)?;
            if blk.is_locked {
                return Err(CoreError::new(
                    ErrorCode::BlockLocked,
                    "locked Tier 2 blocks cannot be previewed from CLI",
                    "Unlock inside mynote-desktop",
                ));
            }
            let content = blk.content.as_deref().ok_or_else(|| {
                CoreError::new(
                    ErrorCode::BlockLocked,
                    "block content unavailable",
                    "Check block key",
                )
            })?;
            let mut master_key = [0u8; 32];
            let mut kdf_salt = [0u8; 16];
            let mut iv = [0u8; 12];
            getrandom::fill(&mut master_key)
                .and_then(|_| getrandom::fill(&mut kdf_salt))
                .and_then(|_| getrandom::fill(&mut iv))
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, format!("CSPRNG failed: {e}"), "Retry")
                })?;
            let compiled = compile_share_bundle(&CompileShareInput {
                share_id: "offline-preview",
                content,
                lang: &blk.lang,
                mode: p_mode,
                password: password.as_deref().map(String::as_str),
                theme: theme_preset,
                revision: 1,
                created_at_ms: now_epoch_ms(),
                expires_at_ms: None,
                max_views: None,
                master_key,
                kdf_salt,
                iv,
            })?;
            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent).map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "Check output path")
                    })?;
                }
            }
            fs::write(out, &compiled.standalone_html)
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "Check output path"))?;
            let data = serde_json::json!({ "out": out.display().to_string(), "bytes": compiled.standalone_html.len() });
            Ok(emit_ok(
                &data,
                &format!(
                    "Wrote offline preview to {} ({} bytes)\n",
                    out.display(),
                    compiled.standalone_html.len()
                ),
                mode,
                store_meta(store, started),
            ))
        }
        ShareCommand::Target { action: t_act } => handle_target(store, t_act, mode, started),
    }
}

fn handle_target(
    store: &mut LocalStore,
    action: &ShareTargetCommand,
    mode: OutputMode,
    started: Instant,
) -> Result<i32, CoreError> {
    match action {
        ShareTargetCommand::Ls => {
            let targets = store.list_share_driver_profiles()?;
            let human = if targets.is_empty() {
                "No Cloudflare Share targets configured.\n".to_string()
            } else {
                targets
                    .iter()
                    .map(|p| {
                        let cfg = load_target_config(p).unwrap_or_default();
                        format!(
                            "{}  {}  {}  [{}]{}\n",
                            p.profile_id,
                            p.label,
                            cfg.endpoint,
                            cfg.storage_backend.as_str(),
                            if p.is_default { " (default)" } else { "" }
                        )
                    })
                    .collect()
            };
            Ok(emit_ok(&targets, &human, mode, store_meta(store, started)))
        }
        ShareTargetCommand::Set {
            profile_id,
            endpoint,
            label,
            storage,
            default,
            token_stdin,
        } => {
            let pid = normalize_share_profile_id(profile_id)?;
            let clean_endpoint = validate_share_endpoint(endpoint)?;
            let storage_backend = ShareStorageBackend::parse(storage)?;
            let cfg = ShareTargetConfig {
                endpoint: clean_endpoint,
                storage_backend,
            };
            let rec = ShareDriverProfileRecord {
                profile_id: pid.clone(),
                driver_kind: ShareDriverKind::CloudflareShare,
                label: label.clone().unwrap_or_else(|| pid.clone()),
                config_json: serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string()),
                is_default: *default,
                updated_at_ms: now_epoch_ms(),
            };
            let existing_has_token = load_target_token(store, &pid)?.is_some();
            let tok_opt = if *token_stdin {
                Some(read_secret_from_stdin("SHARE_PUBLISH_TOKEN")?)
            } else {
                None
            };
            if tok_opt.is_none() && !existing_has_token {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "missing Cloudflare Share publish token (SHARE_PUBLISH_TOKEN)",
                    "Pass --token-stdin when creating a new share target",
                ));
            }
            store.upsert_share_driver_profile(&rec)?;
            if let Some(tok) = tok_opt {
                save_target_token(store, &pid, &tok)?;
            }
            let _ = store.mark_share_config_locally_mutated(None);
            poke_daemon_after_share_mutation(store);
            let data = serde_json::json!({ "target": rec, "config": cfg });
            Ok(emit_ok(
                &data,
                &format!("Saved Cloudflare Share target {pid}\n"),
                mode,
                store_meta(store, started),
            ))
        }
        ShareTargetCommand::Test { profile_id } => {
            let profile = resolve_cli_target(store, Some(profile_id))?;
            let ptok = load_target_token(store, &profile.profile_id)?;
            let res = run_async(probe_cloudflare_share_health(
                &profile,
                ptok.as_deref().map(String::as_str),
            ))??;
            let human = format!(
                "OK default={} backends={:?} active={}\n",
                res.default_backend, res.available_backends, res.active_shares
            );
            Ok(emit_ok(&res, &human, mode, store_meta(store, started)))
        }
        ShareTargetCommand::Rm { profile_id } => {
            let deleted = store.delete_share_driver_profile(profile_id)?;
            if deleted {
                let _ = store.mark_share_config_locally_mutated(Some((profile_id, now_epoch_ms())));
                poke_daemon_after_share_mutation(store);
            }
            let data = serde_json::json!({ "deleted": deleted, "profile_id": profile_id });
            Ok(emit_ok(
                &data,
                &format!("Deleted target {profile_id}: {deleted}\n"),
                mode,
                store_meta(store, started),
            ))
        }
        ShareTargetCommand::ExportCode { profile_id } => {
            let profile = resolve_cli_target(store, Some(profile_id))?;
            let ptok = load_target_token(store, &profile.profile_id)?.ok_or_else(|| {
                CoreError::new(
                    ErrorCode::InvalidArgument,
                    "missing Cloudflare Share publish token (SHARE_PUBLISH_TOKEN)",
                    "Set the publish token first via 'mynote share target set --token-stdin'",
                )
            })?;
            let cfg = load_target_config(&profile)?;
            let setup_code = encode_share_setup_code(&ShareSetupCodeV1 {
                v: 1,
                profile_id: profile.profile_id,
                label: profile.label,
                endpoint: cfg.endpoint,
                storage_backend: cfg.storage_backend,
                api_token: ptok.as_str().to_string(),
            })?;
            let data = serde_json::json!({ "setup_code": setup_code });
            Ok(emit_ok(
                &data,
                &format!("{setup_code}\n"),
                mode,
                store_meta(store, started),
            ))
        }
        ShareTargetCommand::ImportCode { code_stdin, code } => {
            let raw = if *code_stdin {
                read_secret_from_stdin("SHARE_SETUP_CODE")?
            } else if let Some(c) = code {
                zeroize::Zeroizing::new(c.clone())
            } else {
                read_secret_from_stdin("SHARE_SETUP_CODE")?
            };
            let parsed = decode_share_setup_code(&raw)?;
            let pid = normalize_share_profile_id(&parsed.profile_id)?;
            let clean_endpoint = validate_share_endpoint(&parsed.endpoint)?;
            let cfg = ShareTargetConfig {
                endpoint: clean_endpoint,
                storage_backend: parsed.storage_backend,
            };
            let rec = ShareDriverProfileRecord {
                profile_id: pid.clone(),
                driver_kind: ShareDriverKind::CloudflareShare,
                label: if parsed.label.trim().is_empty() {
                    pid.clone()
                } else {
                    parsed.label.trim().to_string()
                },
                config_json: serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string()),
                is_default: true,
                updated_at_ms: now_epoch_ms(),
            };
            store.upsert_share_driver_profile(&rec)?;
            save_target_token(store, &pid, &parsed.api_token)?;
            let _ = store.mark_share_config_locally_mutated(None);
            poke_daemon_after_share_mutation(store);
            let data = serde_json::json!({ "target": rec, "config": cfg });
            Ok(emit_ok(
                &data,
                &format!("Imported Cloudflare Share target {pid}\n"),
                mode,
                store_meta(store, started),
            ))
        }
    }
}
