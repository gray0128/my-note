//! `mynote ext ls / run` CLI handler (`docs/interface-contracts.md` §2.3, `M5-P2`, D10).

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
            "Unlock and run Tier 2-capable WASM plugins inside the desktop UI isolated Web Worker",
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
            caller_args: kv_args,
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
