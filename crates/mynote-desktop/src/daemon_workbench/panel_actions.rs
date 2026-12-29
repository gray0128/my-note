use super::*;

impl DaemonWorkbenchView {
    pub(super) fn trigger_clip_save_as(
        &mut self,
        clip_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self
            .drawers
            .clipboard_drawer
            .items
            .iter()
            .find(|i| i.clip_id == clip_id)
        else {
            let msg = format_placeholders(
                t(self.prefs.locale).clip_save_failed,
                &[("err", "clipboard item not found")],
            );
            self.push_typed_toast(crate::platform_shell::HudTone::Error, msg, window, cx);
            return;
        };
        let is_image = item.kind == "image";
        let suggested =
            match crate::workbench_panels::suggested_clip_filename(&item.clip_id, &item.kind, &item.mime) {
                Ok(name) => name,
                Err(err) => {
                    let msg = format_placeholders(t(self.prefs.locale).clip_save_failed, &[("err", err)]);
                    self.push_typed_toast(crate::platform_shell::HudTone::Error, msg, window, cx);
                    return;
                }
            };
        let initial_dir = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
            .map(std::path::PathBuf::from)
            .map(|home| {
                let dl = home.join("Downloads");
                if dl.is_dir() { dl } else { home }
            })
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| std::path::PathBuf::from("/"));
        let rx = cx.prompt_for_new_path(&initial_dir, Some(&suggested));
        let locale = self.prefs.locale;
        cx.spawn_in(window, async move |this, cx| {
            let picked = rx.await;
            let _ = this.update_in(cx, |this, window, cx| match picked {
                Ok(Ok(Some(dest))) => {
                    this.bridge.send(BgCommand::ClipSaveAs {
                        clip_id,
                        dest,
                        is_image,
                    });
                }
                Ok(Ok(None)) => {}
                Ok(Err(err)) => {
                    let msg = format_placeholders(t(locale).clip_save_failed, &[("err", &err.to_string())]);
                    this.push_typed_toast(crate::platform_shell::HudTone::Error, msg, window, cx);
                }
                Err(_) => {}
            });
        })
        .detach();
    }

    pub(super) fn build_clipboard_panel_actions(&self, cx: &mut Context<Self>) -> ClipboardPanelActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e_save = cx.entity().clone();
        let e5 = cx.entity().clone();
        let e6 = cx.entity().clone();
        let e7 = cx.entity().clone();
        let e8 = cx.entity().clone();
        let e9 = cx.entity().clone();
        let e10 = cx.entity().clone();
        let e11 = cx.entity().clone();
        let e12 = cx.entity().clone();
        let e13 = cx.entity().clone();
        let e14 = cx.entity().clone();
        let e15 = cx.entity().clone();
        let e16 = cx.entity().clone();

        ClipboardPanelActions {
            search_input: Some(self.inputs.clip_search_input.clone()),
            on_filter_kind: Some(Rc::new(move |kind, _win, cx| {
                e1.update(cx, |this, cx| {
                    this.drawers.clipboard_drawer.filter_kind = kind.clone();
                    this.bridge.send(BgCommand::LoadClipboard {
                        before_id: None,
                        kind,
                        query: (!this.drawers.clipboard_drawer.search_query.is_empty())
                            .then(|| this.drawers.clipboard_drawer.search_query.clone()),
                        append: false,
                    });
                    cx.notify();
                });
            })),
            on_load_more: Some(Rc::new(move |cursor, _win, cx| {
                e2.update(cx, |this, _| {
                    this.bridge.send(BgCommand::LoadClipboard {
                        before_id: Some(cursor),
                        kind: this.drawers.clipboard_drawer.filter_kind.clone(),
                        query: (!this.drawers.clipboard_drawer.search_query.is_empty())
                            .then(|| this.drawers.clipboard_drawer.search_query.clone()),
                        append: true,
                    });
                });
            })),
            on_promote: Some(Rc::new(move |clip_id, _win, cx| {
                e3.update(cx, |this, _| {
                    let active = this.sync.active_buffer_id().map(ToOwned::to_owned);
                    this.bridge.send(BgCommand::ClipPromote {
                        clip_id,
                        buffer_id: active,
                    });
                });
            })),
            on_apply_copy: Some(Rc::new(move |clip_id, _win, cx| {
                e4.update(cx, |this, cx| {
                    if let Some(item) = this
                        .drawers
                        .clipboard_drawer
                        .items
                        .iter()
                        .find(|i| i.clip_id == clip_id)
                        && let Some(ref txt) = item.text_preview
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(txt.clone()));
                    }
                    this.bridge.send(BgCommand::ClipApply { clip_id });
                });
            })),
            on_save_as: Some(Rc::new(move |clip_id, win, cx| {
                e_save.update(cx, |this, cx| {
                    this.trigger_clip_save_as(clip_id, win, cx);
                });
            })),
            on_delete: Some(Rc::new(move |clip_id, _win, cx| {
                e5.update(cx, |this, _| {
                    this.bridge.send(BgCommand::ClipDelete { clip_id });
                });
            })),
            on_undo: Some(Rc::new(move |_win, cx| {
                e6.update(cx, |this, _| {
                    this.bridge.send(BgCommand::ClipUndo);
                });
            })),
            on_toggle_watch_enabled: Some(Rc::new(move |enabled, _win, cx| {
                e7.update(cx, |this, _| {
                    this.bridge.send(BgCommand::ClipPatchWatch {
                        request: PatchClipWatchRequest {
                            enabled: Some(enabled),
                            paused: None,
                            auto_apply_mirror: None,
                        },
                    });
                });
            })),
            on_toggle_watch_paused: Some(Rc::new(move |paused, _win, cx| {
                e8.update(cx, |this, _| {
                    this.bridge.send(BgCommand::ClipPatchWatch {
                        request: PatchClipWatchRequest {
                            enabled: None,
                            paused: Some(paused),
                            auto_apply_mirror: None,
                        },
                    });
                });
            })),
            on_open_lightbox: Some(Rc::new(move |clip_id, _win, cx| {
                e9.update(cx, |this, cx| {
                    this.drawers.clipboard_drawer.lightbox_clip_id = clip_id.clone();
                    this.drawers.clipboard_drawer.lightbox_error = None;
                    if let Some(cid) = clip_id {
                        if this.drawers.clipboard_drawer.full_image_cache.get(&cid).is_some() {
                            this.drawers.clipboard_drawer.lightbox_loading = false;
                        } else {
                            this.drawers.clipboard_drawer.lightbox_loading = true;
                            this.bridge.send(BgCommand::LoadClipBlob { clip_id: cid });
                        }
                    } else {
                        this.drawers.clipboard_drawer.lightbox_loading = false;
                    }
                    cx.notify();
                });
            })),
            on_toggle_cleanup: Some(Rc::new(move |_win, cx| {
                e12.update(cx, |this, cx| {
                    this.drawers.clipboard_drawer.cleanup_open = !this.drawers.clipboard_drawer.cleanup_open;
                    this.drawers.clipboard_drawer.cleanup_preview_text = None;
                    this.drawers.clipboard_drawer.cleanup_error = None;
                    cx.notify();
                });
            })),
            on_select_cleanup_scope: Some(Rc::new(move |scope, _win, cx| {
                e13.update(cx, |this, cx| {
                    this.drawers.clipboard_drawer.cleanup_scope = scope;
                    this.drawers.clipboard_drawer.cleanup_preview_text = None;
                    this.drawers.clipboard_drawer.cleanup_error = None;
                    cx.notify();
                });
            })),
            on_select_cleanup_rule: Some(Rc::new(move |rule, _win, cx| {
                e14.update(cx, |this, cx| {
                    this.drawers.clipboard_drawer.cleanup_rule = rule;
                    this.drawers.clipboard_drawer.cleanup_preview_text = None;
                    this.drawers.clipboard_drawer.cleanup_error = None;
                    cx.notify();
                });
            })),
            on_cleanup_preview: Some(Rc::new(move |_win, cx| {
                e15.update(cx, |this, cx| {
                    if this.drawers.clipboard_drawer.cleanup_busy {
                        return;
                    }
                    if let Some(request) = this
                        .drawers
                        .clipboard_drawer
                        .cleanup_rule
                        .build_prune_request(this.drawers.clipboard_drawer.cleanup_scope, true)
                    {
                        this.drawers.clipboard_drawer.cleanup_busy = true;
                        this.drawers.clipboard_drawer.cleanup_error = None;
                        this.bridge.send(BgCommand::ClipPrune { request });
                        cx.notify();
                    }
                });
            })),
            on_cleanup_execute: Some(Rc::new(move |_win, cx| {
                e16.update(cx, |this, cx| {
                    if this.drawers.clipboard_drawer.cleanup_busy {
                        return;
                    }
                    this.drawers.clipboard_drawer.cleanup_busy = true;
                    this.drawers.clipboard_drawer.cleanup_error = None;
                    this.drawers.clipboard_drawer.cleanup_preview_text = None;
                    let scope = this.drawers.clipboard_drawer.cleanup_scope;
                    if let Some(request) = this
                        .drawers
                        .clipboard_drawer
                        .cleanup_rule
                        .build_prune_request(scope, false)
                    {
                        this.bridge.send(BgCommand::ClipPrune { request });
                    } else {
                        this.bridge.send(BgCommand::ClipClear { scope });
                    }
                    cx.notify();
                });
            })),
            on_refresh: Some(Rc::new(move |_win, cx| {
                e10.update(cx, |this, _| {
                    this.bridge.send(BgCommand::LoadClipboard {
                        before_id: None,
                        kind: this.drawers.clipboard_drawer.filter_kind.clone(),
                        query: None,
                        append: false,
                    });
                });
            })),
            on_close: Some(Rc::new(move |_win, cx| {
                e11.update(cx, |this, cx| {
                    this.drawers.active_drawer = ActiveDrawer::None;
                    cx.notify();
                });
            })),
            ..Default::default()
        }
    }

    pub(super) fn build_history_panel_actions(&self, cx: &mut Context<Self>) -> HistoryPanelActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e5 = cx.entity().clone();
        HistoryPanelActions {
            on_copy_block_id: Some(Rc::new(move |block_id, win, cx| {
                e5.update(cx, |this, cx| {
                    this.copy_block_id_to_clipboard(&block_id, win, cx);
                });
            })),
            on_select_op: Some(Rc::new(move |op_id, _win, cx| {
                e1.update(cx, |this, _| {
                    if let Some(bid) = this.drawers.history_panel.block_id.clone() {
                        let is_locked = this.drawers.history_panel.is_locked_block;
                        this.bridge.send(BgCommand::LoadBlockHistoryOp {
                            block_id: bid,
                            op_id,
                            is_locked,
                        });
                    }
                });
            })),
            on_revert_to_op: Some(Rc::new(move |op_id, _win, cx| {
                e2.update(cx, |this, _| {
                    if let Some(bid) = this.drawers.history_panel.block_id.clone()
                        && let Some(entry) = this.sync.block(&bid).cloned()
                    {
                        if entry.is_locked() {
                            if let Some(target_text) =
                                this.drawers.history_panel.selected_snapshot_text.as_deref()
                                && let Ok(rekey) = this.vault.seal_fresh_rekey_payload(&bid, target_text)
                            {
                                let req = RevertBlockRequest {
                                    to_op_id: Some(op_id),
                                    undo_actor: Some("human".to_string()),
                                    expected_heads: Some(entry.confirmed.head_op_ids),
                                    op_id: Some(rekey.op_id),
                                    key_id: Some(rekey.key_id),
                                    mnb1_b64: Some(rekey.mnb1_b64),
                                    mnw1_b64: rekey.mnw1_b64,
                                };
                                this.bridge.send(BgCommand::RevertBlock {
                                    block_id: bid,
                                    request: req,
                                });
                            }
                        } else {
                            let req = RevertBlockRequest {
                                to_op_id: Some(op_id),
                                undo_actor: Some("human".to_string()),
                                expected_heads: Some(entry.confirmed.head_op_ids),
                                ..Default::default()
                            };
                            this.bridge.send(BgCommand::RevertBlock {
                                block_id: bid,
                                request: req,
                            });
                        }
                    }
                });
            })),
            on_refresh: Some(Rc::new(move |_win, cx| {
                e3.update(cx, |this, _| {
                    if let Some(bid) = this.drawers.history_panel.block_id.clone() {
                        let is_locked = this.drawers.history_panel.is_locked_block;
                        this.bridge.send(BgCommand::LoadBlockHistory {
                            block_id: bid,
                            is_locked,
                        });
                    }
                });
            })),
            on_close: Some(Rc::new(move |_win, cx| {
                e4.update(cx, |this, cx| {
                    this.drawers.active_drawer = ActiveDrawer::None;
                    cx.notify();
                });
            })),
        }
    }

    pub(super) fn build_trash_panel_actions(&self, cx: &mut Context<Self>) -> TrashPanelActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e5 = cx.entity().clone();
        let e6 = cx.entity().clone();
        TrashPanelActions {
            on_restore: Some(Rc::new(move |block_id, is_locked, win, cx| {
                e1.update(cx, |this, cx| {
                    if is_locked {
                        this.push_toast(t(this.prefs.locale).vault_protected_restore_hint, win, cx);
                    } else {
                        this.bridge.send(BgCommand::TrashRestoreTier1 { block_id });
                    }
                });
            })),
            on_prepare_shred: Some(Rc::new(move |action, block_ids, _win, cx| {
                e2.update(cx, |this, _| {
                    let ids_opt = (!block_ids.is_empty()).then_some(block_ids.clone());
                    this.bridge.send(BgCommand::TrashPrepare {
                        request: TrashActionPrepareRequest {
                            action,
                            block_ids: ids_opt,
                            grace_ms: None,
                        },
                        target_block_ids: block_ids,
                    });
                });
            })),
            on_commit_pending: Some(Rc::new(move |confirm, _win, cx| {
                e3.update(cx, |this, cx| {
                    let _ = this.drawers.trash_panel.take_pending_nonce();
                    this.bridge.send(BgCommand::TrashCommit {
                        request: TrashActionCommitRequest {
                            confirm_nonce: confirm.confirm_nonce,
                            expected_heads: None,
                            tier2: None,
                        },
                    });
                    cx.notify();
                });
            })),
            on_cancel_pending: Some(Rc::new(move |_win, cx| {
                e4.update(cx, |this, cx| {
                    this.drawers.trash_panel.pending_confirm = None;
                    cx.notify();
                });
            })),
            on_refresh: Some(Rc::new(move |_win, cx| {
                e5.update(cx, |this, _| {
                    this.bridge.send(BgCommand::LoadTrash);
                });
            })),
            on_close: Some(Rc::new(move |_win, cx| {
                e6.update(cx, |this, cx| {
                    this.drawers.active_drawer = ActiveDrawer::None;
                    cx.notify();
                });
            })),
        }
    }

    pub(super) fn build_devices_panel_actions(&self, cx: &mut Context<Self>) -> DevicesPanelActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e5 = cx.entity().clone();
        let e6 = cx.entity().clone();
        let e7 = cx.entity().clone();
        let e8 = cx.entity().clone();
        let e9 = cx.entity().clone();
        let e10 = cx.entity().clone();
        let e11 = cx.entity().clone();
        let e12 = cx.entity().clone();
        let e13 = cx.entity().clone();
        let e14 = cx.entity().clone();

        DevicesPanelActions {
            invite_code_input: Some(self.inputs.device_invite_input.clone()),
            device_name_input: Some(self.inputs.device_name_input.clone()),
            pairing_code_input: Some(self.inputs.device_pairing_input.clone()),
            space_locator_input: Some(self.inputs.device_locator_input.clone()),
            recovery_words_input: Some(self.inputs.device_recovery_input.clone()),
            revoke_existing_on_recover: self.drawers.devices_panel.revoke_confirm_self,
            on_select_onboard_tab: Some(Rc::new(move |tab, _win, cx| {
                e1.update(cx, |this, cx| {
                    this.drawers.devices_panel.active_onboard_tab = tab;
                    cx.notify();
                });
            })),
            on_prepare_space_create: Some(Rc::new(move |invite_code, device_name, _win, cx| {
                e2.update(cx, |this, _| {
                    this.bridge.send(BgCommand::SpaceCreate {
                        request: SpaceCreateRequest {
                            confirm_nonce: "ui-create".to_string(),
                            invite_code,
                            device_name,
                        },
                    });
                });
            })),
            on_prepare_space_claim: Some(Rc::new(move |pairing_code, _win, cx| {
                e3.update(cx, |this, _| {
                    this.bridge.send(BgCommand::SpaceClaim {
                        request: SpaceClaimRequest {
                            confirm_nonce: "ui-claim".to_string(),
                            pairing_code,
                        },
                    });
                });
            })),
            on_prepare_space_recover: Some(Rc::new(
                move |space_locator, recovery_words, device_name, revoke_existing, _win, cx| {
                    e4.update(cx, |this, _| {
                        this.bridge.send(BgCommand::SpaceRecover {
                            request: SpaceRecoverRequest {
                                confirm_nonce: "ui-recover".to_string(),
                                space_locator,
                                recovery_words,
                                device_name,
                                revoke_existing,
                            },
                        });
                    });
                },
            )),
            on_prepare_add_device: Some(Rc::new(move |device_name, scope, _win, cx| {
                e5.update(cx, |this, _| {
                    this.bridge.send(BgCommand::DevicePrepare {
                        request: DeviceActionPrepareRequest {
                            action: "add_device".to_string(),
                            device_id: None,
                            device_name: Some(device_name),
                            scope: Some(scope),
                            reason: None,
                            confirm_self: false,
                        },
                    });
                });
            })),
            on_prepare_revoke_device: Some(Rc::new(move |device_id, reason, confirm_self, _win, cx| {
                e6.update(cx, |this, _| {
                    this.bridge.send(BgCommand::DevicePrepare {
                        request: DeviceActionPrepareRequest {
                            action: "revoke_device".to_string(),
                            device_id: Some(device_id),
                            device_name: None,
                            scope: None,
                            reason: Some(reason),
                            confirm_self,
                        },
                    });
                });
            })),
            on_commit_pending: Some(Rc::new(move |confirm, _win, cx| {
                e7.update(cx, |this, cx| {
                    this.drawers.devices_panel.pending_confirm = None;
                    this.bridge.send(BgCommand::DeviceCommit {
                        request: DeviceActionCommitRequest {
                            confirm_nonce: confirm.confirm_nonce,
                        },
                    });
                    cx.notify();
                });
            })),
            on_cancel_pending: Some(Rc::new(move |_win, cx| {
                e8.update(cx, |this, cx| {
                    this.drawers.devices_panel.pending_confirm = None;
                    cx.notify();
                });
            })),
            on_clear_transient_secrets: Some(Rc::new(move |_win, cx| {
                e9.update(cx, |this, cx| {
                    this.drawers.devices_panel.clear_sensitive();
                    cx.notify();
                });
            })),
            on_toggle_revoke_existing: Some(Rc::new(move |v, _win, cx| {
                e10.update(cx, |this, cx| {
                    this.drawers.devices_panel.revoke_confirm_self = v;
                    cx.notify();
                });
            })),
            on_toggle_revoke_confirm_self: Some(Rc::new(move |v, _win, cx| {
                e11.update(cx, |this, cx| {
                    this.drawers.devices_panel.revoke_confirm_self = v;
                    cx.notify();
                });
            })),
            on_toggle_show_revoked: Some(Rc::new({
                let e_rev = cx.entity().clone();
                move |_win, cx| {
                    e_rev.update(cx, |this, cx| {
                        this.drawers.devices_panel.show_revoked = !this.drawers.devices_panel.show_revoked;
                        cx.notify();
                    });
                }
            })),
            on_sync_now: Some(Rc::new(move |_win, cx| {
                e12.update(cx, |this, _| {
                    this.bridge.send(BgCommand::SyncNow);
                });
            })),
            on_refresh: Some(Rc::new(move |_win, cx| {
                e13.update(cx, |this, cx| {
                    this.drawers.devices_panel.loading = true;
                    this.drawers.devices_panel.load_error = None;
                    this.bridge.send(BgCommand::LoadDevices);
                    cx.notify();
                });
            })),
            on_close: Some(Rc::new(move |win, cx| {
                e14.update(cx, |this, cx| {
                    this.drawers.active_drawer = ActiveDrawer::None;
                    if this.overlays.active_modal == ActiveModal::DevicesAndSpace {
                        this.overlays.active_modal = ActiveModal::None;
                    }
                    this.restore_editor_focus(win, cx);
                    cx.notify();
                });
            })),
            on_copy_upgrade_cmd: Some(Rc::new({
                let e_copy = cx.entity().clone();
                move |cmd, win, cx| {
                    e_copy.update(cx, |this, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                        this.push_toast(t(this.prefs.locale).sync_copied_upgrade_cmd, win, cx);
                        cx.notify();
                    });
                }
            })),
            on_open_release_notes: Some(Rc::new(|url, _win, cx| {
                cx.open_url(&url);
            })),
            on_prepare_upgrade: Some(Rc::new({
                let e_prep = cx.entity().clone();
                move |target_version, _win, cx| {
                    e_prep.update(cx, |this, cx| {
                        this.drawers.devices_panel.upgrade_error = None;
                        this.bridge.send(BgCommand::UpgradePrepare { target_version });
                        cx.notify();
                    });
                }
            })),
            on_commit_upgrade: Some(Rc::new({
                let e_commit = cx.entity().clone();
                move |prep, win, cx| {
                    e_commit.update(cx, |this, cx| {
                        this.drawers.devices_panel.pending_upgrade_confirm = None;
                        this.drawers.devices_panel.upgrade_busy = true;
                        this.drawers.devices_panel.upgrade_error = None;
                        this.flush_dirty_blocks();
                        if !this.vault.is_locked() {
                            let _ = this.hide_or_lock_atomic(win, cx);
                            this.overlays.active_modal = ActiveModal::DevicesAndSpace;
                        }
                        if this.sync.exit_guard() == ExitGuard::Clean
                            && this.vault.pending_sealed_commits().is_empty()
                        {
                            this.bridge.send(BgCommand::UpgradeCommit {
                                confirm_nonce: prep.confirm_nonce,
                            });
                        } else {
                            this.conn.pending_upgrade_commit_nonce =
                                Some((prep.confirm_nonce, Instant::now()));
                        }
                        cx.notify();
                    });
                }
            })),
            on_cancel_upgrade_confirm: Some(Rc::new({
                let e_cancel = cx.entity().clone();
                move |_win, cx| {
                    e_cancel.update(cx, |this, cx| {
                        this.drawers.devices_panel.pending_upgrade_confirm = None;
                        cx.notify();
                    });
                }
            })),
        }
    }

    pub(super) fn build_plugin_manager_actions(&self, cx: &mut Context<Self>) -> PluginManagerActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e5 = cx.entity().clone();
        let e6 = cx.entity().clone();
        let e7 = cx.entity().clone();
        let e9 = cx.entity().clone();
        PluginManagerActions {
            search_input: Some(self.inputs.plugin_search_input.clone()),
            option_inputs: self.inputs.plugin_option_inputs.clone(),
            secret_inputs: self.inputs.plugin_secret_inputs.clone(),
            on_select_plugin: Some(Rc::new(move |pid, win, cx| {
                e1.update(cx, |this, cx| {
                    this.drawers.plugin_manager.error_message = None;
                    this.drawers.plugin_manager.status_message = None;
                    this.drawers.plugin_manager.select_plugin(&pid);
                    this.sync_plugin_option_inputs_preserving_drafts(true, win, cx);
                    this.bridge.send(BgCommand::LoadPluginOptions { plugin_id: pid });
                    cx.notify();
                });
            })),
            on_refresh_catalog: Some(Rc::new(move |_win, cx| {
                e2.update(cx, |this, _| {
                    this.bridge.send(BgCommand::LoadPluginCatalog);
                });
            })),
            on_toggle_bool_option: Some(Rc::new(move |pid, key, val, _win, cx| {
                e3.update(cx, |this, cx| {
                    this.merge_option_inputs_into_draft(cx);
                    this.drawers.plugin_manager.error_message = None;
                    this.drawers.plugin_manager.set_validation_error(None);
                    this.drawers
                        .plugin_manager
                        .draft_values
                        .insert(key, serde_json::Value::Bool(val));
                    this.bridge.send(BgCommand::SavePluginOptions {
                        plugin_id: pid,
                        request: PutPluginOptionsRequest {
                            values: this.drawers.plugin_manager.draft_values.clone(),
                            secrets: BTreeMap::new(),
                            unset: vec![],
                        },
                    });
                    cx.notify();
                });
            })),
            on_save_options: Some(Rc::new(move |pid, vals, secrets, unset, win, cx| {
                e4.update(cx, |this, cx| {
                    this.drawers.plugin_manager.saving_options = true;
                    this.drawers.plugin_manager.error_message = None;
                    this.drawers.plugin_manager.set_validation_error(None);
                    this.drawers.plugin_manager.status_message = None;
                    this.bridge.send(BgCommand::SavePluginOptions {
                        plugin_id: pid,
                        request: PutPluginOptionsRequest {
                            values: vals,
                            secrets,
                            unset,
                        },
                    });
                    for inp in this.inputs.plugin_secret_inputs.values() {
                        inp.update(cx, |st, cx| st.set_value("", win, cx));
                    }
                    cx.notify();
                });
            })),
            on_unset_secret: Some(Rc::new(move |pid, key, _win, cx| {
                e5.update(cx, |this, _| {
                    this.bridge.send(BgCommand::SavePluginOptions {
                        plugin_id: pid,
                        request: PutPluginOptionsRequest {
                            values: BTreeMap::new(),
                            secrets: BTreeMap::new(),
                            unset: vec![key],
                        },
                    });
                });
            })),
            on_execute_action: Some(Rc::new(move |pid, slot, action_id, win, cx| {
                e6.update(cx, |this, cx| {
                    match this.validate_plugin_action_for_modal(&pid, slot, &action_id, None) {
                        Ok(Some(bid)) => {
                            this.drawers.plugin_manager.error_message = None;
                            this.drawers.plugin_manager.set_validation_error(None);
                            this.overlays.active_modal = ActiveModal::None;
                            this.invoke_plugin_for_block(&bid, &pid, slot, &action_id, false, win, cx);
                        }
                        Ok(None) => {
                            this.drawers.plugin_manager.error_message = None;
                            this.drawers.plugin_manager.set_validation_error(None);
                            this.overlays.active_modal = ActiveModal::None;
                            let req_seq = this.next_plugin_req_seq();
                            this.bridge.send(BgCommand::InvokeTier1Plugin {
                                req_seq,
                                plugin_id: pid,
                                block_id: None,
                                slot,
                                action: action_id,
                                content: None,
                                lang: None,
                                expected_heads: Vec::new(),
                            });
                            cx.notify();
                        }
                        Err(msg) => {
                            this.drawers.plugin_manager.set_validation_error(None);
                            this.drawers.plugin_manager.error_message = Some(msg);
                            cx.notify();
                        }
                    }
                });
            })),
            on_copy_dir: Some(Rc::new(move |_dir, win, cx| {
                e9.update(cx, |this, cx| {
                    this.push_toast(t(this.prefs.locale).plugins_toast_copied_dir, win, cx);
                });
            })),
            on_close: Some(Rc::new(move |win, cx| {
                e7.update(cx, |this, cx| {
                    this.overlays.active_modal = ActiveModal::None;
                    this.restore_editor_focus(win, cx);
                    cx.notify();
                });
            })),
        }
    }
}
