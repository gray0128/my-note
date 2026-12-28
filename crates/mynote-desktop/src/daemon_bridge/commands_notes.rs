//! Background handlers for workspace bootstrap, buffers, blocks, vault, and plugin execution.

use mynote_core::plugin::PluginResult;

use crate::platform_shell::{
    DaemonAutostartOutcome, ensure_existing_daemon_running, resolve_mynote_cli_binary,
};
use crate::protocol::{BlockDto, CreateBlockRequest, InvokeTier1PluginRequest, PatchBlockRequest};
use crate::tier2_plugin_host::Tier2PluginRequest;
use crate::transport::TransportError;

use super::messages::{BgCommand, BgEvent};
use super::quick_excerpt::execute_quick_excerpt;
use super::{BgCtx, connect_and_bootstrap, extract_upgrade_min, pick, send_transport_err};

pub(super) async fn handle_note_command(cmd: BgCommand, ctx: &mut BgCtx<'_>) -> Option<BgCommand> {
    let data_dir = ctx.data_dir;
    let client = ctx.client;
    let evt_tx = ctx.evt_tx;
    let tier2_worker = ctx.tier2_worker;
    let bg_self_tx = ctx.bg_self_tx;
    let ws_abort = &mut *ctx.ws_abort;
    let is_zh = ctx.is_zh;
    let loc = ctx.loc;
    match cmd {
        BgCommand::StartLocalWorkspace { conn_gen } => {
            let dir = data_dir.to_path_buf();
            let init_res = tokio::task::spawn_blocking(move || {
                let _ = std::fs::create_dir_all(&dir);
                let Some(cli_bin) = resolve_mynote_cli_binary() else {
                    return Err(
                        pick(is_zh, "未找到 mynote 可执行文件", "`mynote` executable not found").to_string(),
                    );
                };
                let status = std::process::Command::new(&cli_bin)
                    .arg("--data-dir")
                    .arg(&dir)
                    .args(["buf", "ls"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .map_err(|e| e.to_string())?;
                if !status.success() {
                    return Err(if is_zh {
                        format!("初始化本地笔记库失败（退出码 {:?}）", status.code())
                    } else {
                        format!(
                            "Failed initializing local workspace (exit code {:?})",
                            status.code()
                        )
                    });
                }
                match ensure_existing_daemon_running(&dir) {
                    DaemonAutostartOutcome::AlreadyRunning | DaemonAutostartOutcome::SpawnedAndReady => {
                        Ok(())
                    }
                    DaemonAutostartOutcome::SpawnFailed(e) => Err(e),
                    DaemonAutostartOutcome::DaemonBinaryNotFound => {
                        Err(
                            pick(is_zh, "未找到 mynote 可执行文件", "`mynote` executable not found")
                                .to_string(),
                        )
                    }
                    DaemonAutostartOutcome::FreshUninitialized => Err(pick(
                        is_zh,
                        "初始化后未检测到数据库文件",
                        "Workspace database file not found after initialization",
                    )
                    .to_string()),
                }
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            match init_res {
                Ok(()) => {
                    connect_and_bootstrap(conn_gen, false, data_dir, client, evt_tx, ws_abort, loc).await;
                }
                Err(message) => {
                    let _ = evt_tx.send(BgEvent::ConnectFailed { conn_gen, message });
                }
            }
        }
        BgCommand::ConnectAndBootstrap {
            conn_gen,
            try_autostart,
        } => {
            connect_and_bootstrap(conn_gen, try_autostart, data_dir, client, evt_tx, ws_abort, loc).await;
        }
        BgCommand::LoadBuffer {
            conn_gen,
            buffer_id,
            req_seq,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.list_blocks(&buffer_id).await {
                    Ok(blocks) => {
                        let _ = tx.send(BgEvent::BufferBlocksOk {
                            conn_gen,
                            buffer_id,
                            req_seq,
                            blocks,
                        });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "拉取笔记失败", "Failed loading blocks", e),
                }
            });
        }
        BgCommand::CreateBuffer { name } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.create_buffer(&name).await {
                    Ok(buffer) => {
                        let _ = tx.send(BgEvent::BufferCreated { buffer });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "创建笔记本失败", "Failed creating notebook", e),
                }
            });
        }
        BgCommand::PatchBuffer { buffer_id, request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.patch_buffer(&buffer_id, &request).await {
                    Ok(buffer) => {
                        let _ = tx.send(BgEvent::BufferUpdated { buffer });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "更新笔记本失败", "Failed updating notebook", e),
                }
            });
        }
        BgCommand::DeleteBuffer { buffer_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.delete_buffer(&buffer_id).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::BufferDeleted { buffer_id });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "删除笔记本失败", "Failed deleting notebook", e),
                }
            });
        }
        BgCommand::CreateBlock {
            buffer_id,
            lang,
            after_id,
            focus_after,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let mut req = CreateBlockRequest::tier1(buffer_id, lang, String::new());
                req.after_id = after_id;
                match c.create_block(&req).await {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockCreated { dto, focus_after });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "新建块失败", "Failed creating block", e),
                }
            });
        }
        BgCommand::CreateBlockWithContent {
            buffer_id,
            lang,
            content,
            after_id,
            focus_after,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let mut req = CreateBlockRequest::tier1(buffer_id, lang, content);
                req.after_id = after_id;
                match c.create_block(&req).await {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockCreated { dto, focus_after });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "新建块失败", "Failed creating block", e),
                }
            });
        }
        BgCommand::AppendTier1ToNamedBuffer {
            buffer_name,
            lang,
            content,
            switch_and_focus,
            notice,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let safe_buf = crate::prefs::DesktopPrefs::sanitize_default_buffer_name(&buffer_name);
                let req = CreateBlockRequest::tier1(safe_buf.clone(), lang.clone(), content.clone());
                let create_res = match c.create_block(&req).await {
                    Ok(dto) => Ok(dto),
                    Err(TransportError::Api { status: 404, .. }) => match c.create_buffer(&safe_buf).await {
                        Ok(new_buf) => {
                            let retry_req = CreateBlockRequest::tier1(new_buf.id.clone(), lang, content);
                            let _ = tx.send(BgEvent::BufferCreatedQuiet { buffer: new_buf });
                            c.create_block(&retry_req).await
                        }
                        Err(e) => Err(e),
                    },
                    Err(other) => Err(other),
                };
                match create_res {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockCreatedInBuffer {
                            dto,
                            switch_and_focus,
                        });
                        if let Some(msg) = notice {
                            let _ = tx.send(BgEvent::StatusNotice(msg));
                        }
                    }
                    Err(e) => send_transport_err(
                        &tx,
                        is_zh,
                        "速记写入默认笔记本失败",
                        "Failed appending to default notebook",
                        e,
                    ),
                }
            });
        }
        BgCommand::RunQuickExcerpt {
            raw_text,
            source_lang,
            source_buffer_name,
            fallback_default_buffer,
            from_background,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                execute_quick_excerpt(
                    &c,
                    &tx,
                    loc,
                    raw_text,
                    source_lang,
                    source_buffer_name,
                    fallback_default_buffer,
                    from_background,
                )
                .await;
            });
        }
        BgCommand::SearchBlocks {
            req_seq,
            query,
            limit,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                if let Ok(hits) = c.search_blocks(&query, None, limit).await {
                    let _ = tx.send(BgEvent::SearchBlocksOk { req_seq, hits });
                }
            });
        }
        BgCommand::CreateTier2Block { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.create_block(&request).await {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockCreated {
                            dto,
                            focus_after: true,
                        });
                    }
                    Err(e) => send_transport_err(
                        &tx,
                        is_zh,
                        "新建受保护块失败",
                        "Failed creating protected block",
                        e,
                    ),
                }
            });
        }
        BgCommand::SaveBlock(dispatch) => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let res = c
                    .patch_block(
                        &dispatch.block_id,
                        &PatchBlockRequest {
                            expected_heads: dispatch.expected_heads,
                            content: Some(dispatch.content),
                            op_id: None,
                            key_id: None,
                            mnb1_b64: None,
                            mnw1_b64: None,
                            public_hint: None,
                            lang: None,
                            actor: Some("human".to_string()),
                        },
                    )
                    .await;
                match res {
                    Ok(updated) => {
                        let _ = tx.send(BgEvent::SaveOk {
                            conn_gen: dispatch.generation,
                            request_id: dispatch.request_id,
                            updated,
                        });
                    }
                    Err(TransportError::HeadMismatch(_)) => {
                        let _ = tx.send(BgEvent::SaveHeadMismatch {
                            conn_gen: dispatch.generation,
                            request_id: dispatch.request_id,
                            block_id: dispatch.block_id,
                        });
                    }
                    Err(err) => {
                        if err.is_upgrade_required() {
                            let _ = tx.send(BgEvent::UpgradeRequired {
                                min_version: extract_upgrade_min(&err),
                            });
                        }
                        let _ = tx.send(BgEvent::SaveUnknownOutcome {
                            conn_gen: dispatch.generation,
                            request_id: dispatch.request_id,
                            block_id: dispatch.block_id,
                            message: err.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::SaveTier2Block {
            conn_gen,
            request_id,
            block_id,
            request,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.patch_block(&block_id, &request).await {
                    Ok(updated) => {
                        let _ = tx.send(BgEvent::SaveOk {
                            conn_gen,
                            request_id,
                            updated,
                        });
                    }
                    Err(TransportError::HeadMismatch(_)) => {
                        let _ = tx.send(BgEvent::SaveHeadMismatch {
                            conn_gen,
                            request_id,
                            block_id,
                        });
                    }
                    Err(err) => {
                        if err.is_upgrade_required() {
                            let _ = tx.send(BgEvent::UpgradeRequired {
                                min_version: extract_upgrade_min(&err),
                            });
                        }
                        let _ = tx.send(BgEvent::SaveUnknownOutcome {
                            conn_gen,
                            request_id,
                            block_id,
                            message: err.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::PatchBlockLang { block_id, lang } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.patch_block_lang(&block_id, &lang).await {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockUpdated { dto });
                    }
                    Err(e) => {
                        send_transport_err(&tx, is_zh, "切换块语言失败", "Failed changing block language", e)
                    }
                }
            });
        }
        BgCommand::MoveBlock {
            block_id,
            target_buffer_id,
            after_id,
            before_id,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c
                    .move_block(
                        &block_id,
                        target_buffer_id.as_deref(),
                        after_id.as_deref(),
                        before_id.as_deref(),
                    )
                    .await
                {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockMoved {
                            dto,
                            target_buffer_id,
                        });
                    }
                    Err(e) => {
                        if target_buffer_id.is_some() {
                            send_transport_err(
                                &tx,
                                is_zh,
                                "移动块到笔记本失败",
                                "Failed moving block to notebook",
                                e,
                            )
                        } else {
                            send_transport_err(&tx, is_zh, "调整块顺序失败", "Failed reordering block", e)
                        }
                    }
                }
            });
        }
        BgCommand::DeleteBlock {
            block_id,
            expected_heads,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.delete_block(&block_id, expected_heads).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::BlockDeleted { block_id });
                    }
                    Err(e) => {
                        send_transport_err(&tx, is_zh, "移入回收站失败", "Failed moving block to Trash", e)
                    }
                }
            });
        }
        BgCommand::LockBlock { block_id, request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.lock_block(&block_id, &request).await {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockUpdated { dto });
                    }
                    Err(e) => {
                        send_transport_err(&tx, is_zh, "加密锁定失败", "Failed locking block in Vault", e)
                    }
                }
            });
        }
        BgCommand::UnlockBlock { block_id, request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.unlock_block(&block_id, &request).await {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockUpdated { dto });
                    }
                    Err(e) => send_transport_err(
                        &tx,
                        is_zh,
                        "降级为标准块失败",
                        "Failed moving block out of Vault",
                        e,
                    ),
                }
            });
        }
        BgCommand::FlushSealedCommit {
            commit_id,
            block_id,
            request,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.patch_block(&block_id, &request).await {
                    Ok(updated) => {
                        let _ = tx.send(BgEvent::SealedCommitOk { commit_id, updated });
                    }
                    Err(err) => {
                        let _ = tx.send(BgEvent::SealedCommitFailed {
                            commit_id,
                            block_id,
                            message: err.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::PutVaultHeader { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.put_vault_header(&request).await {
                    Ok(header) => {
                        let _ = tx.send(BgEvent::VaultHeaderPutOk { header });
                    }
                    Err(err) => send_transport_err(
                        &tx,
                        is_zh,
                        "更新保险库密钥头失败",
                        "Failed updating Vault header",
                        err,
                    ),
                }
            });
        }
        BgCommand::RefreshBlockForMismatch {
            conn_gen,
            request_id,
            buffer_id,
            block_id,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                if let Ok(list) = c.list_blocks(&buffer_id).await
                    && let Some(latest) = list.into_iter().find(|b| b.id == block_id)
                {
                    let _ = tx.send(BgEvent::MismatchLatestBlock {
                        conn_gen,
                        request_id,
                        latest,
                    });
                }
            });
        }
        BgCommand::ResolveBlock {
            conn_gen,
            block_id,
            request,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.resolve_block(&block_id, &request).await {
                    Ok(resolved) => {
                        let _ = tx.send(BgEvent::ResolveOk { conn_gen, resolved });
                    }
                    Err(err) => {
                        send_transport_err(&tx, is_zh, "冲突解决失败", "Failed resolving conflict", err)
                    }
                }
            });
        }
        BgCommand::RunTier2Plugin {
            req_seq,
            vault_gen,
            block_id,
            plugin_id,
            slot,
            action,
            content,
            lang,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            let worker = tier2_worker.clone();
            tokio::spawn(async move {
                match c.fetch_plugin_wasm(&plugin_id).await {
                    Ok(wasm_bytes) => {
                        let mut req = Tier2PluginRequest::new(
                            vault_gen,
                            plugin_id.clone(),
                            slot,
                            action.clone(),
                            content.as_str().to_string(),
                            lang,
                        );
                        req.block_id = Some(block_id.clone());
                        let rx = worker.submit(wasm_bytes, req);
                        let joined = tokio::task::spawn_blocking(move || rx.recv()).await;
                        match joined {
                            Ok(Ok(Ok(outcome))) => {
                                let _ = tx.send(BgEvent::Tier2PluginDone { req_seq, outcome });
                            }
                            Ok(Ok(Err((err_gen, err)))) => {
                                let msg = err.message().to_string();
                                let needs_config = error_needs_plugin_config(&msg);
                                let _ = tx.send(BgEvent::Tier2PluginErr {
                                    req_seq,
                                    vault_gen: err_gen,
                                    block_id,
                                    plugin_id,
                                    slot,
                                    action,
                                    message: msg,
                                    needs_config,
                                });
                            }
                            _ => {
                                let _ = tx.send(BgEvent::Tier2PluginErr {
                                    req_seq,
                                    vault_gen,
                                    block_id,
                                    plugin_id,
                                    slot,
                                    action,
                                    message: pick(
                                        is_zh,
                                        "保险库插件工作线程异常中止",
                                        "Vault plugin worker thread exited unexpectedly",
                                    )
                                    .to_string(),
                                    needs_config: false,
                                });
                            }
                        }
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let needs_config = error_needs_plugin_config(&msg);
                        let _ = tx.send(BgEvent::Tier2PluginErr {
                            req_seq,
                            vault_gen,
                            block_id,
                            plugin_id,
                            slot,
                            action,
                            message: msg,
                            needs_config,
                        });
                    }
                }
            });
        }
        BgCommand::InvokeTier1Plugin {
            req_seq,
            plugin_id,
            block_id,
            slot,
            action,
            content,
            lang,
            expected_heads,
        } => {
            let _ = bg_self_tx.send(BgCommand::InvokeTier1PluginWithArgs {
                req_seq,
                plugin_id,
                block_id,
                slot,
                action,
                content,
                lang,
                expected_heads,
                args: Default::default(),
            });
        }
        BgCommand::InvokeTier1PluginWithArgs {
            req_seq,
            plugin_id,
            block_id,
            slot,
            action,
            content,
            lang,
            expected_heads,
            args,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let req = InvokeTier1PluginRequest {
                    slot: Some(slot),
                    action: Some(action.clone()),
                    block_id: block_id.clone(),
                    expected_heads,
                    args,
                    content,
                    lang,
                };
                match c.invoke_tier1_plugin(&plugin_id, &req).await {
                    Ok(raw) => {
                        if plugin_id == "piclist"
                            && let Ok(cfg) = c.get_piclist_config().await
                        {
                            let _ = tx.send(BgEvent::PiclistConfigOk { config: cfg });
                        }
                        let applied_server_block = raw
                            .get("block")
                            .filter(|v| !v.is_null())
                            .and_then(|v| serde_json::from_value::<BlockDto>(v.clone()).ok());
                        let server_applied = applied_server_block.is_some();
                        if let Some(dto) = applied_server_block {
                            let _ = tx.send(BgEvent::BlockUpdated { dto });
                        }
                        let result_val = raw.get("result").cloned().unwrap_or(raw);
                        match serde_json::from_value::<PluginResult>(result_val) {
                            Ok(result) => {
                                let _ = tx.send(BgEvent::Tier1PluginDone {
                                    req_seq,
                                    block_id,
                                    plugin_id,
                                    result,
                                    server_applied,
                                });
                            }
                            Err(parse_err) => {
                                let msg = if is_zh {
                                    format!("解析插件结果失败：{parse_err}")
                                } else {
                                    format!("Failed parsing plugin result: {parse_err}")
                                };
                                let _ = tx.send(BgEvent::Tier1PluginErr {
                                    req_seq,
                                    block_id,
                                    plugin_id,
                                    slot,
                                    action,
                                    message: msg,
                                    needs_config: false,
                                });
                            }
                        }
                    }
                    Err(e) => {
                        if e.is_upgrade_required() {
                            let _ = tx.send(BgEvent::UpgradeRequired {
                                min_version: extract_upgrade_min(&e),
                            });
                        }
                        let detail = match &e {
                            TransportError::Api { body, .. } => body.message.clone(),
                            _ => e.to_string(),
                        };
                        let needs_config = error_needs_plugin_config(&detail);
                        let _ = tx.send(BgEvent::Tier1PluginErr {
                            req_seq,
                            block_id,
                            plugin_id,
                            slot,
                            action,
                            message: detail,
                            needs_config,
                        });
                    }
                }
            });
        }
        other => return Some(other),
    }
    None
}

pub(crate) fn error_needs_plugin_config(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "api_key",
        "apikey",
        "passphrase",
        "endpoint",
        "401",
        "403",
        "config",
        "secret",
        "token",
        "missing",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}
