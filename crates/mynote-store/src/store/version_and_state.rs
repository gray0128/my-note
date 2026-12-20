use super::*;

impl LocalStore {
    pub fn device_revoked_at_ms(&self) -> Option<i64> {
        self.get_local_meta("device_revoked_at_ms")
            .and_then(|s| s.parse::<i64>().ok())
    }

    pub fn is_device_revoked(&self) -> bool {
        self.device_revoked_at_ms().is_some()
    }

    /// Record desktop device revocation (`F-MT-04`):
    /// NEVER deletes SQLite tables, `clip_cache/`, or `mirror/`; erases only secret `device_token`
    /// while preserving `sync_url` / `last_sync_url` and setting `device_revoked_at_ms`.
    pub fn mark_device_revoked(&self, now_ms_val: i64) -> Result<(), CoreError> {
        let preserved_url = load_device_credentials(&self.data_dir)
            .ok()
            .flatten()
            .map(|c| c.sync_url.clone())
            .or_else(|| self.get_local_meta("sync_url"))
            .or_else(|| self.get_local_meta("last_sync_url"));
        delete_device_credentials(&self.data_dir);
        if let Some(url) = preserved_url.filter(|u| !u.trim().is_empty()) {
            self.set_local_meta("sync_url", &url)?;
            self.set_local_meta("last_sync_url", &url)?;
        }
        self.set_local_meta("device_revoked_at_ms", &now_ms_val.max(1).to_string())?;
        Ok(())
    }

