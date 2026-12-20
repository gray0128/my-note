use super::*;

impl LocalStore {
    pub fn list_trash(&self) -> Result<Vec<TrashItemDto>, CoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT b.id, b.buffer_id, buf.name, b.is_locked, COALESCE(b.deleted_at_ms, b.updated_at_ms)
                 FROM blocks b JOIN buffers buf ON b.buffer_id = buf.id
                 WHERE b.state = 'TRASHED'
                 ORDER BY b.deleted_at_ms DESC, b.id ASC",
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query trash"))?;
        let rows: Vec<(String, String, String, i64, i64)> = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map trash"))?
            .filter_map(Result::ok)
            .collect();

        let mut out = Vec::with_capacity(rows.len());
        for (id, buffer_id, buffer_name, is_locked_i, deleted_at_ms) in rows {
            let (dev, actor): (String, String) = self
                .conn
                .query_row(
                    "SELECT device_id, actor FROM block_leaves WHERE block_id = ?1 ORDER BY hlc DESC LIMIT 1",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap_or_else(|_| (self.device_id.to_string(), "human".to_string()));
            // Trashed blocks have no live leaves so blocks.is_locked is 0; inspect latest content op tier.
            let is_locked = if is_locked_i != 0 {
                true
            } else {
                self.conn
                    .query_row(
                        "SELECT op_id, device_id, key_id, smk_kid, envelope
                         FROM sync_ops
                         WHERE entity_type = 'block' AND entity_id = ?1 AND key_id IS NOT NULL
                         ORDER BY hlc DESC LIMIT 1",
                        [&id],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, Option<String>>(2)?,
                                r.get::<_, String>(3)?,
                                r.get::<_, Vec<u8>>(4)?,
                            ))
                        },
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .and_then(|(oid_s, dev_s, kid_s, smk_s, env)| {
                        let oid = OpId::parse(&oid_s).ok()?;
                        let d = DeviceId::parse(dev_s).ok()?;
                        let kid = kid_s.as_deref().and_then(|s| KeyId::parse(s).ok());
                        let skid = SmkKid::parse(&smk_s).ok()?;
                        let smk = self.smks.get(&skid)?;
                        let inner = decrypt_mns1(skid, smk, oid, &d, kid, &env).ok()?;
                        match inner.body {
                            OpBodyV1::BlockContent { tier, .. } => Some(tier == 2),
                            _ => None,
                        }
                    })
                    .unwrap_or(false)
            };
            let (shred_state, shred_not_before_ms) = self.block_trash_shred_status(&id);
            out.push(TrashItemDto {
                id,
                buffer_id,
                buffer_name,
                is_locked,
                preview: None,
                deleted_at_ms,
                deleted_by_device: dev,
                actor,
                shred_not_before_ms,
                shred_state,
            });
        }
        // `.ael/system.k`: sort by `shred_not_before_ms` ASC NULLS LAST
        out.sort_by(|a, b| match (a.shred_not_before_ms, b.shred_not_before_ms) {
            (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.id.cmp(&b.id)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => b
                .deleted_at_ms
                .cmp(&a.deleted_at_ms)
                .then_with(|| a.id.cmp(&b.id)),
        });
        Ok(out)
    }

    pub fn restore_trash(&mut self, block_id_str: &str, actor: &str) -> Result<WriteReceipt, CoreError> {
        let blk_id = BlockId::parse(block_id_str)?;
        self.check_bootstrap_gate(EntityType::Block, &blk_id.to_string(), OpType::Update)?;
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT state, buffer_id FROM blocks WHERE id = ?1",
                [blk_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query trash block"))?;
        let orig_buf_id = match row.as_ref().map(|(s, b)| (s.as_str(), b.as_str())) {
            Some(("TRASHED", buf_s)) => BufferId::parse(buf_s)?,
            Some(("SHREDDED", _)) => {
                return Err(CoreError::new(
                    ErrorCode::KeyShredded,
                    format!("block '{block_id_str}' has already been shredded"),
                    "Cannot restore a shredded block",
                ));
            }
            _ => {
                return Err(CoreError::new(
                    ErrorCode::NotFound,
                    format!("block '{block_id_str}' is not in the recycle bin"),
                    "Run 'mynote trash ls' to inspect blocks in the recycle bin",
                ));
            }
        };

        // Recover pre-deletion content from the latest non-tombstone op in sync_ops
        let decoded = self.load_entity_decoded_ops(EntityType::Block, &blk_id.to_string())?;
        let last_content_op = decoded
            .iter()
            .rev()
            .find(|d| matches!(d.inner.body, OpBodyV1::BlockContent { .. }))
            .ok_or_else(|| {
                CoreError::new(
                    ErrorCode::KeyShredded,
                    "no recoverable content op found",
                    "Key may be shredded",
                )
            })?;

        let (key_id, mnb1) = match &last_content_op.inner.body {
            OpBodyV1::BlockContent {
                key_id,
                mnb1,
                tier: 1,
                ..
            } => (*key_id, mnb1.as_slice()),
            OpBodyV1::BlockContent { tier: 2, .. } => {
                return Err(CoreError::new(
                    ErrorCode::BlockLocked,
                    "restoring a locked block requires Vault unlock in UI/TTY",
                    "Unlock Vault in desktop UI before restoring this block",
                ));
            }
            _ => {
                return Err(CoreError::new(
                    ErrorCode::IntegrityError,
                    "unsupported or corrupted block content tier in op history",
                    "Inspect block history or restore from backup",
                ));
            }
        };
        if self.is_key_executed(&key_id) {
            return Err(CoreError::new(
                ErrorCode::KeyShredded,
                format!("key {key_id} has already been shredded"),
                "Cannot restore a shredded block",
            ));
        }
        let bdek = self.unwrap_tier1_bdek(key_id)?;
        let restored_pt = decrypt_mnb1(blk_id.as_bytes(), last_content_op.op_id, key_id, &bdek, mnb1)?;

        let receipt = self.with_savepoint("restore_trash", |this| {
            let rehomed_buf_id = this.ensure_parent_buffer_active_for_restore(orig_buf_id, actor)?;

            // Cancel active shred marks ONLY for the restored content key_id (M3: never cancel
            // intentionally retired keys from earlier LOCK / purge_block_history!).
            this.cancel_local_shred_marks_for_keys(&[key_id])?;

            let parents = this.current_entity_leaves(EntityType::Block, &blk_id.to_string())?;
            let now = now_ms();
            let op_id = OpId::from_ulid(this.ulid_gen.next(now, rand_bytes::<10>()?));
            let hlc = this.hlc_clock.tick(now);
            let smk_kid = this.current_smk_kid;
            let smk = this.current_smk()?.clone();

            let new_mnb1 = encrypt_mnb1(
                blk_id.as_bytes(),
                op_id,
                key_id,
                &bdek,
                &restored_pt,
                rand_bytes::<24>()?,
            )?;
            let inner = InnerOpV1 {
                v: 1,
                entity_type: EntityType::Block,
                entity_id: blk_id.to_string(),
                op_type: OpType::Update,
                parent_op_ids: parents.clone(),
                hlc: hlc.clone(),
                actor: actor.to_string(),
                body: OpBodyV1::BlockContent {
                    buffer_id: rehomed_buf_id,
                    position: None,
                    lang: None,
                    public_hint: None,
                    tier: 1,
                    key_id,
                    mnb1: new_mnb1,
                },
            };
            let mns1 = encrypt_mns1(smk_kid, &smk, op_id, &this.device_id, &inner, rand_bytes::<24>()?)?;
            this.insert_sync_op(
                op_id,
                None,
                EntityType::Block,
                &blk_id.to_string(),
                &parents,
                OpType::Update,
                &hlc,
                actor,
                Some(key_id),
                smk_kid,
                &mns1,
                now as i64,
            )?;
            let mat = this.rematerialize_block(blk_id)?;
            Ok(WriteReceipt {
                block_id: mat.id.to_string(),
                op_id: op_id.to_string(),
                head_op_ids: mat.head_op_ids().into_iter().map(|o| o.to_string()).collect(),
                buffer_id: mat.buffer_id.to_string(),
                idempotent_replay: None,
            })
        })?;
        self.refresh_mirror()?;

        Ok(receipt)
    }

    pub fn block_history(&self, block_id_str: &str, limit: usize) -> Result<Vec<HistoryEntryDto>, CoreError> {
        let blk_id = BlockId::parse(block_id_str)?;
        let mut decoded = self.load_entity_decoded_ops(EntityType::Block, &blk_id.to_string())?;
        if decoded.is_empty() {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("block '{block_id_str}' not found"),
                "Check block ID",
            ));
        }
        decoded.sort_by(|a, b| {
            (b.inner.hlc.canonical_string(), b.op_id).cmp(&(a.inner.hlc.canonical_string(), a.op_id))
        });
        let kt = self.load_key_table()?;
        let out: Vec<HistoryEntryDto> = decoded
            .into_iter()
            .take(limit)
            .map(|d| {
                let (has_content, is_locked, key_id_opt) = match &d.inner.body {
                    OpBodyV1::BlockContent { tier, key_id, .. } => (true, *tier == 2, Some(*key_id)),
                    _ => (false, false, d.inner.key_id()),
                };
                let shredded = key_id_opt.is_some_and(|k| kt.is_shredded(&k) || self.is_key_executed(&k));
                let content_available =
                    has_content && !shredded && key_id_opt.is_some_and(|k| kt.is_key_available(&k));
                HistoryEntryDto {
                    op_id: d.op_id.to_string(),
                    op_type: op_type_str(d.inner.op_type).to_string(),
                    hlc: d.inner.hlc.canonical_string(),
                    device_id: d.device_id.to_string(),
                    actor: d.inner.actor,
                    content_available,
                    has_content,
                    is_locked,
                    shredded,
                    key_id: key_id_opt.map(|k| k.to_string()),
                    created_at_ms: d.created_at_ms,
                }
            })
            .collect();
        Ok(out)
    }

    /// Resolve a revert target op (by explicit `to_op` or `undo_actor`) while enforcing single-leaf
    /// conflict refusal (`CONFLICT_PRESENT`) and strict fail-closed handling of shredded targets
    /// (`KEY_SHREDDED` — never skipping past a shredded predecessor).
    pub fn resolve_revert_target(
        &self,
        block_id_str: &str,
        to_op: Option<&str>,
        undo_actor: Option<&str>,
    ) -> Result<ResolvedRevertTarget, CoreError> {
        if to_op.is_none() && undo_actor.is_none() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "specify either --to-op <op_id> or --undo-actor <actor>",
                format!("Run 'mynote block history {block_id_str} --json' to list historical ops"),
            ));
        }
        if to_op.is_some() && undo_actor.is_some() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "specify either --to-op or --undo-actor, not both",
                "Pass only one revert selector",
            ));
        }
        let detail = self.get_block(block_id_str)?;
        if detail.has_conflict {
            return Err(CoreError::new(
                ErrorCode::ConflictPresent,
                format!("block '{block_id_str}' has multiple leaves; merge before reverting"),
                format!("Run 'mynote block get {block_id_str} --json' first"),
            ));
        }
        let history = self.block_history(block_id_str, usize::MAX)?;
        let (target, skipped_actor_ops) = if let Some(op_s) = to_op {
            let target_op_id = OpId::parse(op_s)?;
            let target_str = target_op_id.to_string();
            let entry = history
                .into_iter()
                .find(|e| e.op_id == target_str)
                .ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::NotFound,
                        format!("op '{op_s}' not found in block '{block_id_str}'"),
                        format!("Run 'mynote block history {block_id_str} --json'"),
                    )
                })?;
            if !entry.has_content {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("op '{op_s}' has no block content (op_type={})", entry.op_type),
                    "Choose a CREATE, UPDATE, LOCK, UNLOCK, or RESOLVE op_id",
                ));
            }
            if entry.shredded {
                return Err(CoreError::new(
                    ErrorCode::KeyShredded,
                    format!("op '{op_s}' cannot be restored because its key was permanently shredded"),
                    "Shredded historical versions cannot be recovered",
                ));
            }
            if !entry.content_available {
                return Err(CoreError::new(
                    ErrorCode::KeyMissing,
                    format!("key for op '{op_s}' is not available locally"),
                    "Run 'mynote sync pull' or 'mynote keyring unlock'",
                ));
            }
            (entry, 0usize)
        } else {
            let bad_actor = undo_actor.expect("checked above");
            let mut skipped_actor_ops = 0usize;
            let mut found: Option<HistoryEntryDto> = None;
            for entry in history {
                if !entry.has_content {
                    continue;
                }
                if entry.actor == bad_actor {
                    skipped_actor_ops += 1;
                    continue;
                }
                found = Some(entry);
                break;
            }
            let entry = found.ok_or_else(|| {
                CoreError::new(
                    ErrorCode::NotFound,
                    format!("no earlier version authored outside actor '{bad_actor}'"),
                    format!("Run 'mynote block history {block_id_str} --json' to pick an op_id explicitly"),
                )
            })?;
            if entry.shredded {
                return Err(CoreError::new(
                    ErrorCode::KeyShredded,
                    format!(
                        "target version '{}' (actor '{}') cannot be restored because its key was permanently shredded",
                        entry.op_id, entry.actor
                    ),
                    "Shredded historical versions cannot be recovered",
                ));
            }
            if !entry.content_available {
                return Err(CoreError::new(
                    ErrorCode::KeyMissing,
                    format!(
                        "key for target version '{}' is not available locally",
                        entry.op_id
                    ),
                    "Run 'mynote sync pull' or 'mynote keyring unlock'",
                ));
            }
            (entry, skipped_actor_ops)
        };

        Ok(ResolvedRevertTarget {
            detail,
            target,
            skipped_actor_ops,
        })
    }

    /// Preview a revert operation without mutating SQLite (`--dry-run`).
    /// Never exposes plaintext for locked blocks or Tier 2 historical versions (`SEC-03`).
    pub fn preview_revert_block(
        &self,
        block_id_str: &str,
        to_op: Option<&str>,
        undo_actor: Option<&str>,
    ) -> Result<RevertPreviewDto, CoreError> {
        let resolved = self.resolve_revert_target(block_id_str, to_op, undo_actor)?;
        let is_locked = resolved.target.is_locked || resolved.detail.is_locked;
        let preview = if is_locked {
            None
        } else {
            let hist_op = self.get_block_history_op_for_daemon(block_id_str, &resolved.target.op_id)?;
            hist_op.content.map(|pt| truncate_preview(&pt, 240))
        };
        let current_head_op_id = resolved
            .detail
            .display_op_id
            .clone()
            .or_else(|| resolved.detail.head_op_ids.first().cloned());

        Ok(RevertPreviewDto {
            dry_run: true,
            block_id: resolved.detail.id,
            current_head_op_id,
            target_op_id: resolved.target.op_id,
            target_actor: resolved.target.actor,
            target_hlc: resolved.target.hlc,
            target_op_type: resolved.target.op_type,
            skipped_actor_ops: resolved.skipped_actor_ops,
            is_locked,
            preview,
        })
    }

    pub fn revert_block(
        &mut self,
        block_id_str: &str,
        to_op_id_str: &str,
        actor: &str,
    ) -> Result<WriteReceipt, CoreError> {
        let detail = self.get_block(block_id_str)?;
        self.check_bootstrap_gate(EntityType::Block, &detail.id, OpType::Update)?;
        if detail.has_conflict {
            return Err(CoreError::new(
                ErrorCode::ConflictPresent,
                format!("block '{block_id_str}' has multiple leaves; merge before reverting"),
                format!("Run 'mynote block get {block_id_str} --json' first"),
            ));
        }
        let blk_id = BlockId::parse(block_id_str)?;
        let target_op_id = OpId::parse(to_op_id_str)?;
        let decoded = self.load_entity_decoded_ops(EntityType::Block, &blk_id.to_string())?;
        let target = decoded.iter().find(|d| d.op_id == target_op_id).ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("op '{to_op_id_str}' not found in block '{block_id_str}'"),
                format!("Run 'mynote block history {block_id_str} --json'"),
            )
        })?;
        let (tier, key_id, mnb1) = match &target.inner.body {
            OpBodyV1::BlockContent {
                tier, key_id, mnb1, ..
            } => (*tier, *key_id, mnb1.as_slice()),
            _ => {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "target op has no block content",
                    "Choose a CREATE/UPDATE op_id",
                ));
            }
        };
        if self.is_key_executed(&key_id) {
            return Err(CoreError::new(
                ErrorCode::KeyShredded,
                format!("key {key_id} for op '{to_op_id_str}' has been permanently shredded"),
                "Shredded historical versions cannot be recovered",
            ));
        }
        if tier == 2 {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                "cannot revert locked op without Vault unlock",
                "Unlock in UI",
            ));
        }
        if tier != 1 {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                format!("unsupported block content tier {tier} in op '{to_op_id_str}'"),
                "Inspect block history or restore from backup",
            ));
        }
        let bdek = self.unwrap_tier1_bdek(key_id)?;
        let pt = decrypt_mnb1(blk_id.as_bytes(), target_op_id, key_id, &bdek, mnb1)?;
        self.update_block(block_id_str, &pt, &detail.head_op_ids, false, actor)
    }

    pub(super) fn find_active_block_key(&self, blk_id: BlockId) -> Result<KeyId, CoreError> {
        let key_str: Option<String> = self
            .conn
            .query_row(
                "SELECT key_id FROM block_keys WHERE block_id = ?1 AND tier = 1 AND key_record IS NOT NULL ORDER BY created_at_ms DESC LIMIT 1",
                [blk_id.to_string()],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query block key"))?;
        match key_str {
            Some(s) => KeyId::parse(&s),
            None => Err(CoreError::new(
                ErrorCode::KeyMissing,
                format!("no active Tier 1 BDEK found for block {blk_id}"),
                "Run 'mynote sync pull'",
            )),
        }
    }
}
