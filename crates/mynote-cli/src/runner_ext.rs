//! `mynote ext ls / run` CLI handler (`M5-P2`, D10).

use crate::cli::ExtCommand;
use crate::local_ipc::{ApplyMeta, ApplyRequest};
use crate::output::{emit_error, emit_json, emit_jsonl, OutputMode};
use crate::runner::{empty_meta, store_meta, try_daemon_apply};
use crate::wasm_host::{parse_cli_kv_args, resolve_invocation_target, WasmPluginHost};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::plugin::{DeclarativeView, PluginOptionKind, PluginResult, PluginSlot};
use mynote_store::store::{LocalStore, WriteReceipt};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::time::Instant;
use zeroize::Zeroizing;

fn parse_slot_flag(raw: &str) -> Result<PluginSlot, CoreError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "transform" => Ok(PluginSlot::Transform),
        "command" => Ok(PluginSlot::Command),
        "inspector" => Ok(PluginSlot::Inspector),
        "reactor" => Ok(PluginSlot::Reactor),
        other => Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid --slot '{other}' (expected transform, command, inspector, or reactor)"),
            "Pass --slot transform|command|inspector",
        )),
    }
}

pub(crate) fn handle_ext(
    data_dir: &Path,
    action: &ExtCommand,
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> i32 {
    let host = WasmPluginHost::with_data_dir(data_dir.to_path_buf());
    match action {
        ExtCommand::Ls => {
            let report = host.discovery_report();
            match mode {
                OutputMode::Json => emit_json(&report, empty_meta(started)),
                OutputMode::Jsonl => {
                    emit_jsonl(&report.plugins);
                    if !quiet {
                        for diag in &report.errors {
                            let _ = writeln!(
                                io::stderr(),
                                "warning: invalid plugin at {} ({}): {}",
                                diag.manifest_path,
                                diag.code.as_str(),
                                diag.message
                            );
                        }
                    }
                }
                OutputMode::Human => {
                    if report.plugins.is_empty() {
                        println!("(no valid plugins discovered)");
                    } else {
                        for p in &report.plugins {
                            let slots: Vec<&str> = p.slots.iter().map(|s| s.as_str()).collect();
                            let t2 = if p.tier2_capable { "tier2" } else { "tier1-only" };
                            println!(
                                "{:16}  v{:8}  {:5}  {:10}  [{}]  {}",
                                p.id,
                                p.version,
                                p.runtime,
                                t2,
                                slots.join(","),
                                p.name
                            );
                        }
                    }
                    if !quiet {
                        for diag in &report.errors {
                            let _ = writeln!(
                                io::stderr(),
                                "error [{}]: {} ({})",
                                diag.code.as_str(),
                                diag.message,
                                diag.manifest_path
                            );
                        }
                    }
                }
            }
            0
        }
        ExtCommand::Info { plugin_id } => match host.inspect_plugin_detail(plugin_id, data_dir) {
            Ok(detail) => {
                match mode {
                    OutputMode::Json | OutputMode::Jsonl => emit_json(&detail, empty_meta(started)),
                    OutputMode::Human => render_human_plugin_detail(&detail),
                }
                0
            }
            Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
        },
        ExtCommand::Install { path, force } => match host.install_plugin_from_dir(path, *force, data_dir) {
            Ok(summary) => {
                match mode {
                    OutputMode::Json | OutputMode::Jsonl => emit_json(&summary, empty_meta(started)),
                    OutputMode::Human => {
                        println!(
                            "installed plugin '{}' v{} ({}) -> {}",
                            summary.id,
                            summary.version,
                            summary.runtime,
                            summary.plugin_dir.as_deref().unwrap_or("")
                        );
                    }
                }
                0
            }
            Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
        },
        ExtCommand::Uninstall {
            plugin_id,
            purge_config,
        } => match host.uninstall_installed_plugin(plugin_id, data_dir, *purge_config) {
            Ok(report) => {
                match mode {
                    OutputMode::Json | OutputMode::Jsonl => emit_json(&report, empty_meta(started)),
                    OutputMode::Human => {
                        println!(
                            "uninstalled plugin '{}' ({}){}",
                            report.plugin_id,
                            report.removed_dir,
                            if report.purged_config {
                                " [purged options & secrets]"
                            } else {
                                ""
                            }
                        );
                    }
                }
                0
            }
            Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
        },
        ExtCommand::Run {
            plugin_id,
            action_id,
            command,
            slot,
            block,
            stdin,
            lang,
            expected_heads,
            args,
        } => {
            let explicit_slot = match slot.as_deref().map(parse_slot_flag).transpose() {
                Ok(s) => s,
                Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
            };
            if let (Some(pos_act), Some(flag_act)) = (action_id.as_deref(), command.as_deref()) {
                if pos_act != flag_act {
                    let err = CoreError::new(
                        ErrorCode::InvalidArgument,
                        format!("conflicting action_id '{pos_act}' and --command '{flag_act}'"),
                        "Pass either positional [ACTION_ID] or --command <ID>, not conflicting values",
                    );
                    return emit_error(&err, mode, empty_meta(started), quiet);
                }
            }
            let chosen_action = action_id.as_deref().or(command.as_deref());
            let kv_args = match parse_cli_kv_args(args) {
                Ok(m) => m,
                Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
            };

            if let Some(block_id) = block.as_deref() {
                let mut store = match LocalStore::open(data_dir) {
                    Ok(s) => s,
                    Err(err) => return emit_error(&err, mode, empty_meta(started), quiet),
                };
                match run_on_block(
                    &host,
                    &mut store,
                    plugin_id,
                    explicit_slot,
                    chosen_action,
                    block_id,
                    lang.as_deref(),
                    expected_heads,
                    &kv_args,
                    mode,
                    started,
                    quiet,
                ) {
                    Ok(()) => 0,
                    Err(err) => emit_error(&err, mode, store_meta(&store, started, None), quiet),
                }
            } else {
                match run_standalone_or_stdin(
                    &host,
                    data_dir,
                    plugin_id,
                    explicit_slot,
                    chosen_action,
                    *stdin,
                    lang.as_deref(),
                    &kv_args,
                    mode,
                    started,
                    quiet,
                ) {
                    Ok(()) => 0,
                    Err(boxed) => {
                        let (err, maybe_meta) = *boxed;
                        emit_error(
                            &err,
                            mode,
                            maybe_meta.unwrap_or_else(|| empty_meta(started)),
                            quiet,
                        )
                    }
                }
            }
        }
        ExtCommand::Config {
            plugin_id,
            set,
            set_secret,
            unset,
        } => match handle_ext_config(
            &host,
            data_dir,
            plugin_id,
            set,
            set_secret.as_deref(),
            unset,
            non_interactive,
            mode,
            started,
        ) {
            Ok(()) => 0,
            Err(err) => emit_error(&err, mode, empty_meta(started), quiet),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_ext_config(
    host: &WasmPluginHost,
    data_dir: &Path,
    plugin_id: &str,
    set: &[String],
    set_secret: Option<&str>,
    unset: &[String],
    non_interactive: bool,
    mode: OutputMode,
    started: Instant,
) -> Result<(), CoreError> {
    let (manifest, _plugin_dir) = host.find_plugin_manifest(plugin_id)?;

    let view = if set.is_empty() && set_secret.is_none() && unset.is_empty() {
        host.inspect_installed_plugin_options(manifest.id.as_str(), data_dir)?
    } else {
        let mut set_values = BTreeMap::new();
        for item in set {
            let (k, v) = mynote_store::parse_cli_option_set_arg(&manifest, item)?;
            set_values.insert(k, v);
        }

        for raw_unset in unset {
            let k = raw_unset.trim();
            if !manifest.options.iter().any(|o| o.key == k) {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("cannot unset unknown option '{k}' for plugin '{}'", manifest.id),
                    format!(
                        "Run 'mynote ext config {} --json' to inspect declared options",
                        manifest.id
                    ),
                ));
            }
        }

        let mut set_secrets = BTreeMap::new();
        if let Some(raw_sec_key) = set_secret {
            if raw_sec_key.contains('=') {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "invalid --set-secret '{raw_sec_key}': never pass secret values on the command line"
                    ),
                    "Pass only the option key ('--set-secret <key>') and enter via TTY or pipe on stdin",
                ));
            }
            let sec_key = raw_sec_key.trim();
            let Some(def) = manifest.options.iter().find(|o| o.key == sec_key) else {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("unknown option '{sec_key}' for plugin '{}'", manifest.id),
                    format!(
                        "Run 'mynote ext config {} --json' to inspect declared options",
                        manifest.id
                    ),
                ));
            };
            if def.kind != PluginOptionKind::Secret {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "option '{sec_key}' on plugin '{}' has kind = {:?}, not 'secret'",
                        manifest.id, def.kind
                    ),
                    format!(
                        "Use 'mynote ext config {} --set {sec_key}=<value>' for non-secret options",
                        manifest.id
                    ),
                ));
            }

            let secret_val = read_secret_from_tty_or_stdin(manifest.id.as_str(), sec_key, non_interactive)?;
            set_secrets.insert(sec_key.to_string(), secret_val);
        }

        host.update_installed_plugin_options(
            manifest.id.as_str(),
            data_dir,
            &set_values,
            &set_secrets,
            unset,
        )?
    };

    match mode {
        OutputMode::Json | OutputMode::Jsonl => emit_json(&view, empty_meta(started)),
        OutputMode::Human => {
            println!("plugin: {}", view.plugin_id);
            if view.schema.is_empty() {
                println!("  (no declared options)");
            } else {
                for opt in &view.schema {
                    if opt.kind == PluginOptionKind::Secret {
                        let status = if view.configured_secrets.contains(&opt.key) {
                            "[configured in OS credential store]"
                        } else {
                            "[unset]"
                        };
                        println!("  {:24}  secret   {}", opt.key, status);
                    } else {
                        let eff = view
                            .effective_values
                            .get(&opt.key)
                            .map(ToString::to_string)
                            .unwrap_or_else(|| "null".to_string());
                        let src = if view.values.contains_key(&opt.key) {
                            "persisted"
                        } else {
                            "default"
                        };
                        println!(
                            "  {:24}  {:7}  {} ({})",
                            opt.key,
                            format!("{:?}", opt.kind).to_ascii_lowercase(),
                            eff,
                            src
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn read_secret_from_tty_or_stdin(
    plugin_id: &str,
    option_key: &str,
    non_interactive: bool,
) -> Result<Zeroizing<String>, CoreError> {
    if io::stdin().is_terminal() {
        if non_interactive {
            return Err(CoreError::new(
                ErrorCode::InteractionRequired,
                format!("'--set-secret {option_key}' requires interactive TTY input or piped stdin"),
                "Omit --non-interactive in a TTY or pipe the secret via stdin",
            ));
        }
        let val = crate::runner::read_tty_secret(&format!(
            "Enter secret '{option_key}' for plugin '{plugin_id}': "
        ))?;
        if val.is_empty() {
            return Err(CoreError::new(
                ErrorCode::EmptyStdinRefused,
                format!("empty secret input refused for '{option_key}' on plugin '{plugin_id}'"),
                format!(
                    "Provide a non-empty secret or use 'mynote ext config {plugin_id} --unset {option_key}'"
                ),
            ));
        }
        return Ok(val);
    }

    let mut raw = Zeroizing::new(String::new());
    io::stdin().read_to_string(&mut raw).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("failed reading UTF-8 secret from stdin: {e}"),
            "Pipe valid UTF-8 secret text on stdin",
        )
    })?;
    if raw.ends_with("\r\n") {
        let next_len = raw.len() - 2;
        raw.truncate(next_len);
    } else if raw.ends_with('\n') {
        let next_len = raw.len() - 1;
        raw.truncate(next_len);
    }
    if raw.is_empty() {
        return Err(CoreError::new(
            ErrorCode::EmptyStdinRefused,
            format!("empty stdin refused for secret option '{option_key}' on plugin '{plugin_id}'"),
            format!(
                "Pipe a non-empty secret value or use 'mynote ext config {plugin_id} --unset {option_key}'"
            ),
        ));
    }
    Ok(raw)
}

#[allow(clippy::too_many_arguments)]
fn run_on_block(
    host: &WasmPluginHost,
    store: &mut LocalStore,
    plugin_id: &str,
    explicit_slot: Option<PluginSlot>,
    chosen_action: Option<&str>,
    block_id: &str,
    lang_override: Option<&str>,
    expected_heads: &[String],
    kv_args: &std::collections::BTreeMap<String, serde_json::Value>,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<(), CoreError> {
    let (manifest, plugin_dir) = host.find_plugin_manifest(plugin_id)?;
    let detail = store.get_block(block_id)?;
    if detail.is_locked {
        return Err(CoreError::new(
            ErrorCode::BlockLocked,
            format!("block '{block_id}' is locked (Tier 2 Vault); CLI plugins cannot access locked blocks"),
            "Unlock and run Tier 2-capable WASM plugins inside the dedicated mynote-desktop wasmi worker thread",
        ));
    }
    if !expected_heads.is_empty() {
        let exp_set: BTreeSet<&String> = expected_heads.iter().collect();
        let act_set: BTreeSet<&String> = detail.head_op_ids.iter().collect();
        if exp_set != act_set {
            return Err(CoreError::new(
                ErrorCode::HeadMismatch,
                format!("block {block_id} heads changed concurrently"),
                format!("Run 'mynote block get {block_id} --json' and retry with updated --expected-head"),
            )
            .with_details(serde_json::json!({
                "expected_heads": expected_heads,
                "actual_heads": detail.head_op_ids,
            })));
        }
    }

    let input_content = detail.content.as_deref().ok_or_else(|| {
        CoreError::new(
            ErrorCode::KeyMissing,
            format!("block '{block_id}' content is unavailable"),
            "Run 'mynote sync pull' or unlock keyring",
        )
    })?;
    let input_lang = lang_override.unwrap_or(&detail.lang);
    let (resolved_slot, resolved_action) =
        resolve_invocation_target(&manifest, explicit_slot, chosen_action)?;

    let mut enriched_args = kv_args.clone();
    if manifest.id.as_str() == "quick-excerpt" && !enriched_args.contains_key("_source_buffer") {
        if let Ok(bufs) = store.list_buffers() {
            if let Some(buf) = bufs.into_iter().find(|b| b.id == detail.buffer_id) {
                enriched_args.insert("_source_buffer".to_string(), serde_json::Value::String(buf.name));
            }
        }
    }

    let outcome = host.invoke_installed_plugin(
        &manifest,
        &plugin_dir,
        &crate::wasm_host::InstalledInvokeParams {
            slot: resolved_slot,
            action: &resolved_action,
            content: input_content,
            lang: input_lang,
            block_id: Some(&detail.id),
            buffer_id: Some(&detail.buffer_id),
            is_locked: false,
            requires_clip_read: false,
            requires_clip_write: false,
            event: None,
            caller_args: &enriched_args,
        },
    )?;

    if let mynote_core::plugin::PluginRuntime::Exec { ref scopes, .. } = manifest.runtime {
        crate::exec_host::enforce_exec_output_gates(&manifest.id, scopes, true, &outcome.result)?;
    }

    let forced_actor = manifest.actor_tag();
    let receipt: Option<WriteReceipt> = match &outcome.result {
        PluginResult::ReplaceContent {
            content: new_content,
            lang: new_lang,
        } => {
            let heads: Vec<String> = if !expected_heads.is_empty() {
                expected_heads.to_vec()
            } else if detail.has_conflict {
                return Err(CoreError::new(
                    ErrorCode::ConflictPresent,
                    format!(
                        "block '{block_id}' has {} concurrent versions; pass --expected-head explicitly to merge",
                        detail.versions.len()
                    ),
                    format!("Inspect with 'mynote block get {block_id} --json'"),
                ));
            } else {
                detail.head_op_ids.clone()
            };
            let lang_update = new_lang
                .as_ref()
                .filter(|l| !l.trim().is_empty() && l.as_str() != detail.lang)
                .cloned();

            let wr = apply_plugin_block_update(
                store,
                &detail.id,
                new_content,
                &heads,
                lang_update,
                &forced_actor,
                quiet,
            )?;
            Some(wr)
        }
        PluginResult::InsertBlock {
            buffer,
            after_block_id,
            lang: ins_lang,
            content: ins_content,
        } => {
            let target_buf = buffer.as_deref().unwrap_or(&detail.buffer_id);
            let same_buffer_as_source = match buffer.as_deref() {
                None => true,
                Some(sel) => store
                    .resolve_buffer_id(sel.trim())
                    .map(|id| id.to_string() == detail.buffer_id)
                    .unwrap_or(false),
            };
            let target_after = after_block_id
                .clone()
                .or_else(|| same_buffer_as_source.then(|| detail.id.clone()));
            let wr = apply_plugin_block_insert(
                store,
                target_buf,
                ins_content,
                ins_lang,
                target_after,
                &forced_actor,
                quiet,
            )?;
            Some(wr)
        }
        PluginResult::Noop
        | PluginResult::Toast { .. }
        | PluginResult::Gutter { .. }
        | PluginResult::View { .. } => None,
    };

    match mode {
        OutputMode::Json | OutputMode::Jsonl => {
            let mut payload = serde_json::json!({
                "plugin_id": manifest.id,
                "slot": resolved_slot,
                "action": resolved_action,
                "actor": forced_actor,
                "result": outcome.result,
                "receipt": receipt,
            });
            if let Some(pid) = outcome.exec_pid {
                payload["exec_pid"] = serde_json::json!(pid);
            }
            if let Some(reused) = outcome.reused_worker {
                payload["reused_worker"] = serde_json::json!(reused);
            }
            emit_json(payload, store_meta(store, started, None));
        }
        OutputMode::Human => render_human_plugin_output(&outcome.result, receipt.as_ref()),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_standalone_or_stdin(
    host: &WasmPluginHost,
    data_dir: &Path,
    plugin_id: &str,
    explicit_slot: Option<PluginSlot>,
    chosen_action: Option<&str>,
    read_stdin: bool,
    lang_override: Option<&str>,
    kv_args: &std::collections::BTreeMap<String, serde_json::Value>,
    mode: OutputMode,
    started: Instant,
    quiet: bool,
) -> Result<(), Box<(CoreError, Option<crate::output::CliMeta>)>> {
    let (manifest, plugin_dir) = host
        .find_plugin_manifest(plugin_id)
        .map_err(|e| Box::new((e, None)))?;
    let input_content = if read_stdin {
        let mut buf = String::new();
        io::stdin().read_to_string(&mut buf).map_err(|e| {
            Box::new((
                CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("failed to read UTF-8 input from stdin: {e}"),
                    "Pipe valid UTF-8 text into 'mynote ext run <id> --stdin'",
                ),
                None,
            ))
        })?;
        buf
    } else {
        String::new()
    };
    let input_lang = lang_override.unwrap_or("text");
    let (resolved_slot, resolved_action) = resolve_invocation_target(&manifest, explicit_slot, chosen_action)
        .map_err(|e| Box::new((e, None)))?;

    let outcome = host
        .invoke_installed_plugin(
            &manifest,
            &plugin_dir,
            &crate::wasm_host::InstalledInvokeParams {
                slot: resolved_slot,
                action: &resolved_action,
                content: &input_content,
                lang: input_lang,
                block_id: None,
                buffer_id: None,
                is_locked: false,
                requires_clip_read: false,
                requires_clip_write: false,
                event: None,
                caller_args: kv_args,
            },
        )
        .map_err(|e| Box::new((e, None)))?;

    if let mynote_core::plugin::PluginRuntime::Exec { ref scopes, .. } = manifest.runtime {
        crate::exec_host::enforce_exec_output_gates(&manifest.id, scopes, false, &outcome.result)
            .map_err(|e| Box::new((e, None)))?;
    }

    let forced_actor = manifest.actor_tag();
    if let PluginResult::InsertBlock {
        ref buffer,
        ref after_block_id,
        lang: ref ins_lang,
        content: ref ins_content,
    } = outcome.result
    {
        let mut store = LocalStore::open(data_dir).map_err(|e| Box::new((e, None)))?;
        let target_buf = buffer.as_deref().unwrap_or("scratch");
        let wr = apply_plugin_block_insert(
            &mut store,
            target_buf,
            ins_content,
            ins_lang,
            after_block_id.clone(),
            &forced_actor,
            quiet,
        )
        .map_err(|e| Box::new((e, Some(store_meta(&store, started, None)))))?;

        match mode {
            OutputMode::Json | OutputMode::Jsonl => {
                let mut payload = serde_json::json!({
                    "plugin_id": manifest.id,
                    "slot": resolved_slot,
                    "action": resolved_action,
                    "actor": forced_actor,
                    "result": outcome.result,
                    "receipt": wr,
                });
                if let Some(pid) = outcome.exec_pid {
                    payload["exec_pid"] = serde_json::json!(pid);
                }
                if let Some(reused) = outcome.reused_worker {
                    payload["reused_worker"] = serde_json::json!(reused);
                }
                emit_json(payload, store_meta(&store, started, None));
            }
            OutputMode::Human => render_human_plugin_output(&outcome.result, Some(&wr)),
        }
        return Ok(());
    }

    match mode {
        OutputMode::Json | OutputMode::Jsonl => {
            let mut payload = serde_json::json!({
                "plugin_id": manifest.id,
                "slot": resolved_slot,
                "action": resolved_action,
                "actor": forced_actor,
                "result": outcome.result,
                "receipt": serde_json::Value::Null,
            });
            if let Some(pid) = outcome.exec_pid {
                payload["exec_pid"] = serde_json::json!(pid);
            }
            if let Some(reused) = outcome.reused_worker {
                payload["reused_worker"] = serde_json::json!(reused);
            }
            emit_json(payload, empty_meta(started));
        }
        OutputMode::Human => render_human_plugin_output(&outcome.result, None),
    }
    Ok(())
}

pub(crate) fn apply_plugin_block_update(
    store: &mut LocalStore,
    block_id: &str,
    new_content: &str,
    expected_heads: &[String],
    lang_update: Option<String>,
    forced_actor: &str,
    quiet: bool,
) -> Result<WriteReceipt, CoreError> {
    if let Some(resp) = try_daemon_apply(
        store.data_dir(),
        ApplyMeta {
            actor: forced_actor.to_string(),
            idempotency_key: None,
            allow_empty: true,
            force: false,
        },
        ApplyRequest::UpdateBlock {
            id: block_id.to_string(),
            content: new_content.to_string(),
            expected_heads: expected_heads.to_vec(),
            lang: lang_update.clone(),
        },
        quiet,
    )? {
        if let Some(data) = resp.data {
            return serde_json::from_value(data).map_err(|e| {
                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode daemon receipt")
            });
        }
    }

    let receipt = store.update_block(block_id, new_content, expected_heads, false, forced_actor)?;
    if let Some(ref l) = lang_update {
        store.move_block(block_id, None, None, None, Some(l), forced_actor)?;
    }
    Ok(receipt)
}

fn apply_plugin_block_insert(
    store: &mut LocalStore,
    buffer: &str,
    content: &str,
    lang: &str,
    after_id: Option<String>,
    forced_actor: &str,
    quiet: bool,
) -> Result<WriteReceipt, CoreError> {
    if let Some(resp) = try_daemon_apply(
        store.data_dir(),
        ApplyMeta {
            actor: forced_actor.to_string(),
            idempotency_key: None,
            allow_empty: true,
            force: false,
        },
        ApplyRequest::AddBlock {
            buffer: buffer.to_string(),
            content: content.to_string(),
            lang: Some(lang.to_string()),
            after_id: after_id.clone(),
            create_named_buffer_if_missing: true,
        },
        quiet,
    )? {
        if let Some(data) = resp.data {
            return serde_json::from_value(data).map_err(|e| {
                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "decode daemon receipt")
            });
        }
    }

    let (resolved_buf_id, _) = store.resolve_or_create_plugin_buffer(buffer, forced_actor)?;
    store.add_block(
        &resolved_buf_id.to_string(),
        content,
        Some(lang),
        after_id.as_deref(),
        forced_actor,
        None,
    )
}

fn render_human_plugin_output(result: &PluginResult, receipt: Option<&WriteReceipt>) {
    match result {
        PluginResult::Noop => {}
        PluginResult::Toast { level, message } => {
            println!("[{level:?}] {message}");
        }
        PluginResult::ReplaceContent { content, .. } => {
            if let Some(r) = receipt {
                println!("updated block {} (op={})", r.block_id, r.op_id);
            } else {
                let mut out = io::stdout().lock();
                let _ = out.write_all(content.as_bytes());
                let _ = out.flush();
            }
        }
        PluginResult::InsertBlock { .. } => {
            if let Some(r) = receipt {
                println!(
                    "inserted block {} in buffer {} (op={})",
                    r.block_id, r.buffer_id, r.op_id
                );
            }
        }
        PluginResult::Gutter { annotations } => {
            for ann in annotations {
                println!("L{}: {}", ann.line, ann.text);
            }
        }
        PluginResult::View { title, view } => {
            println!("=== {title} ===");
            match view {
                DeclarativeView::Markdown { markdown } => println!("{markdown}"),
                DeclarativeView::Mermaid { source } => println!("{source}"),
                DeclarativeView::Code { code, .. } => println!("{code}"),
                DeclarativeView::Diff { before, after, .. } => {
                    println!("--- before\n{before}\n+++ after\n{after}");
                }
                DeclarativeView::Kv { items } => {
                    for item in items {
                        println!("{}: {}", item.key, item.value);
                    }
                }
                DeclarativeView::Table { columns, rows } => {
                    println!("{}", columns.join("\t"));
                    for row in rows {
                        println!("{}", row.join("\t"));
                    }
                }
            }
        }
    }
}

fn format_lang_list(langs: &[String]) -> String {
    if langs.is_empty() {
        "*".to_string()
    } else {
        langs.join(", ")
    }
}

fn official_plugin_zh_brief(plugin_id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match plugin_id {
        "calc" => Some((
            "反应式活算纸",
            "零导入 WASM 数学求值器，支持变量赋值、行尾计算胶囊与汇总表；兼容已解锁保险库块。",
            "云成本与汇率速算：在块内逐行定义变量，执行 eval-gutter 显示可复制行尾结果。",
        )),
        "json-inspect" => Some((
            "JSON 规范化与结构检视",
            "递归按字典序排列 JSON 键名、展开扁平化路径（a.b[0].c）或将 JSONL 渲染为表格；兼容已解锁保险库块。",
            "接口抓包与日志审阅：运行 inspect-kv 定位深层路径，或用 inspect-table 对齐 JSONL 日志。",
        )),
        "dev-toolkit" => Some((
            "研发排障与编解码工作台",
            "支持忽略键序的 JSON 语义 Diff、解析 JWT / 时间戳 / URL / CIDR / Cron，以及 Base64 与 URL 编解码；兼容已解锁保险库块。",
            "线上排障与配置比对：运行 inspect-tokens 换算 UTC 时间与子网范围，或用 === 分隔两段配置做 semantic-diff。",
        )),
        "agent-board" => Some((
            "跨端 Agent 协同看板",
            "基于端到端加密同步与 expected_heads 乐观锁的多机 Agent 任务认领、交棒与 Mermaid 状态图检视。",
            "多机开发接力：在 handoff 笔记本维护状态卡，运行 inspect-board 查看任务归属流转图。",
        )),
        "clip-inbox" => Some((
            "剪贴板灵感分拣收件箱",
            "在保持手机只读笔记权限的前提下，将带 @inbox 前缀的剪贴板文本去重归档至 inbox 笔记本。",
            "移动端随手记：手机复制 @inbox 开头的待办，桌面自动或经 triage-latest 沉淀为永久笔记块。",
        )),
        "dead-drop" => Some((
            "端到端单向盲投递信箱",
            "基于无笔记主密钥的 clip-write 单向令牌接收外部加密告警，按 60 秒窗口限流并去重归档至 drops。",
            "服务器单向回传：远端定时脚本持 clip-write 令牌推送备份结果，桌面自动归档且零笔记泄露风险。",
        )),
        "html-capsule" => Some((
            "离线单文件简报与加密密囊",
            "导出零外链自包含 HTML 简报，或封装为 60 万次 PBKDF2 + AES-256-GCM 浏览器离线自解密密囊。",
            "无账号安全外发：设置 passphrase 后执行 export-capsule，对方双击单文件 HTML 输入口令即可离线阅读。",
        )),
        "micro-handoff" => Some((
            "跨桌面瞬态微接力",
            "经 --ephemeral 纯内存 WebSocket 向当前在线桌面无痕投递 http(s):// 链接（零写库、零自动打开）。",
            "双桌面甩链接：把临时 PR 链接抛给另一台在线电脑，不污染永久笔记日志与云端剪贴板历史。",
        )),
        "oplog-timeline" => Some((
            "OpLog 变更时间线与换机交接",
            "只读扫描本地版本历史，按 5 分钟会话窗口折叠高频保存，生成跨设备近期改动摘要或复盘草稿。",
            "换电脑接续现场：运行 context-handoff 汇总最近 2 小时其他设备修改过的笔记本与块。",
        )),
        "piclist" => Some((
            "PicList 图床自动上传与文章转存",
            "专为 Markdown 块打造的 PicList HTTP 图床插件，支持零本地备份截图直传、外链图片转存与白名单代理预览。",
            "剪藏文章转存：运行 localize-images 将外链图片与 HTML <img> 自动转存至已配置的 PicList 图床。",
        )),
        "query-runner" => Some((
            "安全 HTTP 与只读 SQL 执行器",
            "在普通块内调试外部 HTTP 请求（默认开启内网 SSRF 与重定向拦截）或在隔离 :memory: 库验证只读 SQL。",
            "即时验证 SQL 与接口：在 sql 块建表灌数据后执行 inspect-sql 预览结果表，或用 run-http 复现请求。",
        )),
        "quick-excerpt" => Some((
            "选中内容一键加入默认笔记本",
            "将选区或当前普通块智能识别语言与去缩进后，追加至 default_buffer（默认 inbox），仅限 Tier-1。",
            "跨应用与编辑流摘录：触发 add-to-default-buffer 自动识别代码语言或格式化引用块并写入默认笔记本。",
        )),
        "bi-translate" => Some((
            "大模型双向翻译与词典",
            "基于通用 OpenAI 兼容端点（/chat/completions），提供双向自动语种切换、按段交错插译、单词词典模式、SSE 流式与语法精讲。",
            "双语笔记与查词：运行 interleave-translate 原地交错译文或词典释义，用 dict-lookup 查词，或用 explain-english 输出六维精讲。",
        )),
        _ => None,
    }
}

fn render_human_plugin_detail(detail: &crate::wasm_host::PluginDetailDto) {
    let s = &detail.summary;
    let t2 = if s.tier2_capable {
        "tier2 (Vault WASM Worker capable)"
    } else {
        "tier1-only (refused on locked Vault blocks)"
    };
    let slots: Vec<&str> = s.slots.iter().map(|sl| sl.as_str()).collect();
    if let Some((zh_name, zh_desc, zh_scenario)) = official_plugin_zh_brief(&s.id) {
        println!("{} · {} ({} v{})", s.name, zh_name, s.id, s.version);
        println!("  简介:        {zh_desc}");
        println!("  典型场景:    {zh_scenario}");
    } else {
        println!("{} ({} v{})", s.name, s.id, s.version);
    }
    if let Some(ref desc) = s.description {
        println!("  description: {desc}");
    }
    println!("  manifest:    {}", detail.manifest_path);
    println!("  runtime:     {} · {}", s.runtime, t2);
    if let Some(bytes) = s.wasm_size_bytes {
        println!("  wasm_size:   {bytes} B");
    }
    if !s.scopes.is_empty() {
        println!("  scopes:      {}", s.scopes.join(", "));
    }
    println!("  slots:       {}", slots.join(", "));

    if !s.contributes.transforms.is_empty() {
        println!(
            "\n  transforms (Format / Cmd+K / mynote ext run {} <id> --slot transform):",
            s.id
        );
        for tr in &s.contributes.transforms {
            println!(
                "    {:22}  [{}]  {}",
                tr.id,
                format_lang_list(&tr.languages),
                tr.title
            );
        }
    }
    if !s.contributes.commands.is_empty() {
        println!(
            "\n  commands (Cmd+K / Block menu / mynote ext run {} <id>):",
            s.id
        );
        for cmd in &s.contributes.commands {
            println!(
                "    {:22}  [{}]  {}",
                cmd.id,
                format_lang_list(&cmd.languages),
                cmd.title
            );
        }
    }
    if !s.contributes.inspectors.is_empty() {
        println!(
            "\n  inspectors (Cmd+K / Block menu / mynote ext run {} <id> --slot inspector):",
            s.id
        );
        for ins in &s.contributes.inspectors {
            println!(
                "    {:22}  [{}]  {}",
                ins.id,
                format_lang_list(&ins.languages),
                ins.title
            );
        }
    }
    if !s.contributes.reactors.is_empty() {
        println!("\n  reactors (automatic background event listener):");
        for rc in &s.contributes.reactors {
            let evs: Vec<&str> = rc.events.iter().map(|e| e.as_str()).collect();
            println!("    {:22}  events=[{}]", rc.id, evs.join(", "));
        }
    }

    println!("\n  options (mynote ext config {}):", s.id);
    if detail.options_view.schema.is_empty() {
        println!("    (no declared options)");
    } else {
        for opt in &detail.options_view.schema {
            if opt.kind == PluginOptionKind::Secret {
                let status = if detail.options_view.configured_secrets.contains(&opt.key) {
                    "[configured in OS credential store]"
                } else {
                    "[unset]"
                };
                println!("    {:22}  secret   {}", opt.key, status);
            } else {
                let eff = detail
                    .options_view
                    .effective_values
                    .get(&opt.key)
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "null".to_string());
                let src = if detail.options_view.values.contains_key(&opt.key) {
                    "persisted"
                } else {
                    "default"
                };
                println!(
                    "    {:22}  {:7}  {} ({})",
                    opt.key,
                    format!("{:?}", opt.kind).to_ascii_lowercase(),
                    eff,
                    src
                );
            }
            if let Some(ref d) = opt.description {
                println!("      {d}");
            }
        }
    }
}