    pub fn clear_device_revoked(&self) -> Result<(), CoreError> {
        self.conn
            .execute("DELETE FROM local_meta WHERE key = 'device_revoked_at_ms'", [])
            .map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "clear device_revoked_at_ms",
                )
            })?;
        Ok(())
    }

    pub fn remote_min_version(&self) -> Option<String> {
        self.get_local_meta("remote_min_version")
            .and_then(|s| mynote_core::normalize_semver(&s))
    }

    pub fn remote_latest_version(&self) -> Option<String> {
        self.get_local_meta("remote_latest_version")
            .and_then(|s| mynote_core::normalize_semver(&s))
    }

    pub fn is_upgrade_required_for(&self, current_version: &str) -> Option<String> {
        let req_min = self
            .get_local_meta("upgrade_required_min_version")
            .and_then(|s| mynote_core::normalize_semver(&s))?;
        if mynote_core::semver_cmp(&req_min, current_version) == Some(std::cmp::Ordering::Greater) {
            Some(req_min)
        } else {
            None
        }
    }

    pub fn is_upgrade_required(&self) -> Option<String> {
        self.is_upgrade_required_for(env!("CARGO_PKG_VERSION"))
    }

    pub fn is_update_available_for(&self, current_version: &str) -> bool {
        let latest_gt = self.remote_latest_version().is_some_and(|lat| {
            mynote_core::semver_cmp(&lat, current_version) == Some(std::cmp::Ordering::Greater)
        });
        latest_gt || self.is_upgrade_required_for(current_version).is_some()
    }

    pub fn is_update_available(&self) -> bool {
        self.is_update_available_for(env!("CARGO_PKG_VERSION"))
    }

    /// Persist piggybacked `x-mynote-min-version` and `x-mynote-latest-version` hints in `local_meta`
    /// without redundant SQLite writes when unchanged. If `min_version <= current_version`, automatically
    /// clears any stale `upgrade_required_min_version` gate.
    pub fn record_remote_version_hints(
        &self,
        min_version: Option<&str>,
        latest_version: Option<&str>,
    ) -> Result<(), CoreError> {
        self.record_remote_version_hints_for(min_version, latest_version, env!("CARGO_PKG_VERSION"))
    }

    pub fn record_remote_version_hints_for(
        &self,
        min_version: Option<&str>,
        latest_version: Option<&str>,
        current_version: &str,
    ) -> Result<(), CoreError> {
        if let Some(norm_min) = min_version.and_then(mynote_core::normalize_semver) {
            if self.get_local_meta("remote_min_version").as_deref() != Some(norm_min.as_str()) {
                self.set_local_meta("remote_min_version", &norm_min)?;
            }
            if mynote_core::semver_cmp(current_version, &norm_min)
                .is_some_and(|ord| ord != std::cmp::Ordering::Less)
            {
                let _ = self.clear_upgrade_required()?;
            }
        }
        if let Some(norm_latest) = latest_version.and_then(mynote_core::normalize_semver) {
            if self.get_local_meta("remote_latest_version").as_deref() != Some(norm_latest.as_str()) {
                self.set_local_meta("remote_latest_version", &norm_latest)?;
            }
        }
        Ok(())
    }

    /// Record D13 `426 CLIENT_UPGRADE_REQUIRED` gate in `local_meta` (`ADR-09`, D13).
    /// HARD INVARIANT: NEVER erases `device_token` or `DeviceCredentials`!
    pub fn mark_upgrade_required(&self, min_version: Option<&str>) -> Result<String, CoreError> {
        self.mark_upgrade_required_for(min_version, env!("CARGO_PKG_VERSION"))
    }

    pub fn mark_upgrade_required_for(
        &self,
        min_version: Option<&str>,
        current_version: &str,
    ) -> Result<String, CoreError> {
        let effective_min = min_version
            .and_then(mynote_core::normalize_semver)
            .filter(|m| mynote_core::semver_cmp(m, current_version) == Some(std::cmp::Ordering::Greater))
            .or_else(|| {
                self.remote_min_version().filter(|m| {
                    mynote_core::semver_cmp(m, current_version) == Some(std::cmp::Ordering::Greater)
                })
            })
            .unwrap_or_else(|| next_patch_semver_fallback(current_version));

        if self.get_local_meta("remote_min_version").as_deref() != Some(effective_min.as_str()) {
            self.set_local_meta("remote_min_version", &effective_min)?;
        }
        if self.get_local_meta("upgrade_required_min_version").as_deref() != Some(effective_min.as_str()) {
            self.set_local_meta("upgrade_required_min_version", &effective_min)?;
        }
        Ok(effective_min)
    }

    /// Automatically clear `upgrade_required_min_version` once `current_version >= upgrade_required_min_version`
    /// so upgrading the `mynote` binary and restarting immediately resumes sync without re-pairing.
    pub fn clear_satisfied_upgrade_gate(&self, current_version: &str) -> Result<bool, CoreError> {
        let Some(raw_min) = self.get_local_meta("upgrade_required_min_version") else {
            return Ok(false);
        };
        let should_clear = match mynote_core::normalize_semver(&raw_min) {
            Some(norm_min) => mynote_core::semver_cmp(current_version, &norm_min)
                .is_some_and(|ord| ord != std::cmp::Ordering::Less),
            None => true,
        };
        if should_clear {
            self.clear_upgrade_required()
        } else {
            Ok(false)
        }
    }

    pub fn clear_upgrade_required(&self) -> Result<bool, CoreError> {
        if self.get_local_meta("upgrade_required_min_version").is_none() {
            return Ok(false);
        }
        self.conn
            .execute(
                "DELETE FROM local_meta WHERE key = 'upgrade_required_min_version'",
                [],
            )
            .map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "clear upgrade_required_min_version",
                )
            })?;
        Ok(true)
    }

    /// `UnclaimedFresh` predicate (`F-MT-01`):
    /// true iff `sync_url IS NULL`, `device_revoked_at_ms IS NULL`, `blocks` == 0, `clip_items` == 0,
    /// `buffers` has at most the single initial `"scratch"` buffer, and `sync_ops` has at most that 1 buffer CREATE.
    pub fn is_unclaimed_fresh(&self) -> bool {
        if self.get_local_meta("sync_url").is_some()
            || self.is_device_revoked()
            || self.load_credentials().ok().flatten().is_some()
        {
            return false;
        }
        let block_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM blocks", [], |r| r.get(0))
            .unwrap_or(1);
        if block_count != 0 {
            return false;
        }
        let clip_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM clip_items", [], |r| r.get(0))
            .unwrap_or(1);
        if clip_count != 0 {
            return false;
        }
        let non_scratch_bufs: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM buffers WHERE name != 'scratch' OR state != 'ACTIVE'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(1);
        let total_bufs: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM buffers", [], |r| r.get(0))
            .unwrap_or(2);
        if non_scratch_bufs != 0 || total_bufs > 1 {
            return false;
        }
        let total_ops: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM sync_ops", [], |r| r.get(0))
            .unwrap_or(2);
        let non_buf_create_ops: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sync_ops WHERE entity_type != 'buffer' OR op_type != 'CREATE'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(1);
        total_ops <= 1 && non_buf_create_ops == 0
    }

    pub fn current_smks_for_pairing(&self) -> Vec<SmkGenerationBytes> {
        self.smks
            .iter()
            .map(|(kid, k)| SmkGenerationBytes {
                smk_kid: *kid,
                key: **k,
            })
            .collect()
    }

    /// Install refreshed SMK generations received via `mynote device claim` (`kind = "refresh"`).
    /// Permanently retains all prior generations and resets `last_seq` to 0 so any ops previously
    /// skipped under the newer SMK are re-pulled idempotently.
    pub fn install_refreshed_smks(&mut self, smks_in: &[SmkGenerationBytes]) -> Result<usize, CoreError> {
        let mut added = 0usize;
        for entry in smks_in {
            if !self.smks.contains_key(&entry.smk_kid) {
                added += 1;
            }
            self.smks.insert(entry.smk_kid, Zeroizing::new(entry.key));
            if entry.smk_kid > self.current_smk_kid {
                self.current_smk_kid = entry.smk_kid;
            }
        }
        Self::save_local_smks(
            &self.data_dir.join("smk_keyring.local.json"),
            self.current_smk_kid,
            &self.smks,
        )?;
        self.backfill_unknown_block_keys()?;
        self.set_local_meta("last_seq", "0")?;
        self.rematerialize_all()?;
        Ok(added)
    }

    pub fn last_hlc_string(&self) -> Option<String> {
        self.conn
            .query_row("SELECT MAX(hlc) FROM sync_ops", [], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    /// Full `BlockDetailDto` list for a buffer (used by `GET /v1/local/blocks?buffer_id=...`).
    pub fn list_blocks_detailed(&self, buffer_selector: &str) -> Result<Vec<BlockDetailDto>, CoreError> {
        let buf_id = self.resolve_buffer_id(buffer_selector)?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id FROM blocks WHERE state = 'ACTIVE' AND buffer_id = ?1
                 ORDER BY position COLLATE BINARY ASC, id ASC",
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query buffer blocks"))?;
        let ids: Vec<String> = stmt
            .query_map([buf_id.to_string()], |r| r.get(0))
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map block ids"))?
            .filter_map(Result::ok)
            .collect();
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push(self.get_block(&id)?);
        }
        Ok(out)
    }

    /// Resolve a multi-leaf block by keeping the exact plaintext of `keep_op_id`.
    pub fn resolve_block_keep(
        &mut self,
        block_id_str: &str,
        expected_heads: &[String],
        keep_op_id: &str,
        actor: &str,
    ) -> Result<WriteReceipt, CoreError> {
        let detail = self.get_block(block_id_str)?;
        self.check_bootstrap_gate(EntityType::Block, &detail.id, OpType::Resolve)?;
        if detail.is_locked {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                format!(
                    "block '{block_id_str}' is locked; resolve locked blocks in UI after unlocking Vault"
                ),
                "Unlock Vault in the desktop UI before resolving locked conflicts",
            ));
        }
        let chosen = detail
            .versions
            .iter()
            .find(|v| v.op_id == keep_op_id)
            .ok_or_else(|| {
                CoreError::new(
                    ErrorCode::NotFound,
                    format!("leaf op '{keep_op_id}' not found on block '{block_id_str}'"),
                    "Inspect current leaves via 'mynote block get <id> --json'",
                )
            })?;
        let content = chosen.content.as_deref().ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                format!(
                    "leaf op '{keep_op_id}' on block '{block_id_str}' is unreadable; refusing empty overwrite"
                ),
                "Sync missing keys or choose a readable version to keep",
            )
        })?;
        // Verify expected_heads against current heads before resolving (force=true allows resolving
        // a conflict where another sibling leaf is KEY_UNAVAILABLE while the user explicitly keeps a readable leaf).
        let expected_set: BTreeSet<String> = expected_heads.iter().cloned().collect();
        let actual_set: BTreeSet<String> = detail.head_op_ids.iter().cloned().collect();
        if expected_set != actual_set {
            return Err(CoreError::new(
                ErrorCode::HeadMismatch,
                format!("block {block_id_str} heads changed concurrently"),
                format!("Run 'mynote block get {block_id_str} --json' and retry with latest heads"),
            )
            .with_details(serde_json::json!({
                "expected_heads": expected_heads,
                "actual_heads": detail.head_op_ids,
            })));
        }
        self.update_block(block_id_str, content, expected_heads, true, actor)
    }

    pub fn key_table_state(&self) -> Result<KeyTableState, CoreError> {
        self.load_key_table()
    }

    /// Export complete Sans-I/O `EngineSnapshot` for driving `mynote_core::sync::step()`.
    pub fn export_engine_snapshot(&self) -> Result<EngineSnapshot, CoreError> {
        let mut snap = EngineSnapshot::new(self.device_id.clone(), now_ms());
        snap.bootstrap_completed = self.get_local_meta("bootstrap_completed").as_deref() == Some("1");
        snap.journal_epoch = self
            .get_local_meta("journal_epoch")
            .and_then(|s| JournalEpoch::parse(&s).ok());
        snap.reconciling_epoch = self
            .get_local_meta("reconciling_epoch")
            .and_then(|s| JournalEpoch::parse(&s).ok());
        snap.last_seq = self
            .get_local_meta("last_seq")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        if let Some(h) = self.last_hlc_string().and_then(|s| Hlc::parse(&s).ok()) {
            snap.hlc = h;
        }
        snap.keys = self.load_key_table()?;
        snap.pending_shred_marks = self.load_shred_marks(false)?;
        snap.pending_cancel_key_ids = self.load_pending_cancel_keys();
        snap.smks = self.smks.clone();

        let mut stmt = self
            .conn
            .prepare(
                "SELECT op_id, server_seq, sync_blocked_reason, device_id, entity_type, entity_id,
                        parent_op_ids, op_type, hlc, actor, key_id, smk_kid, envelope, created_at_ms
                 FROM sync_ops ORDER BY created_at_ms ASC, op_id ASC",
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "export sync_ops"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, String>(11)?,
                    r.get::<_, Vec<u8>>(12)?,
                    r.get::<_, i64>(13)?,
                ))
            })
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map sync_ops"))?;

        for row in rows {
            let (
                op_id_s,
                server_seq,
                sync_blocked_reason,
                dev_s,
                et_s,
                entity_id,
                parents_s,
                ot_s,
                hlc_s,
                actor,
                key_s,
                smk_s,
                envelope,
                created_at_ms,
            ) = row.map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "read sync_op"))?;
            let op_id = OpId::parse(&op_id_s)?;
            let device_id = DeviceId::parse(dev_s)?;
            let entity_type = match et_s.as_str() {
                "buffer" => EntityType::Buffer,
                _ => EntityType::Block,
            };
            let op_type = match ot_s.as_str() {
                "CREATE" => OpType::Create,
                "UPDATE" => OpType::Update,
                "SET_META" => OpType::SetMeta,
                "LOCK" => OpType::Lock,
                "UNLOCK" => OpType::Unlock,
                "RESOLVE" => OpType::Resolve,
                "DELETE" => OpType::Delete,
                _ => OpType::Update,
            };
            let parent_op_ids: Vec<OpId> = serde_json::from_str(&parents_s).unwrap_or_default();
            let hlc = Hlc::parse(&hlc_s)?;
            let key_id = key_s.as_deref().map(KeyId::parse).transpose()?;
            let smk_kid = SmkKid::parse(&smk_s)?;
            snap.ops.insert(
                op_id,
                LocalOpRecord {
                    op_id,
                    server_seq,
                    sync_blocked_reason,
                    device_id,
                    entity_type,
                    entity_id,
                    parent_op_ids,
                    op_type,
                    hlc,
                    actor,
                    key_id,
                    smk_kid,
                    envelope,
                    created_at_ms,
                },
            );
        }
        Ok(snap)
    }

    /// Re-materialize every buffer (first, for FK safety) and every block from `sync_ops` + `block_keys`.
    pub fn rematerialize_all(&self) -> Result<(), CoreError> {
        let mut buf_ids: Vec<BufferId> = Vec::new();
        let mut blk_ids: Vec<BlockId> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT entity_type, entity_id FROM sync_ops")
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "scan entities"))?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map entities"))?;
            for r in rows.flatten() {
                if r.0 == "buffer" {
                    if let Ok(id) = BufferId::parse(&r.1) {
                        buf_ids.push(id);
                    }
                } else if let Ok(id) = BlockId::parse(&r.1) {
                    blk_ids.push(id);
                }
            }
        }
        for id in buf_ids {
            let _ = self.rematerialize_buffer(id);
        }
        for id in blk_ids {
            let _ = self.rematerialize_block(id);
        }
        self.refresh_mirror()?;
        Ok(())
    }

    /// Re-materialize ONLY entities that are currently missing from projection tables or have
    /// `KEY_UNAVAILABLE` / `DECRYPT_FAILED` leaves (e.g. after hot-reloading newly unlocked SMKs).
    /// Returns `(buffers_updated, updated_block_ids)` and avoids rewriting unchanged blocks/mirrors.
    pub fn rematerialize_unavailable(&self) -> Result<(bool, Vec<String>), CoreError> {
        let mut buf_ids: Vec<BufferId> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT DISTINCT entity_id FROM sync_ops
                     WHERE entity_type = 'buffer'
                       AND entity_id NOT IN (SELECT id FROM buffers)",
                )
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "scan missing buffers")
                })?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| {
                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map missing buffers")
            })?;
            for r in rows.flatten() {
                if let Ok(id) = BufferId::parse(&r) {
                    buf_ids.push(id);
                }
            }
        }
        let mut blk_ids: BTreeSet<BlockId> = BTreeSet::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT DISTINCT entity_id FROM sync_ops
                     WHERE entity_type = 'block'
                       AND entity_id NOT IN (SELECT id FROM blocks)
                     UNION
                     SELECT DISTINCT block_id FROM block_leaves
                     WHERE body_state IN ('KEY_UNAVAILABLE', 'DECRYPT_FAILED')",
                )
                .map_err(|e| {
                    CoreError::new(
                        ErrorCode::IntegrityError,
                        e.to_string(),
                        "scan unavailable blocks",
                    )
                })?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| {
                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map unavailable blocks")
            })?;
            for r in rows.flatten() {
                if let Ok(id) = BlockId::parse(&r) {
                    blk_ids.insert(id);
                }
            }
        }
        if buf_ids.is_empty() && blk_ids.is_empty() {
            return Ok((false, Vec::new()));
        }
        let mut buffers_updated = false;
        for id in buf_ids {
            if self.rematerialize_buffer(id).is_ok() {
                buffers_updated = true;
            }
        }
        let mut updated_blocks = Vec::new();
        for id in blk_ids {
            if self.rematerialize_block(id).is_ok() {
                updated_blocks.push(id.to_string());
            }
        }
        if buffers_updated || !updated_blocks.is_empty() {
            self.refresh_mirror()?;
        }
        Ok((buffers_updated, updated_blocks))
    }
}
