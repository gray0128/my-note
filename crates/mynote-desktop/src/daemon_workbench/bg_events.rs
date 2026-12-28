use super::*;

impl DaemonWorkbenchView {
    pub(super) fn handle_bg_event(&mut self, evt: BgEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(evt) = self.handle_share_bg_event(evt, cx) else {
            return;
        };
        match evt {
            BgEvent::BootstrapOk { conn_gen, port, resp } => {
                let vh = resp.vault_header.clone();
                let rpk = resp.recovery_pk_b64.clone();
                let daemon_ver = resp.daemon_version.clone();
                self.conn.blocked_ops = resp.blocked_tier2_ops.clone();
                if let Ok(effects) = self.sync.apply_bootstrap(conn_gen, resp) {
                    self.vault.update_bootstrap_vault_meta(vh, rpk.as_deref());
                    self.conn.connected_port = Some(port);
                    self.conn.offline_guidance = None;
                    self.conn.fresh_onboarding = false;
                    self.drawers.devices_panel.daemon_version = daemon_ver;
                    self.drawers.devices_panel.upgrade_gate = self.sync.upgrade_gate().clone();
                    self.drawers.devices_panel.upgrade_reconnecting = false;
                    self.conn.last_upgrade_reconnect_at = None;
                    self.refresh_pending_offline_grace(true);
                    self.conn.status_note = SharedString::new_static("");
                    if !self.vault.is_locked() {
                        self.decrypt_all_loaded_locked_blocks(window, cx);
                    }
                    self.flush_pending_sealed_commits();
                    self.apply_sync_effects(effects, window, cx);
                    self.bridge.send(BgCommand::LoadPiclistConfig);
                    self.bridge.send(BgCommand::LoadShares);
                    if self.drawers.plugin_manager.catalog.is_empty() {
                        self.bridge.send(BgCommand::LoadPluginCatalog);
                    }
                    let gate = self.sync.upgrade_gate();
                    if gate.update_available
                        || gate.upgrade_required
                        || self.drawers.devices_panel.has_active_upgrade_job()
                    {
                        self.bridge.send(BgCommand::LoadUpgradeStatus);
                    }
                }
            }
            BgEvent::ConnectFailed { conn_gen, message } => {
                if conn_gen == self.sync.generation() {
                    self.sync.on_daemon_disconnected();
                    self.conn.connected_port = None;
                    self.conn.fresh_onboarding = false;
                    self.refresh_pending_offline_grace(true);
                    if self.drawers.devices_panel.upgrade_busy
                        || self.drawers.devices_panel.has_active_upgrade_job()
                    {
                        self.drawers.devices_panel.upgrade_reconnecting = true;
                        self.conn.last_upgrade_reconnect_at = Some(Instant::now());
                        self.conn.status_note =
                            SharedString::from(t(self.prefs.locale).sync_upgrade_reconnecting);
                    } else {
                        self.conn.offline_guidance = Some(SharedString::from(message));
                        self.conn.status_note = SharedString::from(t(self.prefs.locale).sync_offline);
                    }
                }
            }
            BgEvent::FreshOnboarding { conn_gen } => {
                if conn_gen == self.sync.generation() {
                    self.sync.on_daemon_disconnected();
                    self.conn.connected_port = None;
                    self.conn.fresh_onboarding = true;
                    self.conn.offline_guidance = None;
                    self.conn.status_note = SharedString::from(t(self.prefs.locale).onboard_title);
                }
            }
            BgEvent::UpgradeRequired { min_version } => {
                self.sync.mark_upgrade_required(min_version);
                self.drawers.devices_panel.upgrade_gate = self.sync.upgrade_gate().clone();
                self.conn.status_note = SharedString::from(t(self.prefs.locale).sync_upgrade_required);
                self.bridge.send(BgCommand::LoadUpgradeStatus);
            }
            BgEvent::BufferBlocksOk {
                conn_gen,
                buffer_id,
                req_seq,
                blocks,
            } => {
                if let Ok(effects) = self
                    .sync
                    .apply_buffer_blocks(conn_gen, &buffer_id, req_seq, blocks)
                {
                    self.measure.measured_card_heights.borrow_mut().clear();
                    self.measure.pending_measured_updates.borrow_mut().clear();
                    if self.blocks.pending_scroll_reset_buffer_id.as_deref() == Some(buffer_id.as_str()) {
                        self.blocks.pending_scroll_reset_buffer_id = None;
                        self.blocks.scroll_handle.set_offset(point(px(0.0), px(0.0)));
                        if !self.sync.ordered_blocks().is_empty() {
                            self.blocks.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                        }
                    }
                    if !self.vault.is_locked() {
                        self.decrypt_all_loaded_locked_blocks(window, cx);
                    }
                    self.apply_sync_effects(effects, window, cx);
                    if let Some(jump_bid) = self.overlays.pending_jump_after_buffer_load.take() {
                        self.blocks.pending_scroll_reset_buffer_id = None;
                        self.blocks.pending_focus_block_id = Some(jump_bid);
                    }
                }
            }
            BgEvent::BufferCreatedQuiet { buffer } => {
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![buffer],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::BlockCreatedInBuffer {
                dto,
                switch_and_focus,
            } => {
                let bid = dto.id.clone();
                let target_buf_id = dto.buffer_id.clone();
                let in_active = self.sync.active_buffer_id() == Some(target_buf_id.as_str());
                if in_active {
                    let fx = self.sync.on_ws_frame(
                        self.sync.generation(),
                        crate::protocol::LocalWsFrame::BlocksChanged {
                            upserted: vec![dto],
                            deleted_ids: vec![],
                        },
                    );
                    self.apply_sync_effects(fx, window, cx);
                    if switch_and_focus {
                        self.blocks.pending_focus_block_id = Some(bid);
                    }
                } else if switch_and_focus {
                    self.overlays.pending_jump_after_buffer_load = Some(bid);
                    self.switch_buffer(target_buf_id, cx);
                }
            }
            BgEvent::SearchBlocksOk { req_seq, hits } => {
                if !self.overlays.quick_capture.query.trim().is_empty()
                    && req_seq == self.overlays.quick_capture.search_req_seq
                {
                    self.overlays.quick_capture.remote_hits = hits
                        .into_iter()
                        .filter(|h| !h.is_locked)
                        .map(|h| {
                            let preview = h
                                .preview
                                .unwrap_or_default()
                                .lines()
                                .map(str::trim)
                                .find(|l| !l.is_empty())
                                .unwrap_or("(empty)")
                                .chars()
                                .take(96)
                                .collect::<String>();
                            QuickCaptureHit {
                                block_id: h.id,
                                buffer_id: h.buffer_id,
                                buffer_name: h.buffer_name,
                                lang: h.lang,
                                preview,
                            }
                        })
                        .collect();
                    self.overlays.quick_capture.clamp_hit_selection();
                }
            }
            BgEvent::BufferCreated { buffer } => {
                let bid = buffer.id.clone();
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![buffer],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
                self.switch_buffer(bid, cx);
            }
            BgEvent::BufferUpdated { buffer } => {
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![buffer],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::BufferDeleted { buffer_id } => {
                if self.menus.sidebar_menu_buffer_id.as_deref() == Some(buffer_id.as_str()) {
                    self.menus.sidebar_menu_buffer_id = None;
                }
                self.menus.sidebar_anchor_bounds.borrow_mut().remove(&buffer_id);
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![],
                        deleted_ids: vec![buffer_id.clone()],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
                if self.sync.active_buffer_id() == Some(buffer_id.as_str())
                    && let Some(first) = self.sync.buffers().first().map(|b| b.id.clone())
                {
                    self.switch_buffer(first, cx);
                }
            }
            BgEvent::BlockCreated { dto, focus_after } => {
                let bid = dto.id.clone();
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![dto],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
                if focus_after {
                    self.blocks.pending_focus_block_id = Some(bid);
                }
            }
            BgEvent::BlockUpdated { dto } => {
                let bid = dto.id.clone();
                let lang_changed = self
                    .sync
                    .block(&bid)
                    .is_some_and(|e| !e.confirmed.lang.eq_ignore_ascii_case(&dto.lang));
                if lang_changed {
                    self.clear_fold_state_for_block(&bid);
                }
                if !supports_rich_view_mode(&dto.lang) {
                    self.blocks.view_modes.remove(&bid);
                }
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![dto],
                        deleted_ids: vec![],
                    },
                );
                // Re-sync EditorState if language changed so line numbers update dynamically.
                if let Some(&lid) = self.blocks.id_map.get(&bid) {
                    self.blocks.editor_pool.remove_and_scrub(lid, window, cx);
                }
                self.apply_sync_effects(fx, window, cx);
                if self.blocks.focused_block_id.as_deref() == Some(bid.as_str()) {
                    let _ = self.focus_block(&bid, window, cx);
                }
            }
            BgEvent::BlockMoved {
                dto,
                target_buffer_id,
            } => {
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![dto],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
                if let Some(ref target_id) = target_buffer_id {
                    let target_name = self
                        .sync
                        .buffers()
                        .iter()
                        .find(|b| b.id == *target_id)
                        .map(|b| b.name.clone())
                        .unwrap_or_else(|| target_id.clone());
                    let msg = format_placeholders(
                        t(self.prefs.locale).block_toast_moved_to_notebook,
                        &[("name", target_name.as_str())],
                    );
                    self.push_toast(msg, window, cx);
                }
            }
            BgEvent::BlockDeleted { block_id } => {
                self.cleanup_removed_block_ui_state(&block_id, window, cx);
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![],
                        deleted_ids: vec![block_id],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::SaveOk {
                conn_gen,
                request_id,
                updated,
            } => {
                let updated_id = updated.id.clone();
                let updated_content = updated.content.clone();
                let updated_lang = updated.lang.clone();
                let updated_heads = updated.head_op_ids.clone();
                let fx = self.sync.on_save_ok(conn_gen, request_id, updated);
                self.conn.status_note = SharedString::new_static("");
                self.apply_sync_effects(fx, window, cx);
                self.maybe_dispatch_pending_upgrade_commit();
                if let Some(pending) = self.plugins.pending_plugin_invoke.remove(&updated_id) {
                    let content = self
                        .sync
                        .block(&updated_id)
                        .map(|e| e.draft_text.clone())
                        .or(updated_content);
                    let heads = self
                        .sync
                        .block(&updated_id)
                        .map(|e| e.confirmed.head_op_ids.clone())
                        .unwrap_or(updated_heads);
                    self.bridge.send(BgCommand::InvokeTier1Plugin {
                        req_seq: pending.request_seq,
                        plugin_id: pending.plugin_id,
                        block_id: Some(pending.block_id),
                        slot: pending.slot,
                        action: pending.action_id,
                        content,
                        lang: Some(updated_lang),
                        expected_heads: heads,
                    });
                }
            }
            BgEvent::SaveHeadMismatch {
                conn_gen,
                request_id,
                block_id,
            } => {
                if let Some(pending) = self.plugins.pending_plugin_invoke.remove(&block_id) {
                    self.plugins.in_flight_plugins.remove(&block_id);
                    self.plugins.cancelled_plugin_reqs.insert(pending.request_seq);
                    self.bump_plugin_output_rev(&block_id);
                }
                if let Some(buf_id) = self.sync.active_buffer_id().map(ToOwned::to_owned) {
                    self.bridge.send(BgCommand::RefreshBlockForMismatch {
                        conn_gen,
                        request_id,
                        buffer_id: buf_id,
                        block_id,
                    });
                }
            }
            BgEvent::MismatchLatestBlock {
                conn_gen,
                request_id,
                latest,
            } => {
                let fx = self.sync.on_save_head_mismatch(conn_gen, request_id, latest);
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::SaveUnknownOutcome {
                conn_gen,
                request_id,
                block_id,
                message,
            } => {
                if let Some(pending) = self.plugins.pending_plugin_invoke.remove(&block_id) {
                    self.plugins.in_flight_plugins.remove(&block_id);
                    self.plugins.cancelled_plugin_reqs.insert(pending.request_seq);
                    self.bump_plugin_output_rev(&block_id);
                }
                let fx = self
                    .sync
                    .on_save_timeout_or_unknown(conn_gen, request_id, &block_id);
                self.conn.status_note = SharedString::from(message);
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::SealedCommitOk { commit_id, updated } => {
                self.vault.ack_sealed_commit(commit_id);
                let _ = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![updated],
                        deleted_ids: vec![],
                    },
                );
                self.maybe_dispatch_pending_upgrade_commit();
            }
            BgEvent::SealedCommitFailed {
                commit_id,
                block_id,
                message,
            } => {
                self.conn.status_note = SharedString::from(if self.prefs.locale == Locale::ZhCn {
                    format!("密文草稿 #{commit_id} ({block_id}) 暂未送达：{message}")
                } else {
                    format!("Encrypted draft #{commit_id} ({block_id}) pending delivery: {message}")
                });
            }
            BgEvent::VaultHeaderPutOk { header } => {
                self.vault.update_vault_header(header);
                if let Some(record) = self.bridge.vault_panel.pending_rekey.take() {
                    self.bridge.send(BgCommand::BiometricEnroll { record });
                }
                self.conn.status_note = SharedString::from(t(self.prefs.locale).vault_toast_pass_updated);
            }
            BgEvent::Tier2PluginDone { req_seq, outcome } => {
                if req_seq != 0 && self.plugins.cancelled_plugin_reqs.remove(&req_seq) {
                    return;
                }
                if let Some(ref bid) = outcome.block_id {
                    if self
                        .plugins
                        .in_flight_plugins
                        .get(bid)
                        .is_some_and(|j| req_seq == 0 || j.request_seq == req_seq)
                    {
                        self.plugins.in_flight_plugins.remove(bid);
                    }
                    self.plugins.plugin_errors.remove(bid);
                    self.bump_plugin_output_rev(bid);
                }
                if matches!(outcome.result, PluginResult::Noop) {
                    let short =
                        crate::plugin_view::localize_plugin_name(&outcome.plugin_id, self.prefs.locale);
                    let msg = if matches!(self.prefs.locale, Locale::ZhCn) {
                        format!("{short}：无变更输出")
                    } else {
                        format!("{short}: no output")
                    };
                    self.push_toast(msg, window, cx);
                } else {
                    let accepted = self.deliver_async_plugin_outcome(outcome, cx);
                    if !accepted {
                        self.conn.status_note =
                            SharedString::from(t(self.prefs.locale).plugins_toast_stale_result);
                    }
                }
            }
            BgEvent::Tier2PluginErr {
                req_seq,
                vault_gen,
                block_id,
                plugin_id,
                slot,
                action,
                message,
                needs_config,
            } => {
                self.handle_tier2_plugin_err(
                    req_seq,
                    vault_gen,
                    block_id,
                    plugin_id,
                    slot,
                    action,
                    message,
                    needs_config,
                );
            }
            BgEvent::Tier1PluginDone {
                req_seq,
                block_id,
                plugin_id,
                result,
                server_applied,
            } => {
                self.handle_tier1_plugin_done(
                    req_seq,
                    block_id,
                    plugin_id,
                    result,
                    server_applied,
                    window,
                    cx,
                );
            }
            BgEvent::Tier1PluginErr {
                req_seq,
                block_id,
                plugin_id,
                slot,
                action,
                message,
                needs_config,
            } => {
                self.handle_tier1_plugin_err(
                    req_seq,
                    block_id,
                    plugin_id,
                    slot,
                    action,
                    message,
                    needs_config,
                    window,
                    cx,
                );
            }
            BgEvent::QuickExcerptFinished {
                tone,
                message,
                from_background,
            } => {
                self.deliver_excerpt_feedback(tone, message, from_background, window, cx);
            }
            BgEvent::ClipboardPageOk { page, append } => {
                self.drawers.clipboard_drawer.apply_page(page, append);
            }
            BgEvent::ClipBlobOk {
                clip_id,
                image,
                width,
                height,
            } => {
                self.drawers
                    .clipboard_drawer
                    .full_image_cache
                    .insert(clip_id.clone(), image, width, height);
                if self.drawers.clipboard_drawer.lightbox_clip_id.as_deref() == Some(clip_id.as_str()) {
                    self.drawers.clipboard_drawer.lightbox_loading = false;
                    self.drawers.clipboard_drawer.lightbox_error = None;
                }
            }
            BgEvent::ClipBlobErr { clip_id, message } => {
                if self.drawers.clipboard_drawer.lightbox_clip_id.as_deref() == Some(clip_id.as_str()) {
                    self.drawers.clipboard_drawer.lightbox_loading = false;
                    self.drawers.clipboard_drawer.lightbox_error = Some(message);
                }
            }
            BgEvent::ClipboardMutated { notice } => {
                self.push_toast(notice, window, cx);
                self.bridge.send(BgCommand::LoadClipboard {
                    before_id: None,
                    kind: self.drawers.clipboard_drawer.filter_kind.clone(),
                    query: (!self.drawers.clipboard_drawer.search_query.is_empty())
                        .then(|| self.drawers.clipboard_drawer.search_query.clone()),
                    append: false,
                });
            }
            BgEvent::ClipSaved { path } => {
                let msg = format_placeholders(t(self.prefs.locale).clip_toast_saved, &[("path", &path)]);
                self.push_toast(msg, window, cx);
            }
            BgEvent::ClipSaveErr { message } => {
                let msg = format_placeholders(t(self.prefs.locale).clip_save_failed, &[("err", &message)]);
                self.push_typed_toast(crate::platform_shell::HudTone::Error, msg, window, cx);
            }
            BgEvent::ClipboardWatchUpdated { watch } => {
                self.drawers.clipboard_drawer.watch = watch;
            }
            BgEvent::ClipPrunePreviewOk { resp } => {
                self.drawers.clipboard_drawer.cleanup_busy = false;
                self.drawers.clipboard_drawer.cleanup_error = None;
                if resp.cloud_quota.is_some() {
                    self.drawers.clipboard_drawer.cloud_quota = resp.cloud_quota;
                }
                let s = t(self.prefs.locale);
                let preview = if resp.matched_count > 0 {
                    format_placeholders(
                        s.clip_cleanup_preview_result,
                        &[
                            ("count", &resp.matched_count.to_string()),
                            ("bytes", &format_bytes(resp.freed_bytes)),
                        ],
                    )
                } else {
                    s.clip_cleanup_preview_none.to_string()
                };
                self.drawers.clipboard_drawer.cleanup_preview_text = Some(preview);
            }
            BgEvent::ClipCleanupDone {
                deleted_count,
                freed_bytes,
                cloud_quota,
                cleared_local,
            } => {
                self.drawers.clipboard_drawer.cleanup_busy = false;
                self.drawers.clipboard_drawer.cleanup_preview_text = None;
                self.drawers.clipboard_drawer.cleanup_error = None;
                if cloud_quota.is_some() {
                    self.drawers.clipboard_drawer.cloud_quota = cloud_quota;
                }
                if cleared_local {
                    self.drawers.clipboard_drawer.items.clear();
                    self.drawers.clipboard_drawer.total_count = 0;
                    self.drawers.clipboard_drawer.has_more = false;
                    self.drawers.clipboard_drawer.local_blob_bytes = 0;
                    self.drawers.clipboard_drawer.local_blob_files = 0;
                    self.drawers.clipboard_drawer.uncached_blob_items = 0;
                    self.drawers.clipboard_drawer.lightbox_clip_id = None;
                    self.drawers.clipboard_drawer.lightbox_loading = false;
                    self.drawers.clipboard_drawer.lightbox_error = None;
                    self.drawers.clipboard_drawer.thumb_cache.clear();
                    self.drawers.clipboard_drawer.full_image_cache.clear();
                }
                let s = t(self.prefs.locale);
                let toast = if cleared_local && deleted_count == 0 && freed_bytes == 0 {
                    s.clip_toast_cleared.to_string()
                } else {
                    format_placeholders(
                        s.clip_toast_pruned,
                        &[
                            ("count", &deleted_count.to_string()),
                            ("bytes", &format_bytes(freed_bytes)),
                        ],
                    )
                };
                self.push_toast(toast, window, cx);
                self.bridge.send(BgCommand::LoadClipboard {
                    before_id: None,
                    kind: self.drawers.clipboard_drawer.filter_kind.clone(),
                    query: (!self.drawers.clipboard_drawer.search_query.is_empty())
                        .then(|| self.drawers.clipboard_drawer.search_query.clone()),
                    append: false,
                });
            }
            BgEvent::ClipCleanupErr { message } => {
                self.drawers.clipboard_drawer.cleanup_busy = false;
                self.drawers.clipboard_drawer.cleanup_error = Some(message.clone());
                self.push_toast(message, window, cx);
            }
            BgEvent::BlockHistoryOk {
                block_id,
                is_locked,
                entries,
            } => {
                self.drawers.history_panel.block_id = Some(block_id.clone());
                self.drawers.history_panel.is_locked_block = is_locked;
                self.drawers.history_panel.entries = entries.clone();
                if let Some(first) = entries.first() {
                    self.bridge.send(BgCommand::LoadBlockHistoryOp {
                        block_id,
                        op_id: first.op_id.clone(),
                        is_locked,
                    });
                }
            }
            BgEvent::BlockHistoryOpOk { content, is_locked } => {
                if is_locked && self.vault.is_locked() {
                    return;
                }
                let current_text = self
                    .sync
                    .block(&content.block_id)
                    .map(|b| b.draft_text.clone())
                    .unwrap_or_default();
                let historical_text = if content.is_locked {
                    match (content.mnb1_b64.as_deref(), content.mnw1_b64.as_deref()) {
                        (Some(mnb), Some(mnw)) => self
                            .vault
                            .decrypt_raw_b64(&content.block_id, &content.op_id, &content.key_id, mnb, mnw)
                            .map(|z| z.as_str().to_string())
                            .unwrap_or_else(|_| t(self.prefs.locale).history_shredded.to_string()),
                        _ => t(self.prefs.locale).history_shredded.to_string(),
                    }
                } else {
                    content.content.unwrap_or_default()
                };
                self.drawers
                    .history_panel
                    .load_comparison(content.op_id, historical_text, current_text);
            }
            BgEvent::BlockReverted { dto } => {
                let bid = dto.id.clone();
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![dto],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
                if !self.vault.is_locked() {
                    self.decrypt_all_loaded_locked_blocks(window, cx);
                }
                self.push_toast(t(self.prefs.locale).history_toast_reverted, window, cx);
                if self.drawers.active_drawer == ActiveDrawer::History {
                    let is_locked = self.sync.block(&bid).map(|b| b.is_locked()).unwrap_or(false);
                    self.bridge.send(BgCommand::LoadBlockHistory {
                        block_id: bid,
                        is_locked,
                    });
                }
            }
            BgEvent::TrashListOk { items } => {
                self.drawers.trash_panel.items = items;
            }
            BgEvent::TrashPrepared {
                resp,
                target_block_ids,
            } => {
                self.drawers.trash_panel.set_prepared(resp, target_block_ids);
                if window.root::<gpui_kit::base::Root>().is_some()
                    && let Some(confirm) = self.drawers.trash_panel.pending_confirm.clone()
                {
                    let actions = self.build_trash_panel_actions(cx);
                    let locale = self.prefs.locale;
                    window.open_alert_dialog(cx, move |_, _, cx| {
                        build_trash_confirm_alert_dialog(confirm.clone(), locale, actions.clone(), cx)
                    });
                }
            }
            BgEvent::TrashMutated { notice } => {
                self.push_toast(notice, window, cx);
                self.bridge.send(BgCommand::LoadTrash);
            }
            BgEvent::DevicesListOk { resp, raw } => {
                self.drawers.devices_panel.loading = false;
                self.drawers.devices_panel.load_error = None;
                self.drawers.devices_panel.devices_json = Some(raw);
                self.drawers.devices_panel.unclaimed_fresh = resp.unclaimed_fresh;
                self.drawers.devices_panel.space_id = (!resp.space_id.is_empty()).then_some(resp.space_id);
                self.drawers.devices_panel.space_locator = resp.space_locator;
                self.drawers.devices_panel.sync_url = resp.sync_url;
                self.drawers.devices_panel.space_quota = resp.space_quota;
            }
            BgEvent::DevicePrepared { action, resp } => {
                self.drawers.devices_panel.set_prepared(action, resp);
                if window.root::<gpui_kit::base::Root>().is_some()
                    && let Some(confirm) = self.drawers.devices_panel.pending_confirm.clone()
                {
                    let actions = self.build_devices_panel_actions(cx);
                    let locale = self.prefs.locale;
                    window.open_alert_dialog(cx, move |_, _, cx| {
                        build_device_confirm_alert_dialog(confirm.clone(), locale, actions.clone(), cx)
                    });
                }
            }
            BgEvent::DeviceMutated { notice } => {
                self.push_toast(notice, window, cx);
                self.bridge.send(BgCommand::LoadDevices);
                self.retry_connect(cx);
            }
            BgEvent::SyncNowOk { resp } => {
                self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::SyncStatus {
                        state: resp.sync_state.clone(),
                        last_seq: resp.last_seq,
                        pending_ops: Some(resp.pending_ops),
                        latest_client_version: resp.latest_client_version,
                        min_client_version: resp.min_client_version,
                        update_available: Some(resp.update_available),
                        upgrade_required: Some(resp.upgrade_required),
                    },
                );
                self.drawers.devices_panel.upgrade_gate = self.sync.upgrade_gate().clone();
                self.push_toast(t(self.prefs.locale).sync_synced, window, cx);
            }
            BgEvent::UpgradeStatusOk { status } => {
                let is_active = status.job.as_ref().is_some_and(|j| j.is_active());
                let is_failed = status.job.as_ref().is_some_and(|j| j.phase == "failed");
                self.drawers.devices_panel.upgrade_busy = is_active;
                if !is_active {
                    self.drawers.devices_panel.upgrade_reconnecting = false;
                }
                if is_failed {
                    self.drawers.devices_panel.upgrade_error =
                        status.job.as_ref().and_then(|j| j.error.clone());
                } else if status.job.as_ref().is_some_and(|j| j.phase == "succeeded") {
                    self.drawers.devices_panel.upgrade_error = None;
                }
                self.drawers.devices_panel.upgrade_status = Some(status);
            }
            BgEvent::UpgradePrepared { resp } => {
                self.drawers.devices_panel.pending_upgrade_confirm = Some(resp.clone());
                self.drawers.devices_panel.upgrade_error = None;
                if window.root::<gpui_kit::base::Root>().is_some() {
                    let actions = self.build_devices_panel_actions(cx);
                    let locale = self.prefs.locale;
                    window.open_alert_dialog(cx, move |_, _, cx| {
                        build_upgrade_confirm_alert_dialog(resp.clone(), locale, actions.clone(), cx)
                    });
                }
            }
            BgEvent::UpgradeCommitted { job } => {
                self.drawers.devices_panel.pending_upgrade_confirm = None;
                self.drawers.devices_panel.upgrade_busy = job.is_active();
                self.drawers.devices_panel.upgrade_error = None;
                if let Some(ref mut st) = self.drawers.devices_panel.upgrade_status {
                    st.job = Some(job);
                } else {
                    self.drawers.devices_panel.upgrade_status =
                        Some(crate::protocol::UpgradeStatusResponse {
                            current_version: env!("CARGO_PKG_VERSION").to_string(),
                            job: Some(job),
                            ..Default::default()
                        });
                }
                self.conn.last_upgrade_poll_at = Some(Instant::now());
            }
            BgEvent::UpgradeFailed { message } => {
                self.drawers.devices_panel.upgrade_busy = false;
                self.drawers.devices_panel.upgrade_reconnecting = false;
                self.drawers.devices_panel.upgrade_error = Some(message.clone());
                self.push_typed_toast(crate::platform_shell::HudTone::Error, message, window, cx);
            }
            BgEvent::PluginCatalogOk { report } => {
                let has_piclist = report.plugins.iter().any(|p| p.id == "piclist");
                let first_id = report.plugins.first().map(|p| p.id.clone());
                self.drawers.plugin_manager.apply_discovery_report(&report);
                self.sync_plugin_option_inputs_preserving_drafts(false, window, cx);
                if let Some(pid) = self
                    .drawers
                    .plugin_manager
                    .selected_plugin_id
                    .clone()
                    .or(first_id)
                {
                    self.bridge.send(BgCommand::LoadPluginOptions { plugin_id: pid });
                }
                if has_piclist {
                    self.bridge.send(BgCommand::LoadPiclistConfig);
                } else if self.bridge.piclist.clear() {
                    self.measure.measured_card_heights.borrow_mut().clear();
                }
            }
            BgEvent::PluginOptionsOk { plugin_id, raw } => {
                self.drawers.plugin_manager.apply_options_json(&plugin_id, &raw);
                if self.drawers.plugin_manager.selected_plugin_id.as_deref() == Some(plugin_id.as_str()) {
                    self.sync_plugin_option_inputs_preserving_drafts(false, window, cx);
                }
            }
            BgEvent::PluginMutated {
                notice,
                reload_catalog,
            } => {
                self.drawers.plugin_manager.saving_options = false;
                self.drawers.plugin_manager.error_message = None;
                self.drawers.plugin_manager.set_validation_error(None);
                self.drawers.plugin_manager.status_message = Some(
                    if matches!(self.prefs.locale, Locale::ZhCn) {
                        "配置已保存"
                    } else {
                        "Options saved"
                    }
                    .to_string(),
                );
                self.push_toast(notice, window, cx);
                if reload_catalog {
                    self.bridge.send(BgCommand::LoadPluginCatalog);
                } else if self
                    .drawers
                    .plugin_manager
                    .catalog
                    .iter()
                    .any(|c| c.summary.id == "piclist")
                {
                    self.bridge.send(BgCommand::LoadPiclistConfig);
                }
            }
            BgEvent::PluginOptionsSaveErr { plugin_id, message } => {
                self.drawers.plugin_manager.saving_options = false;
                self.drawers.plugin_manager.status_message = None;
                self.drawers.plugin_manager.set_validation_error(None);
                let _ = plugin_id;
                self.drawers.plugin_manager.error_message = Some(message);
            }
            BgEvent::PiclistConfigOk { config } => {
                if self.bridge.piclist.apply_config(config) {
                    self.measure.measured_card_heights.borrow_mut().clear();
                }
            }
            BgEvent::PiclistImageLoaded {
                url,
                image,
                width,
                height,
            } => {
                self.bridge.piclist.store_loaded_image(url, image, width, height);
                self.measure.measured_card_heights.borrow_mut().clear();
            }
            BgEvent::PiclistImageFailed { url, message } => {
                self.bridge.piclist.store_failed_image(url, message);
                self.measure.measured_card_heights.borrow_mut().clear();
            }
            BgEvent::PiclistUploadFinished {
                block_id,
                placeholder,
                result,
            } => {
                self.apply_piclist_upload_outcome(&block_id, &placeholder, result, window, cx);
            }
            BgEvent::BlockedOpsOk { ops } => {
                self.conn.blocked_ops = ops;
            }
            BgEvent::ResolveOk { conn_gen, resolved } => {
                let id = resolved.id.clone();
                let pt = self
                    .blocks
                    .pending_resolve_plaintexts
                    .remove(&id)
                    .map(|z| z.as_str().to_string());
                let fx = self
                    .sync
                    .on_resolve_ok_with_plaintext(conn_gen, resolved, pt.clone());
                if let (Some(text), Some(&lid)) = (pt, self.blocks.id_map.get(&id))
                    && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
                {
                    editor.update(cx, |state, cx| {
                        state.set_value(text, window, cx);
                    });
                }
                self.push_toast(t(self.prefs.locale).block_toast_conflict_resolved, window, cx);
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::WsFrame { conn_gen, frame } => {
                let should_reload_clip = self.drawers.active_drawer == ActiveDrawer::Clipboard
                    && matches!(frame, crate::protocol::LocalWsFrame::ClipChanged { .. });
                let should_reload_shares = matches!(frame, crate::protocol::LocalWsFrame::SharesChanged);
                if conn_gen == self.sync.generation()
                    && let crate::protocol::LocalWsFrame::UpgradeStatus { job } = &frame
                {
                    let is_active = job.is_active();
                    self.drawers.devices_panel.upgrade_busy = is_active;
                    if let Some(ref mut st) = self.drawers.devices_panel.upgrade_status {
                        st.job = Some(job.clone());
                    }
                }
                if conn_gen == self.sync.generation()
                    && let crate::protocol::LocalWsFrame::BlocksChanged { deleted_ids, .. } = &frame
                    && !deleted_ids.is_empty()
                {
                    {
                        let mut measured = self.measure.measured_card_heights.borrow_mut();
                        let mut pending = self.measure.pending_measured_updates.borrow_mut();
                        for id in deleted_ids {
                            measured.remove(id);
                            pending.remove(id);
                        }
                    }
                    for id in deleted_ids {
                        self.clear_plugin_state_for_block(id);
                    }
                }
                let fx = self.sync.on_ws_frame(conn_gen, frame);
                self.drawers.devices_panel.upgrade_gate = self.sync.upgrade_gate().clone();
                self.refresh_pending_offline_grace(false);
                self.apply_sync_effects(fx, window, cx);
                if should_reload_shares {
                    self.bridge.send(BgCommand::LoadShares);
                }
                if should_reload_clip {
                    self.bridge.send(BgCommand::LoadClipboard {
                        before_id: None,
                        kind: self.drawers.clipboard_drawer.filter_kind.clone(),
                        query: (!self.drawers.clipboard_drawer.search_query.is_empty())
                            .then(|| self.drawers.clipboard_drawer.search_query.clone()),
                        append: false,
                    });
                }
            }
            BgEvent::WsDisconnected { conn_gen, reason } => {
                if conn_gen == self.sync.generation() {
                    self.sync.on_daemon_disconnected();
                    self.conn.connected_port = None;
                    if self.drawers.devices_panel.upgrade_busy
                        || self.drawers.devices_panel.has_active_upgrade_job()
                    {
                        self.drawers.devices_panel.upgrade_reconnecting = true;
                        self.conn.last_upgrade_reconnect_at = Some(Instant::now());
                        self.conn.status_note =
                            SharedString::from(t(self.prefs.locale).sync_upgrade_reconnecting);
                    } else {
                        self.conn.offline_guidance = Some(SharedString::from(reason));
                        self.conn.status_note = SharedString::from(t(self.prefs.locale).sync_disconnected);
                    }
                }
            }
            BgEvent::BiometricStatus {
                availability,
                enrolled,
            } => {
                self.bridge.vault_panel.availability = availability;
                self.bridge.vault_panel.enrolled = enrolled;
                if self.bridge.vault_panel.availability.available && !enrolled {
                    self.bridge.vault_panel.enroll_on_passphrase_unlock = true;
                }
            }
            BgEvent::BiometricUnlockResult { auth_req_id, result } => {
                if self.bridge.vault_panel.auth_in_flight != Some(auth_req_id) || !self.vault.is_locked() {
                    return;
                }
                self.bridge.vault_panel.auth_in_flight = None;
                match result {
                    Ok(record) => match self.vault.unlock_with_pass_key(&record) {
                        Ok(_vault_gen) => {
                            self.sync.set_vault_unlocked(true);
                            self.decrypt_all_loaded_locked_blocks(window, cx);
                            self.bridge.vault_panel.open = false;
                            if self.overlays.active_modal == ActiveModal::VaultDialog {
                                self.overlays.active_modal = ActiveModal::None;
                            }
                            self.bridge.vault_panel.error_message = None;
                            self.bridge.vault_panel.info_message = None;
                            self.clear_vault_passphrase_input(window, cx);
                            self.conn.status_note =
                                SharedString::from(t(self.prefs.locale).vault_toast_unlocked);
                            self.run_pending_after_vault_unlock(window, cx);
                        }
                        Err(err) if err.code() == ErrorCode::AuthRequired => {
                            self.bridge.send(BgCommand::BiometricUnenroll);
                            self.bridge.vault_panel.enrolled = false;
                            self.bridge.vault_panel.open = true;
                            self.overlays.active_modal = ActiveModal::VaultDialog;
                            self.bridge.vault_panel.info_message = None;
                            self.bridge.vault_panel.error_message =
                                Some(t(self.prefs.locale).vault_passphrase_changed.to_string());
                        }
                        Err(err) => {
                            self.bridge.vault_panel.open = true;
                            self.overlays.active_modal = ActiveModal::VaultDialog;
                            self.bridge.vault_panel.info_message = None;
                            self.bridge.vault_panel.error_message = Some(err.message().to_string());
                        }
                    },
                    Err(err) => {
                        match &err {
                            crate::vault_biometric::BiometricAuthError::CorruptRecord
                            | crate::vault_biometric::BiometricAuthError::NotEnrolled => {
                                self.bridge.send(BgCommand::BiometricUnenroll);
                                self.bridge.vault_panel.enrolled = false;
                            }
                            _ => {}
                        }
                        self.bridge.vault_panel.open = true;
                        self.overlays.active_modal = ActiveModal::VaultDialog;
                        self.bridge.vault_panel.info_message = None;
                        self.bridge.vault_panel.error_message =
                            Some(err.localized_message(self.prefs.locale));
                    }
                }
            }
            BgEvent::BiometricEnrollResult { result } => match result {
                Ok(()) => {
                    self.bridge.vault_panel.enrolled = true;
                    self.bridge.vault_panel.error_message = None;
                    self.bridge.vault_panel.info_message =
                        Some(t(self.prefs.locale).vault_touch_id_enabled.to_string());
                }
                Err(err) => {
                    self.bridge.vault_panel.info_message = None;
                    self.bridge.vault_panel.error_message = Some(err.localized_message(self.prefs.locale));
                }
            },
            BgEvent::BiometricUnenrollResult { result } => match result {
                Ok(()) => {
                    self.bridge.vault_panel.enrolled = false;
                    self.bridge.vault_panel.info_message = None;
                }
                Err(err) => {
                    self.bridge.vault_panel.info_message = None;
                    self.bridge.vault_panel.error_message = Some(err.localized_message(self.prefs.locale));
                }
            },
            BgEvent::StatusNotice(msg) => {
                if self.drawers.devices_panel.loading
                    && (msg.contains("拉取设备列表失败") || msg.contains("Failed loading devices"))
                {
                    self.drawers.devices_panel.loading = false;
                    self.drawers.devices_panel.load_error = Some(msg.clone());
                }
                self.conn.status_note = SharedString::from(msg);
            }
            BgEvent::SharesLoaded { .. }
            | BgEvent::ShareCreated { .. }
            | BgEvent::ShareSyncContextLoaded { .. }
            | BgEvent::ShareActiveUrlReady { .. }
            | BgEvent::ShareSetupCodeReady { .. }
            | BgEvent::ShareStatusMsg { .. }
            | BgEvent::ShareActionErr { .. } => {}
        }
    }

    pub(super) fn apply_sync_effects(
        &mut self,
        effects: Vec<crate::sync_engine::SyncEffect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::sync_engine::SyncEffect;
        for effect in effects {
            match effect {
                SyncEffect::UpdateCleanEditor { block_id, content } => {
                    if let Some(&lid) = self.blocks.id_map.get(&block_id)
                        && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
                    {
                        editor.update(cx, |state, cx| {
                            state.set_value(content, window, cx);
                        });
                    }
                }
                SyncEffect::LockedBlockUpdated { block_id } => {
                    if !self.vault.is_locked() {
                        if let Some(&lid) = self.blocks.id_map.get(&block_id)
                            && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
                        {
                            let live_text = editor.read(cx).value().to_string();
                            let _ = self.sync.on_local_edit(&block_id, live_text);
                        }
                        if let Some(dto) = self.sync.block(&block_id).map(|e| e.confirmed.clone())
                            && let Ok(pt) = self.vault.decrypt_block_dto(&dto)
                        {
                            let text = pt.as_str().to_string();
                            if self.sync.set_unlocked_tier2_plaintext(&block_id, text.clone())
                                && let Some(&lid) = self.blocks.id_map.get(&block_id)
                                && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
                            {
                                editor.update(cx, |state, cx| {
                                    state.set_value(text, window, cx);
                                });
                            }
                        }
                    }
                }
                SyncEffect::VaultHeaderUpdated { header } => {
                    self.vault.update_vault_header(header);
                }
                SyncEffect::ConflictDetected { block_id: _ } => {
                    self.conn.status_note = SharedString::from(t(self.prefs.locale).conflict_title);
                }
                SyncEffect::FetchBlockSnapshot { block_id: _ } => {
                    if let Some(buf_id) = self.sync.active_buffer_id().map(ToOwned::to_owned) {
                        let (conn_gen, req_seq) = self.sync.begin_buffer_load(buf_id.clone());
                        self.bridge.send(BgCommand::LoadBuffer {
                            conn_gen,
                            buffer_id: buf_id,
                            req_seq,
                        });
                    }
                }
                SyncEffect::RefreshActiveBuffer { buffer_id } => {
                    let (conn_gen, req_seq) = self.sync.begin_buffer_load(buffer_id.clone());
                    self.bridge.send(BgCommand::LoadBuffer {
                        conn_gen,
                        buffer_id,
                        req_seq,
                    });
                }
                SyncEffect::BlockMovedOutOfBuffer { block_id } => {
                    self.cleanup_removed_block_ui_state(&block_id, window, cx);
                }
                SyncEffect::ReadyToSave { block_id } => {
                    self.dispatch_save_for_block(&block_id);
                }
                SyncEffect::AlertBanner {
                    code,
                    message,
                    details,
                } => {
                    if code == "CLIENT_UPGRADE_REQUIRED" {
                        self.sync.mark_upgrade_required(None);
                        self.drawers.devices_panel.upgrade_gate = self.sync.upgrade_gate().clone();
                    }
                    if let Some(banner) =
                        AlertBannerState::from_effect(code, message, details, self.prefs.locale)
                    {
                        self.conn.alert_banner = Some(banner);
                    }
                }
            }
        }
        if self.overlays.find_bar.open && !self.overlays.find_bar.query.is_empty() {
            self.recompute_find_matches();
        }
    }
}
