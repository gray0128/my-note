use super::*;

impl SyncEngine {
    /// Apply a live `/v1/local/ws` incremental frame in-place (zero full-list refetch storm).
    pub fn on_ws_frame(&mut self, conn_gen: ConnectionGen, frame: LocalWsFrame) -> Vec<SyncEffect> {
        if conn_gen != self.generation {
            return Vec::new();
        }
        let mut effects = Vec::new();
        match frame {
            LocalWsFrame::BlocksChanged {
                upserted,
                deleted_ids,
            } => {
                self.ws_delta_merges += 1;
                let mut order_dirty = false;
                for dto in upserted {
                    if let Some(active_buf) = self.active_buffer_id.as_deref()
                        && dto.buffer_id != active_buf
                    {
                        let remove_clean = self
                            .blocks
                            .get(&dto.id)
                            .is_some_and(|e| !e.is_dirty() && e.in_flight.is_none());
                        if remove_clean {
                            self.blocks.remove(&dto.id);
                            self.block_order.retain(|id| id != &dto.id);
                            effects.push(SyncEffect::BlockMovedOutOfBuffer { block_id: dto.id });
                        } else if let Some(entry) = self.blocks.get_mut(&dto.id) {
                            entry.confirmed.buffer_id = dto.buffer_id;
                            entry.confirmed.position = dto.position;
                            entry.confirmed.lang = dto.lang;
                            entry.confirmed.updated_at_ms = dto.updated_at_ms;
                        }
                        continue;
                    }
                    let id = dto.id.clone();
                    if let Some(entry) = self.blocks.get_mut(&id) {
                        let pos_changed = entry.confirmed.position != dto.position;
                        // Case 1: An in-flight save exists on this block.
                        if let Some(in_flight) = entry.in_flight.as_mut() {
                            let remote_text = dto.content.as_deref().unwrap_or("");
                            let looks_like_self_write =
                                !dto.has_conflict && remote_text == in_flight.sent_text;
                            if looks_like_self_write {
                                // WS arrived ahead of our own HTTP save response:
                                // record verification flag and NEVER misclassify as conflict!
                                in_flight.ws_observed_before_http = true;
                                entry.pending_ws_verify = true;
                                entry.confirmed = dto;
                            } else {
                                // Genuine concurrent remote write while our save is in-flight:
                                // defer final conflict decision to HTTP response / verification
                                // without overwriting `draft_text`.
                                entry.pending_ws_verify = true;
                                entry.confirmed = dto.clone();
                                if dto.has_conflict || dto.head_op_ids.len() > 1 {
                                    entry.conflict = Some(classify_conflict(&dto));
                                    effects.push(SyncEffect::ConflictDetected { block_id: id });
                                }
                            }
                            if pos_changed {
                                order_dirty = true;
                            }
                            continue;
                        }

                        // Case 2: No in-flight save, block is clean -> update snapshot in-place.
                        if !entry.is_dirty() {
                            if dto.is_locked {
                                let remote_changed = dto.head_op_ids != entry.confirmed.head_op_ids
                                    || dto.versions != entry.confirmed.versions
                                    || dto.has_conflict != entry.confirmed.has_conflict;
                                entry.confirmed = dto.clone();
                                entry.conflict = if dto.has_conflict || dto.head_op_ids.len() > 1 {
                                    Some(classify_conflict(&dto))
                                } else {
                                    None
                                };
                                if self.vault_unlocked && remote_changed {
                                    effects.push(SyncEffect::LockedBlockUpdated { block_id: id });
                                }
                            } else {
                                let next_text = dto.content.clone().unwrap_or_default();
                                let changed = entry.draft_text != next_text;
                                entry.confirmed = dto.clone();
                                entry.draft_text = next_text.clone();
                                if changed {
                                    entry.bump_draft_rev();
                                }
                                entry.conflict = if dto.has_conflict || dto.head_op_ids.len() > 1 {
                                    Some(classify_conflict(&dto))
                                } else {
                                    None
                                };
                                if changed {
                                    effects.push(SyncEffect::UpdateCleanEditor {
                                        block_id: id,
                                        content: next_text,
                                    });
                                }
                            }
                            if pos_changed {
                                order_dirty = true;
                            }
                        } else {
                            // Case 3: Block has unsaved local draft and remote changed.
                            if dto.head_op_ids != entry.confirmed.head_op_ids || dto.has_conflict {
                                entry.confirmed = dto.clone();
                                entry.conflict = Some(classify_conflict(&dto));
                                effects.push(SyncEffect::ConflictDetected { block_id: id });
                            } else {
                                // Metadata-only SET_META (reorder/move/lang) never conflicts with text draft.
                                entry.confirmed.buffer_id = dto.buffer_id;
                                entry.confirmed.position = dto.position;
                                entry.confirmed.lang = dto.lang;
                                entry.confirmed.updated_at_ms = dto.updated_at_ms;
                            }
                            if pos_changed {
                                order_dirty = true;
                            }
                        }
                    } else {
                        let is_locked = dto.is_locked;
                        self.blocks.insert(id.clone(), BlockSyncEntry::from_dto(dto));
                        order_dirty = true;
                        if is_locked && self.vault_unlocked {
                            effects.push(SyncEffect::LockedBlockUpdated { block_id: id });
                        }
                    }
                }
                if order_dirty {
                    self.resort_block_order();
                }

                for del_id in deleted_ids {
                    if let Some(entry) = self.blocks.get_mut(&del_id) {
                        if entry.is_dirty() || entry.in_flight.is_some() {
                            entry.in_flight = None;
                            entry.conflict = Some(ConflictState::RemoteDeleted);
                            effects.push(SyncEffect::ConflictDetected { block_id: del_id });
                        } else {
                            self.blocks.remove(&del_id);
                            self.block_order.retain(|id| id != &del_id);
                        }
                    }
                }
            }
            LocalWsFrame::BuffersChanged {
                upserted,
                deleted_ids,
            } => {
                self.ws_delta_merges += 1;
                let mut map: BTreeMap<String, BufferDto> =
                    self.buffers.drain(..).map(|b| (b.id.clone(), b)).collect();
                for del in deleted_ids {
                    map.remove(&del);
                }
                for buf in upserted {
                    map.insert(buf.id.clone(), buf);
                }
                let mut list: Vec<BufferDto> = map.into_values().collect();
                list.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));
                self.buffers = list;
            }
            LocalWsFrame::TrashChanged {
                count,
                pending_confirm_count,
                next_shred_ms,
            } => {
                self.trash_count = count;
                self.trash_pending_confirm = pending_confirm_count;
                self.sync_status.trash.count = count;
                self.sync_status.trash.pending_confirm_count = pending_confirm_count;
                self.sync_status.trash.next_shred_ms = next_shred_ms;
            }
            LocalWsFrame::VaultHeaderChanged { vault_header } => {
                effects.push(SyncEffect::VaultHeaderUpdated { header: vault_header });
            }
            LocalWsFrame::ClipChanged { .. } => {}
            LocalWsFrame::SharesChanged => {}
            LocalWsFrame::UpgradeStatus { .. } => {}
            LocalWsFrame::SyncStatus {
                state,
                last_seq,
                pending_ops,
                latest_client_version,
                min_client_version,
                update_available,
                upgrade_required,
            } => {
                self.sync_status.sync_state = state.clone();
                self.sync_status.last_seq = last_seq;
                if let Some(p) = pending_ops {
                    self.sync_status.pending_ops = p;
                }
                if latest_client_version.is_some() {
                    self.sync_status.latest_client_version = latest_client_version.clone();
                    self.upgrade_gate.latest_client_version = latest_client_version;
                }
                if min_client_version.is_some() {
                    self.sync_status.min_client_version = min_client_version.clone();
                    self.upgrade_gate.min_client_version = min_client_version;
                }
                if let Some(ua) = update_available {
                    self.sync_status.update_available = ua;
                    self.upgrade_gate.update_available = ua;
                }
                if let Some(ur) = upgrade_required {
                    self.sync_status.upgrade_required = ur;
                    self.upgrade_required = ur;
                    self.upgrade_gate.upgrade_required = ur;
                }
                if state == "upgrade_required" {
                    self.upgrade_required = true;
                    self.upgrade_gate.upgrade_required = true;
                    self.sync_status.upgrade_required = true;
                    effects.push(SyncEffect::AlertBanner {
                        code: "CLIENT_UPGRADE_REQUIRED".to_string(),
                        message: "Minimum client version not met (426); sync paused".to_string(),
                        details: None,
                    });
                } else if state == "device_revoked" {
                    self.device_revoked = true;
                    effects.push(SyncEffect::AlertBanner {
                        code: "DEVICE_REVOKED".to_string(),
                        message: "Device revoked (401 DEVICE_REVOKED)".to_string(),
                        details: None,
                    });
                }
            }
            LocalWsFrame::Alert {
                code,
                message,
                details,
            } => {
                if code == "CLIENT_UPGRADE_REQUIRED" {
                    let min_v = details.as_ref().and_then(|det| {
                        det.get("min_client_version")
                            .or_else(|| det.get("min_version"))
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string)
                    });
                    self.mark_upgrade_required(min_v);
                    if let Some(det) = details.as_ref() {
                        if let Some(lat_v) = det
                            .get("latest_client_version")
                            .or_else(|| det.get("latest_version"))
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                        {
                            self.upgrade_gate.latest_client_version = Some(lat_v.to_string());
                            self.sync_status.latest_client_version = Some(lat_v.to_string());
                        }
                        if let Some(ua) = det.get("update_available").and_then(|v| v.as_bool()) {
                            self.upgrade_gate.update_available = ua;
                            self.sync_status.update_available = ua;
                        }
                    }
                } else if code == "DEVICE_REVOKED" {
                    self.device_revoked = true;
                } else if code == "SHRED_PENDING_CONFIRM"
                    && let Some(cnt) = details
                        .as_ref()
                        .and_then(|d| d.get("pending_confirm_count"))
                        .and_then(|v| v.as_u64())
                {
                    let count = cnt as usize;
                    self.trash_pending_confirm = count;
                    self.sync_status.trash.pending_confirm_count = count;
                }
                let effective_message = message
                    .or_else(|| {
                        details
                            .as_ref()
                            .and_then(|d| d.get("message").and_then(|v| v.as_str()).map(ToString::to_string))
                    })
                    .unwrap_or_default();
                effects.push(SyncEffect::AlertBanner {
                    code,
                    message: effective_message,
                    details,
                });
            }
            LocalWsFrame::Other => {}
        }
        effects
    }
}
