//! Background handlers for clipboard, history, trash, devices/space, plugin catalog, biometrics, and PicList.

use crate::protocol::{
    ClipDeleteScope, DevicesListResponse, PiclistUploadRequest, UpgradeCommitRequest, UpgradePrepareRequest,
};
use crate::transport::TransportError;
use crate::vault_biometric::BiometricAuthError;

use super::messages::{BgCommand, BgEvent};
use super::quick_excerpt::{prepare_piclist_bytes_upload, prepare_piclist_file_upload};
use super::{BgCtx, extract_upgrade_min, pick, send_transport_err};

pub(super) async fn handle_aux_command(cmd: BgCommand, ctx: &BgCtx<'_>) {
    let bio_dir = ctx.data_dir.to_path_buf();
    let client = ctx.client;
    let evt_tx = ctx.evt_tx;
    let biometric_backend = ctx.biometric_backend;
    let is_zh = ctx.is_zh;
    let loc = ctx.loc;
    match cmd {
        BgCommand::LoadClipboard {
            before_id,
            kind,
            query,
            append,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c
                    .list_clips(Some(50), before_id.as_deref(), kind.as_deref(), query.as_deref())
                    .await
                {
                    Ok(page) => {
                        let _ = tx.send(BgEvent::ClipboardPageOk { page, append });
                    }
                    Err(err) => {
                        send_transport_err(&tx, is_zh, "拉取剪贴板失败", "Failed loading clipboard", err)
                    }
                }
            });
        }
        BgCommand::LoadClipBlob { clip_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.get_clip_blob(&clip_id).await {
                    Ok((mime, bytes)) => {
                        let decoded = tokio::task::spawn_blocking(move || {
                            crate::workbench_panels::decode_safe_clip_image_bytes(&mime, &bytes)
                        })
                        .await
                        .ok()
                        .flatten();
                        if let Some((image, width, height)) = decoded {
                            let _ = tx.send(BgEvent::ClipBlobOk {
                                clip_id,
                                image,
                                width,
                                height,
                            });
                        } else {
                            let _ = tx.send(BgEvent::ClipBlobErr {
                                clip_id,
                                message: pick(
                                    is_zh,
                                    "原图解码失败或格式不受支持",
                                    "Original image decode failed or unsupported format",
                                )
                                .to_string(),
                            });
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(BgEvent::ClipBlobErr {
                            clip_id,
                            message: format!("{err}"),
                        });
                    }
                }
            });
        }
        BgCommand::ClipPromote { clip_id, buffer_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let req = crate::protocol::PromoteClipRequest {
                    buffer_id,
                    lang: None,
                };
                match c.promote_clip(&clip_id, &req).await {
                    Ok(res) => {
                        let _ = tx.send(BgEvent::BlockCreated {
                            dto: res.block,
                            focus_after: true,
                        });
                        let _ = tx.send(BgEvent::ClipboardMutated {
                            notice: crate::i18n::t(loc).bridge_clip_promoted.to_string(),
                        });
                    }
                    Err(e) => {
                        send_transport_err(&tx, is_zh, "保存剪贴板失败", "Failed promoting clipboard item", e)
                    }
                }
            });
        }
        BgCommand::ClipApply { clip_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.apply_clip(&clip_id).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::ClipboardMutated {
                            notice: crate::i18n::t(loc).bridge_clip_applied.to_string(),
                        });
                    }
                    Err(e) => {
                        send_transport_err(&tx, is_zh, "应用剪贴板失败", "Failed applying clipboard item", e)
                    }
                }
            });
        }
        BgCommand::ClipSaveAs {
            clip_id,
            dest,
            is_image,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let res = match c.get_clip_blob(&clip_id).await {
                    Ok((mime, bytes)) => {
                        let d = dest.clone();
                        tokio::task::spawn_blocking(move || {
                            crate::workbench_panels::write_clip_export_file(&d, is_image, &mime, &bytes)
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    }
                    Err(e) => Err(e.to_string()),
                };
                match res {
                    Ok(()) => {
                        let _ = tx.send(BgEvent::ClipSaved {
                            path: dest.display().to_string(),
                        });
                    }
                    Err(message) => {
                        let _ = tx.send(BgEvent::ClipSaveErr { message });
                    }
                }
            });
        }
        BgCommand::ClipDelete { clip_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.delete_clip(&clip_id).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::ClipboardMutated {
                            notice: crate::i18n::t(loc).bridge_clip_deleted.to_string(),
                        });
                    }
                    Err(e) => {
                        send_transport_err(&tx, is_zh, "删除剪贴板失败", "Failed deleting clipboard item", e)
                    }
                }
            });
        }
        BgCommand::ClipUndo => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.undo_clip().await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::ClipboardMutated {
                            notice: crate::i18n::t(loc).bridge_clip_undone.to_string(),
                        });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "撤销失败", "Failed undoing clipboard", e),
                }
            });
        }
        BgCommand::ClipPatchWatch { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.patch_clip_watch(&request).await {
                    Ok(watch) => {
                        let _ = tx.send(BgEvent::ClipboardWatchUpdated { watch });
                    }
                    Err(e) => {
                        send_transport_err(&tx, is_zh, "切换监听开关失败", "Failed updating auto-watch", e)
                    }
                }
            });
        }
        BgCommand::ClipPrune { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.prune_clips(&request).await {
                    Ok(resp) => {
                        if resp.dry_run {
                            let _ = tx.send(BgEvent::ClipPrunePreviewOk { resp });
                        } else {
                            let _ = tx.send(BgEvent::ClipCleanupDone {
                                deleted_count: resp.deleted_count,
                                freed_bytes: resp.freed_bytes,
                                cloud_quota: resp.cloud_quota,
                                cleared_local: false,
                            });
                        }
                    }
                    Err(e) => {
                        if e.is_upgrade_required() {
                            let _ = tx.send(BgEvent::UpgradeRequired {
                                min_version: extract_upgrade_min(&e),
                            });
                        }
                        let _ = tx.send(BgEvent::ClipCleanupErr {
                            message: if is_zh {
                                format!("剪贴板清理失败：{e}")
                            } else {
                                format!("Clipboard cleanup failed: {e}")
                            },
                        });
                    }
                }
            });
        }
        BgCommand::ClipClear { scope } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.clear_clips(scope.as_str()).await {
                    Ok(res) => {
                        let _ = tx.send(BgEvent::ClipCleanupDone {
                            deleted_count: res.deleted_count,
                            freed_bytes: res.freed_bytes,
                            cloud_quota: res.cloud_quota,
                            cleared_local: scope != ClipDeleteScope::Cloud,
                        });
                    }
                    Err(e) => {
                        if e.is_upgrade_required() {
                            let _ = tx.send(BgEvent::UpgradeRequired {
                                min_version: extract_upgrade_min(&e),
                            });
                        }
                        let _ = tx.send(BgEvent::ClipCleanupErr {
                            message: if is_zh {
                                format!("清空剪贴板失败：{e}")
                            } else {
                                format!("Failed clearing clipboard: {e}")
                            },
                        });
                    }
                }
            });
        }
        BgCommand::LoadBlockHistory { block_id, is_locked } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.block_history(&block_id, Some(50)).await {
                    Ok(entries) => {
                        let _ = tx.send(BgEvent::BlockHistoryOk {
                            block_id,
                            is_locked,
                            entries,
                        });
                    }
                    Err(err) => {
                        send_transport_err(&tx, is_zh, "拉取块历史失败", "Failed loading block history", err)
                    }
                }
            });
        }
        BgCommand::LoadBlockHistoryOp {
            block_id,
            op_id,
            is_locked,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.block_history_op(&block_id, &op_id).await {
                    Ok(content) => {
                        let _ = tx.send(BgEvent::BlockHistoryOpOk { content, is_locked });
                    }
                    Err(e) => send_transport_err(
                        &tx,
                        is_zh,
                        "加载历史版本失败",
                        "Failed loading historical version",
                        e,
                    ),
                }
            });
        }
        BgCommand::RevertBlock { block_id, request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.revert_block(&block_id, &request).await {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockReverted { dto });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "回退版本失败", "Failed reverting block", e),
                }
            });
        }
        BgCommand::LoadTrash => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.list_trash().await {
                    Ok(items) => {
                        let _ = tx.send(BgEvent::TrashListOk { items });
                    }
                    Err(err) => send_transport_err(&tx, is_zh, "拉取回收站失败", "Failed loading Trash", err),
                }
            });
        }
        BgCommand::TrashRestoreTier1 { block_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.restore_trash_tier1(&block_id).await {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockCreated {
                            dto,
                            focus_after: true,
                        });
                        let _ = tx.send(BgEvent::TrashMutated {
                            notice: crate::i18n::t(loc).bridge_trash_restored.to_string(),
                        });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "恢复失败", "Failed restoring block", e),
                }
            });
        }
        BgCommand::TrashPrepare {
            request,
            target_block_ids,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.prepare_trash_action(&request).await {
                    Ok(resp) => {
                        let _ = tx.send(BgEvent::TrashPrepared {
                            resp,
                            target_block_ids,
                        });
                    }
                    Err(e) => {
                        send_transport_err(&tx, is_zh, "准备清理确认失败", "Failed preparing erasure", e)
                    }
                }
            });
        }
        BgCommand::TrashCommit { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.commit_trash_action(&request).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::TrashMutated {
                            notice: crate::i18n::t(loc).bridge_trash_confirmed.to_string(),
                        });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "确认清理失败", "Failed confirming erasure", e),
                }
            });
        }
        BgCommand::LoadDevices => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.list_devices().await {
                    Ok(raw) => {
                        let resp =
                            serde_json::from_value::<DevicesListResponse>(raw.clone()).unwrap_or_default();
                        let _ = tx.send(BgEvent::DevicesListOk { resp, raw });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "拉取设备列表失败", "Failed loading devices", e),
                }
            });
        }
        BgCommand::SyncNow => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.sync_now().await {
                    Ok(resp) => {
                        let _ = tx.send(BgEvent::SyncNowOk { resp });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "立即同步失败", "Sync failed", e),
                }
            });
        }
        BgCommand::LoadUpgradeStatus => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                if let Ok(status) = c.get_upgrade_status().await {
                    let _ = tx.send(BgEvent::UpgradeStatusOk { status });
                }
            });
        }
        BgCommand::UpgradePrepare { target_version } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.prepare_upgrade(&UpgradePrepareRequest { target_version }).await {
                    Ok(resp) => {
                        let _ = tx.send(BgEvent::UpgradePrepared { resp });
                    }
                    Err(e) => {
                        let msg = if is_zh {
                            format!("无法启动更新：{e}")
                        } else {
                            format!("Cannot start upgrade: {e}")
                        };
                        let _ = tx.send(BgEvent::UpgradeFailed { message: msg });
                    }
                }
            });
        }
        BgCommand::UpgradeCommit { confirm_nonce } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.commit_upgrade(&UpgradeCommitRequest { confirm_nonce }).await {
                    Ok(job) => {
                        let _ = tx.send(BgEvent::UpgradeCommitted { job });
                    }
                    Err(e) => {
                        let msg = if is_zh {
                            format!("更新启动失败：{e}")
                        } else {
                            format!("Failed starting upgrade: {e}")
                        };
                        let _ = tx.send(BgEvent::UpgradeFailed { message: msg });
                    }
                }
            });
        }
        BgCommand::SpaceCreate { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.space_create(&request).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::DeviceMutated {
                            notice: crate::i18n::t(loc).bridge_space_created.to_string(),
                        });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "创建空间失败", "Failed creating space", e),
                }
            });
        }
        BgCommand::SpaceClaim { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.space_claim(&request).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::DeviceMutated {
                            notice: crate::i18n::t(loc).bridge_space_joined.to_string(),
                        });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "配对空间失败", "Failed pairing device", e),
                }
            });
        }
        BgCommand::SpaceRecover { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.space_recover(&request).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::DeviceMutated {
                            notice: crate::i18n::t(loc).bridge_space_recovered.to_string(),
                        });
                    }
                    Err(e) => send_transport_err(&tx, is_zh, "恢复空间失败", "Failed recovering space", e),
                }
            });
        }
        BgCommand::DevicePrepare { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let action = request.action.clone();
                match c.prepare_device_action(&request).await {
                    Ok(resp) => {
                        let _ = tx.send(BgEvent::DevicePrepared { action, resp });
                    }
                    Err(e) => send_transport_err(
                        &tx,
                        is_zh,
                        "准备设备操作失败",
                        "Failed preparing device action",
                        e,
                    ),
                }
            });
        }
        BgCommand::DeviceCommit { request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.commit_device_action(&request).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::DeviceMutated {
                            notice: crate::i18n::t(loc).bridge_device_mutated.to_string(),
                        });
                    }
                    Err(e) => send_transport_err(
                        &tx,
                        is_zh,
                        "提交设备操作失败",
                        "Failed committing device action",
                        e,
                    ),
                }
            });
        }
        BgCommand::LoadPluginCatalog => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.list_plugins().await {
                    Ok(report) => {
                        let _ = tx.send(BgEvent::PluginCatalogOk { report });
                    }
                    Err(e) => {
                        send_transport_err(&tx, is_zh, "加载插件目录失败", "Failed loading plugin catalog", e)
                    }
                }
            });
        }
        BgCommand::LoadPluginOptions { plugin_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.get_plugin_options(&plugin_id).await {
                    Ok(raw) => {
                        let _ = tx.send(BgEvent::PluginOptionsOk { plugin_id, raw });
                    }
                    Err(e) => send_transport_err(
                        &tx,
                        is_zh,
                        "加载插件设置失败",
                        "Failed loading plugin settings",
                        e,
                    ),
                }
            });
        }
        BgCommand::SavePluginOptions { plugin_id, request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.put_plugin_options(&plugin_id, &request).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::PluginMutated {
                            notice: crate::i18n::t(loc).bridge_plugins_saved.to_string(),
                            reload_catalog: true,
                        });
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
                        let _ = tx.send(BgEvent::PluginOptionsSaveErr {
                            plugin_id,
                            message: detail,
                        });
                    }
                }
            });
        }
        BgCommand::LoadBlockedOps => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                if let Ok(ops) = c.list_blocked_ops().await {
                    let _ = tx.send(BgEvent::BlockedOpsOk { ops });
                }
            });
        }
        BgCommand::RekeyBlockedOp { op_id, request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.rekey_blocked_op(&op_id, &request).await {
                    Ok(dto) => {
                        let _ = tx.send(BgEvent::BlockUpdated { dto });
                    }
                    Err(e) => send_transport_err(
                        &tx,
                        is_zh,
                        "重新加密迁移失败",
                        "Failed re-encrypting blocked update",
                        e,
                    ),
                }
            });
        }
        BgCommand::BiometricProbe => {
            let backend = biometric_backend.clone();
            let dir = bio_dir.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let res = tokio::task::spawn_blocking(move || {
                    let availability = backend.availability();
                    let enrolled = availability.available && backend.is_enrolled(&dir);
                    (availability, enrolled)
                })
                .await;
                if let Ok((availability, enrolled)) = res {
                    let _ = tx.send(BgEvent::BiometricStatus {
                        availability,
                        enrolled,
                    });
                }
            });
        }
        BgCommand::BiometricUnlock { auth_req_id, reason } => {
            let backend = biometric_backend.clone();
            let dir = bio_dir.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let result =
                    tokio::task::spawn_blocking(move || backend.authenticate_and_load(&dir, &reason))
                        .await
                        .unwrap_or_else(|e| {
                            Err(BiometricAuthError::AuthFailed(format!(
                                "Biometric unlock worker aborted: {e}"
                            )))
                        });
                let _ = tx.send(BgEvent::BiometricUnlockResult { auth_req_id, result });
            });
        }
        BgCommand::BiometricEnroll { record } => {
            let backend = biometric_backend.clone();
            let dir = bio_dir.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let result = tokio::task::spawn_blocking(move || backend.enroll(&dir, &record))
                    .await
                    .unwrap_or_else(|e| {
                        Err(BiometricAuthError::KeychainAccessDenied(format!(
                            "Keychain enroll task aborted: {e}"
                        )))
                    });
                let _ = tx.send(BgEvent::BiometricEnrollResult { result });
            });
        }
        BgCommand::BiometricUnenroll => {
            let backend = biometric_backend.clone();
            let dir = bio_dir.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let result = tokio::task::spawn_blocking(move || backend.unenroll(&dir))
                    .await
                    .unwrap_or_else(|e| {
                        Err(BiometricAuthError::KeychainAccessDenied(format!(
                            "Keychain remove task aborted: {e}"
                        )))
                    });
                let _ = tx.send(BgEvent::BiometricUnenrollResult { result });
            });
        }
        BgCommand::LoadPiclistConfig => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                if let Ok(config) = c.get_piclist_config().await {
                    let _ = tx.send(BgEvent::PiclistConfigOk { config });
                }
            });
        }
        BgCommand::UploadClipboardImageToPiclist {
            block_id,
            lang,
            placeholder,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let req = PiclistUploadRequest {
                    block_id: Some(block_id.clone()),
                    lang: Some(lang),
                    from_system_clipboard: true,
                    ..Default::default()
                };
                let result = c.upload_piclist_image(&req).await.map_err(|e| e.to_string());
                let _ = tx.send(BgEvent::PiclistUploadFinished {
                    block_id,
                    placeholder,
                    result,
                });
            });
        }
        BgCommand::UploadImageBytesToPiclist {
            block_id,
            lang,
            placeholder,
            filename,
            mime,
            bytes,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let prepared = prepare_piclist_bytes_upload(&block_id, &lang, filename, Some(&mime), bytes);
                let result = match prepared {
                    Ok(req) => c.upload_piclist_image(&req).await.map_err(|e| e.to_string()),
                    Err(msg) => Err(msg),
                };
                let _ = tx.send(BgEvent::PiclistUploadFinished {
                    block_id,
                    placeholder,
                    result,
                });
            });
        }
        BgCommand::UploadImageFileToPiclist {
            block_id,
            lang,
            placeholder,
            path,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                let blk = block_id.clone();
                let lng = lang.clone();
                let prepared =
                    tokio::task::spawn_blocking(move || prepare_piclist_file_upload(&blk, &lng, &path))
                        .await
                        .unwrap_or_else(|e| Err(format!("Failed reading dropped/pasted image file: {e}")));
                let result = match prepared {
                    Ok(req) => c.upload_piclist_image(&req).await.map_err(|e| e.to_string()),
                    Err(msg) => Err(msg),
                };
                let _ = tx.send(BgEvent::PiclistUploadFinished {
                    block_id,
                    placeholder,
                    result,
                });
            });
        }
        BgCommand::FetchPiclistImage { url } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.get_piclist_proxied_image(&url).await {
                    Ok((mime, bytes)) => {
                        let decoded = tokio::task::spawn_blocking(move || {
                            crate::workbench_panels::decode_safe_clip_image_bytes(&mime, &bytes)
                        })
                        .await
                        .ok()
                        .flatten();
                        if let Some((image, width, height)) = decoded {
                            let _ = tx.send(BgEvent::PiclistImageLoaded {
                                url,
                                image,
                                width,
                                height,
                            });
                        } else {
                            let _ = tx.send(BgEvent::PiclistImageFailed {
                                url,
                                message: if is_zh {
                                    "位图解码校验未通过".to_string()
                                } else {
                                    "Bitmap decode check failed".to_string()
                                },
                            });
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(BgEvent::PiclistImageFailed {
                            url,
                            message: err.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::LoadShares => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.list_shares().await {
                    Ok((snapshot, sync_enabled)) => {
                        let _ = tx.send(BgEvent::SharesLoaded {
                            snapshot,
                            sync_enabled,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::RefreshShares => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.list_shares_with_sync(true).await {
                    Ok((snapshot, sync_enabled)) => {
                        let _ = tx.send(BgEvent::SharesLoaded {
                            snapshot,
                            sync_enabled,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::CreateShareSealed {
            request,
            fragment_key_b64u,
            is_tier2,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.create_share_sealed(&request).await {
                    Ok(receipt) => {
                        let _ = tx.send(BgEvent::ShareCreated {
                            receipt,
                            fragment_key_b64u,
                            is_tier2,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::FetchShareSyncContext { share_id, password } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.get_share_sync_context(&share_id).await {
                    Ok(context) => {
                        let _ = tx.send(BgEvent::ShareSyncContextLoaded { context, password });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::SyncShareSealed { share_id, request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.sync_share_sealed(&share_id, &request).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: pick(
                                is_zh,
                                "已同步最新内容到原分享链接",
                                "Synced latest content to share link",
                            )
                            .to_string(),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::SyncShareDaemon { share_id, password } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c
                    .sync_share_daemon(&share_id, password.as_deref().map(String::as_str))
                    .await
                {
                    Ok(val) => {
                        let rev = val
                            .get("share")
                            .and_then(|s| s.get("revision"))
                            .and_then(|r| r.as_u64())
                            .unwrap_or(1);
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: if is_zh {
                                format!("已同步最新内容到原分享链接（v{rev}）")
                            } else {
                                format!("Synced latest content to share link (v{rev})")
                            },
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::CopyActiveShareUrl { share_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.get_share_sync_context(&share_id).await {
                    Ok(ctx) => {
                        let full = mynote_core::share::format_share_url(
                            &ctx.share.public_url,
                            ctx.master_key_b64u.as_deref(),
                        );
                        let _ = tx.send(BgEvent::ShareActiveUrlReady { full_url: full });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::RevokeShare { share_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.revoke_share(&share_id).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: pick(
                                is_zh,
                                "已取消分享并销毁远端文件",
                                "Share revoked and remote file destroyed",
                            )
                            .to_string(),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::DestroyAllShares => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.destroy_all_shares().await {
                    Ok(r) if r.ok => {
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: if is_zh {
                                format!(
                                    "已销毁全部 {} 个远端分享文件（本地撤销 {} 条）",
                                    r.destroyed_count, r.local_revoked
                                )
                            } else {
                                format!(
                                    "Destroyed {} remote share files ({} local records revoked)",
                                    r.destroyed_count, r.local_revoked
                                )
                            },
                        });
                    }
                    Ok(r) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: if is_zh {
                                format!("部分目标销毁失败（已销毁 {} 个），请重试", r.destroyed_count)
                            } else {
                                format!(
                                    "Some targets failed during destroy-all ({} destroyed)",
                                    r.destroyed_count
                                )
                            },
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::DeleteShareRecord {
            share_id,
            force_abandon,
        } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.delete_share_record(&share_id, force_abandon).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: pick(is_zh, "已清理本地记录", "Share record removed").to_string(),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::SweepShares => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.sweep_shares().await {
                    Ok(r) => {
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: if is_zh {
                                format!("已清理 {} 条过期分享（{} 条失败）", r.swept, r.failed)
                            } else {
                                format!("Swept {} expired shares ({} failed)", r.swept, r.failed)
                            },
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::SaveShareTarget { profile_id, request } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.upsert_share_target(&profile_id, &request).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: pick(
                                is_zh,
                                "Cloudflare 分享目标已保存并设为默认",
                                "Cloudflare Share target saved as default",
                            )
                            .to_string(),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::DeleteShareTarget { profile_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.delete_share_target(&profile_id).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: pick(
                                is_zh,
                                "已移除 Cloudflare 分享目标",
                                "Cloudflare Share target removed",
                            )
                            .to_string(),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::TestShareTarget { profile_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.test_share_target(&profile_id).await {
                    Ok(v) => {
                        let backends = v
                            .get("available_backends")
                            .and_then(|a| a.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_default();
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: if is_zh {
                                format!("连接成功，可用存储后端：{backends}")
                            } else {
                                format!("Connected — available storage backends: {backends}")
                            },
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::ExportShareTargetCode { profile_id } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.export_share_target_code(&profile_id).await {
                    Ok(v) => {
                        if let Some(code) = v.get("setup_code").and_then(|x| x.as_str()) {
                            let _ = tx.send(BgEvent::ShareSetupCodeReady {
                                code: zeroize::Zeroizing::new(code.to_string()),
                            });
                        } else {
                            let _ = tx.send(BgEvent::ShareActionErr {
                                message: "missing setup_code in response".to_string(),
                            });
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        BgCommand::ImportShareTargetCode { setup_code } => {
            let c = client.clone();
            let tx = evt_tx.clone();
            tokio::spawn(async move {
                match c.import_share_target_code(setup_code.as_str()).await {
                    Ok(_) => {
                        let _ = tx.send(BgEvent::ShareStatusMsg {
                            message: pick(
                                is_zh,
                                "已通过配置码导入 Cloudflare 分享目标",
                                "Imported Cloudflare Share target from setup code",
                            )
                            .to_string(),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::ShareActionErr {
                            message: e.to_string(),
                        });
                    }
                }
            });
        }
        _ => unreachable!("note/shutdown commands handled before handle_aux_command"),
    }
}
