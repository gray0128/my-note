use super::*;

impl LocalStore {
    pub fn resolve_buffer_id(&self, selector: &str) -> Result<BufferId, CoreError> {
        if let Ok(id) = BufferId::parse(selector) {
            let exists: Option<String> = self
                .conn
                .query_row(
                    "SELECT id FROM buffers WHERE id = ?1 AND state = 'ACTIVE'",
                    [id.to_string()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "resolve buffer"))?;
            if exists.is_some() {
                return Ok(id);
            }
        }
        let found: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM buffers WHERE name = ?1 AND state = 'ACTIVE' ORDER BY position COLLATE BINARY ASC, id ASC LIMIT 1",
                [selector],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "resolve buffer by name"))?;
        match found {
            Some(id_s) => BufferId::parse(&id_s),
            None => Err(CoreError::new(
                ErrorCode::NotFound,
                format!("buffer '{selector}' not found"),
                "Run 'mynote buf ls' to view active buffers, or create one with 'mynote buf create <name>'",
            )),
        }
    }

    pub fn resolve_or_create_plugin_buffer(
        &mut self,
        selector: &str,
        forced_actor: &str,
    ) -> Result<(BufferId, bool), CoreError> {
        let trimmed = selector.trim();
        if trimmed.is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "plugin target buffer name cannot be empty",
                "Provide a non-empty buffer name (1..=64 characters)",
            ));
        }
        if trimmed.chars().count() > 64 {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "plugin target buffer name '{}' exceeds 64 characters",
                    truncate_preview(trimmed, 32)
                ),
                "Use a buffer name of at most 64 characters",
            ));
        }
        if trimmed.chars().any(|c| c.is_control()) {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "plugin target buffer name cannot contain control characters",
                "Remove control characters from the buffer name",
            ));
        }
        if let Ok(existing_id) = self.resolve_buffer_id(trimmed) {
            return Ok((existing_id, false));
        }
        if BufferId::parse(trimmed).is_ok() {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("buffer '{trimmed}' not found"),
                "Run 'mynote buf ls' to view active buffers",
            ));
        }
        let created = self.create_buffer(trimmed, None, forced_actor)?;
        let new_id = BufferId::parse(&created.id)?;
        Ok((new_id, true))
    }

    pub(super) fn active_block_count_for_buffer(&self, buffer_id: BufferId) -> Result<usize, CoreError> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM blocks WHERE buffer_id = ?1 AND state = 'ACTIVE'",
                [buffer_id.to_string()],
                |r| r.get(0),
            )
            .map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "count active blocks in buffer",
                )
            })?;
        Ok(count.max(0) as usize)
    }

    pub fn list_buffers(&self) -> Result<Vec<BufferDto>, CoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT b.id, b.name, b.position, b.updated_at_ms,
                        (SELECT COUNT(*) FROM blocks blk WHERE blk.buffer_id = b.id AND blk.state = 'ACTIVE')
                 FROM buffers b
                 WHERE b.state = 'ACTIVE'
                 ORDER BY b.position COLLATE BINARY ASC, b.id ASC",
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "list buffers"))?;
        let rows = stmt
            .query_map([], |r| {
                let count: i64 = r.get(4)?;
                Ok(BufferDto {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    position: r.get(2)?,
                    updated_at_ms: r.get(3)?,
                    block_count: Some(count.max(0) as usize),
                })
            })
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map buffers"))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "read buffer"))?);
        }
        Ok(out)
    }

    pub(super) fn compute_buffer_position(
        &self,
        moving_id: BufferId,
        after_selector: Option<&str>,
        before_selector: Option<&str>,
    ) -> Result<String, CoreError> {
        let after_id = match after_selector {
            Some(raw) => {
                if raw.trim().is_empty() {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        "after buffer selector cannot be empty",
                        "Provide a non-empty buffer name or ULID for --after / after_id",
                    ));
                }
                Some(self.resolve_buffer_id(raw)?)
            }
            None => None,
        };
        let before_id = match before_selector {
            Some(raw) => {
                if raw.trim().is_empty() {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        "before buffer selector cannot be empty",
                        "Provide a non-empty buffer name or ULID for --before / before_id",
                    ));
                }
                Some(self.resolve_buffer_id(raw)?)
            }
            None => None,
        };
        if after_id == Some(moving_id) || before_id == Some(moving_id) {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "cannot position a buffer relative to itself",
                "Choose a different neighbor buffer for --after / --before",
            ));
        }

        let moving_str = moving_id.to_string();
        let rows: Vec<(String, String)> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, position FROM buffers
                     WHERE state = 'ACTIVE' AND id != ?1
                     ORDER BY position COLLATE BINARY ASC, id ASC",
                )
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query buffer positions")
                })?;
            let mapped = stmt
                .query_map([&moving_str], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map buffer positions")
                })?;
            let mut out = Vec::new();
            for r in mapped {
                out.push(r.map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "read buffer position")
                })?);
            }
            out
        };

        let find_idx = |target: BufferId, label: &str| -> Result<usize, CoreError> {
            let s = target.to_string();
            rows.iter().position(|(id, _)| id == &s).ok_or_else(|| {
                CoreError::new(
                    ErrorCode::NotFound,
                    format!("buffer '{s}' not found"),
                    format!("Check {label} buffer ID"),
                )
            })
        };

        let (prev, next_idx) = match (after_id, before_id) {
            (Some(aid), None) => {
                let idx = find_idx(aid, "--after")?;
                (
                    Some(rows[idx].1.as_str()),
                    (idx + 1 < rows.len()).then_some(idx + 1),
                )
            }
            (None, Some(bid)) => {
                let idx = find_idx(bid, "--before")?;
                (idx.checked_sub(1).map(|i| rows[i].1.as_str()), Some(idx))
            }
            (Some(aid), Some(bid)) => {
                let idx_a = find_idx(aid, "--after")?;
                let idx_b = find_idx(bid, "--before")?;
                if idx_a >= idx_b {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        "invalid buffer bounds: --after buffer must precede --before buffer",
                        "Pass an --after buffer ordered strictly before --before",
                    ));
                }
                (Some(rows[idx_a].1.as_str()), Some(idx_b))
            }
            (None, None) => {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "at least one of --after or --before is required",
                    "Specify --after <buf> and/or --before <buf>",
                ));
            }
        };

        let next = match (prev, next_idx) {
            (Some(p), Some(n_idx)) => {
                let n = rows[n_idx].1.as_str();
                if p == n {
                    rows[n_idx + 1..]
                        .iter()
                        .find(|(_, cand)| cand.as_str() > p)
                        .map(|(_, cand)| cand.as_str())
                } else {
                    Some(n)
                }
            }
            (_, Some(n_idx)) => Some(rows[n_idx].1.as_str()),
            (_, None) => None,
        };

        fractional_index::between(prev, next, rand_bytes::<4>()?)
    }

    pub fn create_buffer(
        &mut self,
        name: &str,
        after_id: Option<&str>,
        actor: &str,
    ) -> Result<BufferDto, CoreError> {
        if name.trim().is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "buffer name cannot be empty",
                "Provide a non-empty buffer name",
            ));
        }
        let existing = self.list_buffers()?;
        let (prev, next) = match after_id {
            Some(aid) => {
                let idx = existing
                    .iter()
                    .position(|b| b.id == aid || b.name == aid)
                    .ok_or_else(|| {
                        CoreError::new(
                            ErrorCode::NotFound,
                            format!("buffer '{aid}' not found"),
                            "Check --after ID",
                        )
                    })?;
                (
                    Some(existing[idx].position.as_str()),
                    existing.get(idx + 1).map(|b| b.position.as_str()),
                )
            }
            None => (existing.last().map(|b| b.position.as_str()), None),
        };
        let pos = fractional_index::between(prev, next, rand_bytes::<4>()?)?;
        let now = now_ms();
        let buf_id = BufferId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let op_id = OpId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let key_id = KeyId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let bdek = Zeroizing::new(rand_bytes::<32>()?);
        let hlc = self.hlc_clock.tick(now);
        let keyring_gen = self.current_keyring()?.keyring_gen;
        let smk_kid = self.current_smk_kid;
        let smk = self.current_smk()?.clone();

        let name_mnb1 = encrypt_mnb1(buf_id.as_bytes(), op_id, key_id, &bdek, name, rand_bytes::<24>()?)?;
        let krec = KeyRecordV1 {
            v: 1,
            key_id,
            block_id: buf_id.0,
            tier: 1,
            created_hlc: hlc.canonical_string(),
            created_by: self.device_id.clone(),
            bdek: bdek.to_vec(),
        };
        let mnr1 = encrypt_mnr1(smk_kid, &smk, keyring_gen, &krec, rand_bytes::<24>()?)?;
        let inner = InnerOpV1 {
            v: 1,
            entity_type: EntityType::Buffer,
            entity_id: buf_id.to_string(),
            op_type: OpType::Create,
            parent_op_ids: vec![],
            hlc: hlc.clone(),
            actor: actor.to_string(),
            body: OpBodyV1::BufferMeta {
                key_id,
                name_mnb1: Some(name_mnb1),
                position: Some(pos),
            },
        };
        let mns1 = encrypt_mns1(smk_kid, &smk, op_id, &self.device_id, &inner, rand_bytes::<24>()?)?;

        self.conn
            .execute(
                "INSERT INTO block_keys (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                 VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, 0)",
                params![
                    key_id.to_string(),
                    buf_id.to_string(),
                    keyring_gen as i64,
                    mnr1,
                    hlc.canonical_string(),
                    now as i64,
                ],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert buffer key"))?;
        self.insert_sync_op(
            op_id,
            None,
            EntityType::Buffer,
            &buf_id.to_string(),
            &[],
            OpType::Create,
            &hlc,
            actor,
            Some(key_id),
            smk_kid,
            &mns1,
            now as i64,
        )?;
        let mat = self.rematerialize_buffer(buf_id)?;
        self.refresh_mirror()?;
        Ok(BufferDto {
            id: mat.id.to_string(),
            name: mat.name,
            position: mat.position,
            updated_at_ms: mat.updated_at_ms,
            block_count: Some(0),
        })
    }

    pub fn update_buffer(
        &mut self,
        selector: &str,
        patch: BufferPatch<'_>,
        actor: &str,
    ) -> Result<BufferDto, CoreError> {
        if patch.name.is_none() && patch.after_id.is_none() && patch.before_id.is_none() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "at least one of name, after_id, or before_id is required",
                "Provide a new name and/or target position (--after / --before)",
            ));
        }
        if let Some(raw_name) = patch.name {
            if raw_name.trim().is_empty() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "buffer name cannot be empty",
                    "Provide a non-empty buffer name",
                ));
            }
        }
        let buf_id = self.resolve_buffer_id(selector)?;
        self.check_bootstrap_gate(EntityType::Buffer, &buf_id.to_string(), OpType::Update)?;
        let new_pos = if patch.after_id.is_some() || patch.before_id.is_some() {
            Some(self.compute_buffer_position(buf_id, patch.after_id, patch.before_id)?)
        } else {
            None
        };
        let key_str: String = self
            .conn
            .query_row(
                "SELECT key_id FROM buffers WHERE id = ?1",
                [buf_id.to_string()],
                |r| r.get(0),
            )
            .map_err(|e| CoreError::new(ErrorCode::NotFound, e.to_string(), "Buffer not found"))?;
        let key_id = KeyId::parse(&key_str)?;
        let mat = self.with_savepoint("update_buffer", |this| {
            this.emit_buffer_update_op(buf_id, key_id, patch.name, new_pos, actor)
        })?;
        self.refresh_mirror()?;
        let block_count = self.active_block_count_for_buffer(buf_id)?;
        Ok(BufferDto {
            id: mat.id.to_string(),
            name: mat.name,
            position: mat.position,
            updated_at_ms: mat.updated_at_ms,
            block_count: Some(block_count),
        })
    }

    pub(super) fn emit_buffer_update_op(
        &mut self,
        buf_id: BufferId,
        key_id: KeyId,
        new_name: Option<&str>,
        position: Option<String>,
        actor: &str,
    ) -> Result<MaterializedBuffer, CoreError> {
        let bdek_opt = match new_name {
            Some(_) => Some(self.unwrap_tier1_bdek(key_id)?),
            None => None,
        };
        let now = now_ms();
        let op_id = OpId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let hlc = self.hlc_clock.tick(now);
        let smk_kid = self.current_smk_kid;
        let smk = self.current_smk()?.clone();
        let parents = self.current_entity_leaves(EntityType::Buffer, &buf_id.to_string())?;
        let name_mnb1 = match (new_name, bdek_opt) {
            (Some(name), Some(bdek)) => Some(encrypt_mnb1(
                buf_id.as_bytes(),
                op_id,
                key_id,
                &bdek,
                name,
                rand_bytes::<24>()?,
            )?),
            _ => None,
        };
        let inner = InnerOpV1 {
            v: 1,
            entity_type: EntityType::Buffer,
            entity_id: buf_id.to_string(),
            op_type: OpType::Update,
            parent_op_ids: parents.clone(),
            hlc: hlc.clone(),
            actor: actor.to_string(),
            body: OpBodyV1::BufferMeta {
                key_id,
                name_mnb1,
                position,
            },
        };
        let mns1 = encrypt_mns1(smk_kid, &smk, op_id, &self.device_id, &inner, rand_bytes::<24>()?)?;
        self.insert_sync_op(
            op_id,
            None,
            EntityType::Buffer,
            &buf_id.to_string(),
            &parents,
            OpType::Update,
            &hlc,
            actor,
            Some(key_id),
            smk_kid,
            &mns1,
            now as i64,
        )?;
        self.rematerialize_buffer(buf_id)
    }

    pub fn rename_buffer(
        &mut self,
        selector: &str,
        new_name: &str,
        actor: &str,
    ) -> Result<BufferDto, CoreError> {
        self.update_buffer(
            selector,
            BufferPatch {
                name: Some(new_name),
                after_id: None,
                before_id: None,
            },
            actor,
        )
    }

    pub fn move_buffer(
        &mut self,
        selector: &str,
        after_id: Option<&str>,
        before_id: Option<&str>,
        actor: &str,
    ) -> Result<BufferDto, CoreError> {
        if after_id.is_none() && before_id.is_none() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "at least one of --after or --before is required",
                "Specify --after <buf> and/or --before <buf>",
            ));
        }
        self.update_buffer(
            selector,
            BufferPatch {
                name: None,
                after_id,
                before_id,
            },
            actor,
        )
    }

    pub fn delete_buffer(&mut self, selector: &str, actor: &str) -> Result<BufferDto, CoreError> {
        let buf_id = self.resolve_buffer_id(selector)?;
        let active_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM buffers WHERE state = 'ACTIVE'", [], |r| {
                r.get(0)
            })
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "count active buffers"))?;
        if active_count <= 1 {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "cannot delete the last active buffer",
                "Create another buffer before deleting this one",
            ));
        }
        self.check_bootstrap_gate(EntityType::Buffer, &buf_id.to_string(), OpType::Delete)?;

        let mat = self.with_savepoint("delete_buffer", |this| {
            let child_ids: Vec<String> = {
                let mut stmt = this
                    .conn
                    .prepare("SELECT id FROM blocks WHERE buffer_id = ?1 AND state = 'ACTIVE'")
                    .map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query child blocks")
                    })?;
                let rows: Vec<String> = stmt
                    .query_map([buf_id.to_string()], |r| r.get(0))
                    .map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map child blocks")
                    })?
                    .filter_map(Result::ok)
                    .collect();
                rows
            };
            for cid in child_ids {
                this.delete_block(&cid, None, actor)?;
            }

            let now = now_ms();
            let op_id = OpId::from_ulid(this.ulid_gen.next(now, rand_bytes::<10>()?));
            let hlc = this.hlc_clock.tick(now);
            let smk_kid = this.current_smk_kid;
            let smk = this.current_smk()?.clone();
            let parents = this.current_entity_leaves(EntityType::Buffer, &buf_id.to_string())?;
            let inner = InnerOpV1 {
                v: 1,
                entity_type: EntityType::Buffer,
                entity_id: buf_id.to_string(),
                op_type: OpType::Delete,
                parent_op_ids: parents.clone(),
                hlc: hlc.clone(),
                actor: actor.to_string(),
                body: OpBodyV1::Tombstone {
                    deleted_at_ms: now as i64,
                },
            };
            let mns1 = encrypt_mns1(smk_kid, &smk, op_id, &this.device_id, &inner, rand_bytes::<24>()?)?;
            this.insert_sync_op(
                op_id,
                None,
                EntityType::Buffer,
                &buf_id.to_string(),
                &parents,
                OpType::Delete,
                &hlc,
                actor,
                None,
                smk_kid,
                &mns1,
                now as i64,
            )?;
            let mat = this.rematerialize_buffer(buf_id)?;
            if this.key_self_check()?.0 {
                let buf_keys =
                    this.collect_entity_unshredded_key_ids(EntityType::Buffer, &buf_id.to_string())?;
                let _ = this.queue_local_shred_marks(
                    &buf_keys,
                    mynote_core::vault::T_GRACE_DEFAULT_MS,
                    now as i64,
                );
            }
            Ok(mat)
        })?;
        self.refresh_mirror()?;
        Ok(BufferDto {
            id: mat.id.to_string(),
            name: mat.name,
            position: mat.position,
            updated_at_ms: mat.updated_at_ms,
            block_count: Some(0),
        })
    }

    pub(super) fn ensure_parent_buffer_active_for_restore(
        &mut self,
        buf_id: BufferId,
        actor: &str,
    ) -> Result<Option<BufferId>, CoreError> {
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT state, key_id FROM buffers WHERE id = ?1",
                [buf_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query parent buffer"))?;

        if let Some((state, key_str)) = row {
            if state == "ACTIVE" {
                return Ok(None);
            }
            if state == "TRASHED" {
                let buf_key_id = KeyId::parse(&key_str)?;
                if !self.is_key_executed(&buf_key_id) {
                    self.check_bootstrap_gate(EntityType::Buffer, &buf_id.to_string(), OpType::Update)?;
                    self.cancel_local_shred_marks_for_keys(&[buf_key_id])?;
                    self.emit_buffer_update_op(buf_id, buf_key_id, None, None, actor)?;
                    return Ok(None);
                }
            }
        }

        let active_buffers = self.list_buffers()?;
        let fallback_id = if let Some(first) = active_buffers.first() {
            BufferId::parse(&first.id)?
        } else {
            let created = self.create_buffer("scratch", None, actor)?;
            BufferId::parse(&created.id)?
        };
        Ok(Some(fallback_id))
    }
}
