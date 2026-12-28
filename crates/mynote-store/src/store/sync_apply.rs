use super::*;

impl LocalStore {
    /// Apply Sans-I/O `StoreMutation`s atomically to SQLite and re-materialize affected entities.
    pub fn apply_store_mutations(
        &mut self,
        mutations: &[StoreMutation],
    ) -> Result<SyncApplySummary, CoreError> {
        let mut touched_buffers: BTreeSet<BufferId> = BTreeSet::new();
        let mut touched_blocks: BTreeSet<BlockId> = BTreeSet::new();
        let mut changed_keys: BTreeSet<KeyId> = BTreeSet::new();
        let mut marks_changed = false;
        let mut shred_keys_to_execute: BTreeMap<KeyId, Option<(u32, i64)>> = BTreeMap::new();
        let mut summary = SyncApplySummary::default();

        self.conn
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "begin apply_mutations"))?;

        let mut need_mirror_refresh = false;
        let tx_body: Result<(), CoreError> = (|| {
            for m in mutations {
                match m {
                    StoreMutation::AppendOp(op) => {
                        let et = match op.entity_type {
                            EntityType::Buffer => "buffer",
                            EntityType::Block => "block",
                        };
                        let ot = match op.op_type {
                            OpType::Create => "CREATE",
                            OpType::Update => "UPDATE",
                            OpType::SetMeta => "SET_META",
                            OpType::Lock => "LOCK",
                            OpType::Unlock => "UNLOCK",
                            OpType::Resolve => "RESOLVE",
                            OpType::Delete => "DELETE",
                        };
                        let parents_json =
                            serde_json::to_string(&op.parent_op_ids).unwrap_or_else(|_| "[]".into());
                        self.conn
                            .execute(
                                "INSERT INTO sync_ops
                                 (op_id, server_seq, sync_blocked_reason, device_id, entity_type, entity_id,
                                  parent_op_ids, op_type, hlc, actor, key_id, smk_kid, envelope, created_at_ms)
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                                 ON CONFLICT(op_id) DO UPDATE SET
                                   server_seq = COALESCE(excluded.server_seq, sync_ops.server_seq)",
                                params![
                                    op.op_id.to_string(),
                                    op.server_seq,
                                    op.sync_blocked_reason,
                                    op.device_id.as_str(),
                                    et,
                                    op.entity_id,
                                    parents_json,
                                    ot,
                                    op.hlc.canonical_string(),
                                    op.actor,
                                    op.key_id.map(|k| k.to_string()),
                                    op.smk_kid.to_string(),
                                    op.envelope,
                                    op.created_at_ms,
                                ],
                            )
                            .map_err(|e| {
                                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "append sync_op")
                            })?;
                        match op.entity_type {
                            EntityType::Buffer => {
                                if let Ok(id) = BufferId::parse(&op.entity_id) {
                                    touched_buffers.insert(id);
                                }
                            }
                            EntityType::Block => {
                                if let Ok(id) = BlockId::parse(&op.entity_id) {
                                    touched_blocks.insert(id);
                                }
                            }
                        }
                        let _ = self.hlc_clock.receive(now_ms(), &op.hlc);
                    }
                    StoreMutation::MarkOpsSynced { epoch, acked } => {
                        self.set_local_meta("journal_epoch", &epoch.to_string())?;
                        for a in acked {
                            self.conn
                                .execute(
                                    "UPDATE sync_ops SET server_seq = ?1, sync_blocked_reason = NULL WHERE op_id = ?2",
                                    params![a.seq, a.op_id.to_string()],
                                )
                                .map_err(|e| {
                                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "mark op synced")
                                })?;
                        }
                        self.conn
                            .execute(
                                "UPDATE block_keys SET server_acked = 1
                                 WHERE key_id IN (
                                     SELECT key_id FROM sync_ops
                                     WHERE server_seq IS NOT NULL AND key_id IS NOT NULL
                                 )",
                                [],
                            )
                            .ok();
                    }
                    StoreMutation::MarkOpBlocked { op_id, reason } => {
                        self.conn
                            .execute(
                                "UPDATE sync_ops SET sync_blocked_reason = ?1 WHERE op_id = ?2",
                                params![reason, op_id.to_string()],
                            )
                            .map_err(|e| {
                                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "mark op blocked")
                            })?;
                        if reason == "NEEDS_VAULT_REKEY" {
                            // H8: Back up wrapped mnw1 BEFORE any subsequent shred wipes block_keys.key_record!
                            if let Ok(Some(kid_s)) = self.conn.query_row(
                                "SELECT key_id FROM sync_ops WHERE op_id = ?1",
                                [op_id.to_string()],
                                |r| r.get::<_, Option<String>>(0),
                            ) {
                                if let Ok(kid) = KeyId::parse(&kid_s) {
                                    if let Ok((2, mnw1)) = self.unwrap_bdek(kid) {
                                        use base64::Engine as _;
                                        let slot_key = format!("blocked_t2_mnw1:{op_id}");
                                        self.set_local_meta(
                                            &slot_key,
                                            &base64::engine::general_purpose::STANDARD.encode(mnw1),
                                        )?;
                                    }
                                }
                            }
                            summary.needs_vault_rekey.push(op_id.to_string());
                        }
                    }
                    StoreMutation::MarkShredMarksAcked {
                        results,
                        cancelled_keys,
                    } => {
                        self.apply_shred_results_acked(results, cancelled_keys)?;
                        summary.trash_changed = true;
                        for r in results {
                            if r.state == ShredMarkState::PendingConfirm {
                                summary.pending_confirm_count += 1;
                            }
                            // C3 Path C: execute local physical shred when push-ack reports Executed!
                            if r.state == ShredMarkState::Executed {
                                shred_keys_to_execute.entry(r.key_id).or_insert(None);
                            }
                        }
                    }
                    StoreMutation::ClearServerSeqsForReconcile { new_epoch } => {
                        // NEVER delete sync_ops or blocks — only clear server_seq for Set-Union reconciliation!
                        self.conn
                            .execute("UPDATE sync_ops SET server_seq = NULL", [])
                            .map_err(|e| {
                                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "clear server_seq")
                            })?;
                        // Re-queue non-Executed shred marks & cancellations across DO PITR / epoch change
                        let mut cancel_set = self.load_pending_cancel_keys();
                        {
                            let mut cstmt = self
                                .conn
                                .prepare(
                                    "SELECT DISTINCT sm.key_id FROM shred_marks sm
                                     JOIN block_keys bk ON bk.key_id = sm.key_id
                                     WHERE sm.server_acked = 1 AND sm.state = 'cancelled' AND bk.key_record IS NOT NULL",
                                )
                                .map_err(|e| {
                                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "read cancelled marks")
                                })?;
                            let crows = cstmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| {
                                CoreError::new(
                                    ErrorCode::IntegrityError,
                                    e.to_string(),
                                    "map cancelled marks",
                                )
                            })?;
                            for s in crows.flatten() {
                                if let Ok(kid) = KeyId::parse(&s) {
                                    cancel_set.insert(kid);
                                }
                            }
                        }
                        self.save_pending_cancel_keys(&cancel_set)?;
                        self.conn
                            .execute(
                                "DELETE FROM shred_marks WHERE server_acked = 1 AND state = 'cancelled'",
                                [],
                            )
                            .map_err(|e| {
                                CoreError::new(
                                    ErrorCode::IntegrityError,
                                    e.to_string(),
                                    "clear cancelled marks",
                                )
                            })?;
                        self.conn
                            .execute(
                                "UPDATE shred_marks
                                 SET server_acked = 0, state = 'pending_confirm', not_before_ms = NULL, confirmed_at_ms = NULL
                                 WHERE server_acked = 1 AND state IN ('pending_confirm', 'scheduled')
                                   AND key_id IN (SELECT key_id FROM block_keys WHERE key_record IS NOT NULL)",
                                [],
                            )
                            .map_err(|e| {
                                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "requeue shred marks")
                            })?;
                        marks_changed = true;
                        self.set_local_meta("reconciling_epoch", &new_epoch.to_string())?;
                        self.set_local_meta("last_seq", "0")?;
                    }
                    StoreMutation::UpsertBlockKey(rec) => {
                        if rec.key_record.is_none() {
                            // C2 FIX: If this shredded key has NEVER been seen locally, insert a NULL
                            // tombstone row in `block_keys` immediately so subsequent `UpsertShredMark`
                            // satisfies `FOREIGN KEY(key_id) REFERENCES block_keys(key_id)`!
                            // If a non-NULL row already exists, keep it intact until AFTER rematerialize,
                            // outbox reconciliation, and INV-KEY-LIVENESS check.
                            self.conn
                                .execute(
                                    "INSERT OR IGNORE INTO block_keys
                                     (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                                     VALUES (?1, ?2, 1, ?3, NULL, '', ?4, 1)",
                                    params![
                                        rec.key_id.to_string(),
                                        Ulid::ZERO.to_string(),
                                        rec.wrap_gen as i64,
                                        rec.created_at_ms,
                                    ],
                                )
                                .map_err(|e| {
                                    CoreError::new(
                                        ErrorCode::IntegrityError,
                                        e.to_string(),
                                        "insert unseen shredded block_key tombstone",
                                    )
                                })?;
                            shred_keys_to_execute.insert(rec.key_id, Some((rec.wrap_gen, rec.created_at_ms)));
                            continue;
                        }
                        let zero_id = Ulid::ZERO.to_string();
                        let existing: Option<(String, i64, Option<Vec<u8>>)> = self
                            .conn
                            .query_row(
                                "SELECT block_id, wrap_gen, key_record FROM block_keys WHERE key_id = ?1",
                                [rec.key_id.to_string()],
                                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                            )
                            .optional()
                            .unwrap_or(None);
                        let should_write = match existing {
                            None => true,
                            Some((_, _, None)) => false, // Executed shred is terminal
                            Some((ref bid, g, Some(_))) => (rec.wrap_gen as i64) > g || bid == &zero_id,
                        };
                        if should_write {
                            let (blk_id_s, tier) = if let Some(mnr1) = &rec.key_record {
                                let smk_kid =
                                    peek_envelope_kid(MAGIC_MNR1, mnr1).ok().map(SmkKid::from_bytes);
                                if let Some(sk) =
                                    smk_kid.and_then(|kid| self.smks.get(&kid).map(|k| (kid, k)))
                                {
                                    if let Ok(kr) = decrypt_mnr1(sk.0, sk.1, rec.key_id, rec.wrap_gen, mnr1) {
                                        (kr.block_id.to_string(), kr.tier as i64)
                                    } else {
                                        (zero_id.clone(), 1)
                                    }
                                } else {
                                    (zero_id.clone(), 1)
                                }
                            } else {
                                (zero_id.clone(), 1)
                            };
                            self.conn
                                .execute(
                                    "INSERT INTO block_keys
                                     (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                                     VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, 1)
                                     ON CONFLICT(key_id) DO UPDATE SET
                                       block_id = CASE WHEN excluded.block_id != ?7 THEN excluded.block_id ELSE block_keys.block_id END,
                                       tier = CASE WHEN excluded.block_id != ?7 THEN excluded.tier ELSE block_keys.tier END,
                                       wrap_gen = excluded.wrap_gen,
                                       key_record = excluded.key_record,
                                       server_acked = 1",
                                    params![
                                        rec.key_id.to_string(),
                                        blk_id_s,
                                        tier,
                                        rec.wrap_gen as i64,
                                        rec.key_record,
                                        rec.created_at_ms,
                                        zero_id,
                                    ],
                                )
                                .map_err(|e| {
                                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "upsert block_key")
                                })?;
                            changed_keys.insert(rec.key_id);
                        }
                    }
                    StoreMutation::UpsertShredMark(mark) => {
                        // C2 defense-in-depth: ensure parent block_keys row exists before shred_marks FK insert
                        self.conn
                            .execute(
                                "INSERT OR IGNORE INTO block_keys
                                 (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                                 VALUES (?1, ?2, 1, 1, NULL, '', ?3, 1)",
                                params![
                                    mark.key_id.to_string(),
                                    Ulid::ZERO.to_string(),
                                    mark.requested_at_ms,
                                ],
                            )
                            .map_err(|e| {
                                CoreError::new(
                                    ErrorCode::IntegrityError,
                                    e.to_string(),
                                    "ensure parent block_key for shred_mark",
                                )
                            })?;
                        self.upsert_shred_mark_row(mark, true)?;
                        marks_changed = true;
                        summary.trash_changed = true;
                        if mark.state == ShredMarkState::PendingConfirm {
                            summary.pending_confirm_count += 1;
                        }
                        if mark.state == ShredMarkState::Executed {
                            shred_keys_to_execute.entry(mark.key_id).or_insert(None);
                        }
                    }
                    StoreMutation::ExecuteShred { key_id } => {
                        shred_keys_to_execute.entry(*key_id).or_insert(None);
                    }
                    StoreMutation::UpsertKeyMaterial {
                        kind,
                        gen,
                        blob,
                        updated_at_ms,
                    } => {
                        // Validate remote key_material blob & monotonic SMK retention before persisting!
                        match kind {
                            KeyMaterialKind::Keyring => {
                                let new_kr: RecoveryKeyringV1 = rmp_serde::from_slice(blob).map_err(|e| {
                                    CoreError::new(
                                        ErrorCode::IntegrityError,
                                        format!("invalid remote RecoveryKeyringV1 payload: {e}"),
                                        "Refusing to persist malformed remote keyring",
                                    )
                                })?;
                                if let Ok(existing_kr) = self.current_keyring() {
                                    if new_kr.recovery_pk != existing_kr.recovery_pk {
                                        return Err(CoreError::new(
                                            ErrorCode::IntegrityError,
                                            "remote keyring recovery_pk mismatch",
                                            "Recovery public key cannot change silently across keyring generations",
                                        ));
                                    }
                                    for old_ent in &existing_kr.smk_entries {
                                        if !new_kr.smk_entries.iter().any(|e| e == old_ent) {
                                            return Err(CoreError::new(
                                                ErrorCode::IntegrityError,
                                                format!(
                                                    "remote keyring gen {} truncated existing SMK generation",
                                                    new_kr.keyring_gen
                                                ),
                                                "Old SMK generations must be preserved permanently",
                                            ));
                                        }
                                    }
                                }
                            }
                            KeyMaterialKind::VaultHeader => {
                                let vh: mynote_core::crypto::VaultHeaderV1 = rmp_serde::from_slice(blob)
                                    .map_err(|e| {
                                        CoreError::new(
                                            ErrorCode::IntegrityError,
                                            format!("invalid remote VaultHeaderV1 payload: {e}"),
                                            "Refusing to persist malformed remote vault header",
                                        )
                                    })?;
                                if vh.v != 1 {
                                    return Err(CoreError::new(
                                        ErrorCode::IntegrityError,
                                        format!("unsupported remote VaultHeaderV1 version {}", vh.v),
                                        "Upgrade mynote to handle newer vault header format",
                                    ));
                                }
                            }
                            KeyMaterialKind::ClipKey => {
                                let _ = mynote_core::clip::decode_clip_key_material(blob)?;
                            }
                        }
                        let kind_s = match kind {
                            KeyMaterialKind::Keyring => "keyring",
                            KeyMaterialKind::VaultHeader => "vault_header",
                            KeyMaterialKind::ClipKey => "clip_key",
                        };
                        let cur_gen: Option<i64> = self
                            .conn
                            .query_row("SELECT gen FROM key_material WHERE kind = ?1", [kind_s], |r| {
                                r.get(0)
                            })
                            .optional()
                            .unwrap_or(None);
                        if cur_gen.is_none_or(|g| *gen > g) {
                            self.conn
                                .execute(
                                    "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms)
                                     VALUES (?1, ?2, ?3, ?4)",
                                    params![kind_s, gen, blob, updated_at_ms],
                                )
                                .map_err(|e| {
                                    CoreError::new(
                                        ErrorCode::IntegrityError,
                                        e.to_string(),
                                        "upsert key_material",
                                    )
                                })?;
                            if *kind == KeyMaterialKind::VaultHeader {
                                summary.vault_header_changed = true;
                            }
                        }
                    }
                    StoreMutation::SetSyncMeta {
                        bootstrap_completed,
                        journal_epoch,
                        last_seq,
                        reconciling_epoch,
                        hlc,
                    } => {
                        self.set_local_meta(
                            "bootstrap_completed",
                            if *bootstrap_completed { "1" } else { "0" },
                        )?;
                        if let Some(ep) = journal_epoch {
                            self.set_local_meta("journal_epoch", &ep.to_string())?;
                        }
                        self.set_local_meta("last_seq", &last_seq.to_string())?;
                        if let Some(rec_ep) = reconciling_epoch {
                            self.set_local_meta("reconciling_epoch", &rec_ep.to_string())?;
                        } else {
                            self.conn
                                .execute("DELETE FROM local_meta WHERE key = 'reconciling_epoch'", [])
                                .ok();
                        }
                        let _ = self.hlc_clock.receive(now_ms(), hlc);
                    }
                    StoreMutation::IntegrityAlert { op_id, reason } => {
                        summary.integrity_alerts.push((op_id.to_string(), reason.clone()));
                    }
                    StoreMutation::ClockSkewAlert(w) => {
                        self.set_local_meta("clock_skew_ms", &w.skew_ms.to_string())?;
                        summary.clock_skew_ms = Some(w.skew_ms);
                    }
                }
            }

            // Helper: collect all buffers & blocks referencing any key in `keys` so we only
            // rematerialize affected entities (`O(touched)` instead of `O(blocks * keys)`).
            let collect_entities_for_keys =
                |conn: &Connection,
                 keys: &BTreeSet<KeyId>,
                 bufs: &mut BTreeSet<BufferId>,
                 blks: &mut BTreeSet<BlockId>| {
                    for kid in keys {
                        let ks = kid.to_string();
                        if let Ok(mut stmt) = conn
                            .prepare("SELECT DISTINCT entity_type, entity_id FROM sync_ops WHERE key_id = ?1")
                        {
                            if let Ok(rows) = stmt
                                .query_map([&ks], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                            {
                                for (et, eid) in rows.flatten() {
                                    if et == "buffer" {
                                        if let Ok(id) = BufferId::parse(&eid) {
                                            bufs.insert(id);
                                        }
                                    } else if let Ok(id) = BlockId::parse(&eid) {
                                        blks.insert(id);
                                    }
                                }
                            }
                        }
                        if let Ok(mut stmt) =
                            conn.prepare("SELECT DISTINCT block_id FROM block_leaves WHERE key_id = ?1")
                        {
                            if let Ok(rows) = stmt.query_map([&ks], |r| r.get::<_, String>(0)) {
                                for bid in rows.flatten() {
                                    if let Ok(id) = BlockId::parse(&bid) {
                                        blks.insert(id);
                                    }
                                }
                            }
                        }
                        if let Ok(mut stmt) =
                            conn.prepare("SELECT DISTINCT id FROM buffers WHERE key_id = ?1")
                        {
                            if let Ok(rows) = stmt.query_map([&ks], |r| r.get::<_, String>(0)) {
                                for bid in rows.flatten() {
                                    if let Ok(id) = BufferId::parse(&bid) {
                                        bufs.insert(id);
                                    }
                                }
                            }
                        }
                        if let Ok(mut stmt) =
                            conn.prepare("SELECT DISTINCT block_id FROM block_keys WHERE key_id = ?1")
                        {
                            if let Ok(rows) = stmt.query_map([&ks], |r| r.get::<_, String>(0)) {
                                for eid in rows.flatten() {
                                    if let Ok(id) = BlockId::parse(&eid) {
                                        blks.insert(id);
                                    }
                                    if let Ok(id) = BufferId::parse(&eid) {
                                        bufs.insert(id);
                                    }
                                }
                            }
                        }
                    }
                };

            let mut upserted_bufs: BTreeSet<String> = BTreeSet::new();
            let mut deleted_bufs: BTreeSet<String> = BTreeSet::new();
            let mut upserted_blks: BTreeSet<String> = BTreeSet::new();
            let mut deleted_blks: BTreeSet<String> = BTreeSet::new();

            // Step A & B: Rematerialize touched ops + newly synced keys FIRST so `block_leaves` and
            // `blocks.state` reflect newly pulled DELETE/LOCK/UPDATE before outbox reconciliation,
            // unacked-mark pruning (C7), and physical shred execution (C3 Path A)!
            if !changed_keys.is_empty() {
                collect_entities_for_keys(
                    &self.conn,
                    &changed_keys,
                    &mut touched_buffers,
                    &mut touched_blocks,
                );
            }
            if !touched_buffers.is_empty() || !touched_blocks.is_empty() {
                let kt = self.load_key_table()?;
                let had_buffers = !touched_buffers.is_empty();
                for buf_id in &touched_buffers {
                    if let Ok(m) = self.rematerialize_buffer_with_kt(*buf_id, &kt) {
                        if m.state == BlockState::Active {
                            upserted_bufs.insert(buf_id.to_string());
                            deleted_bufs.remove(&buf_id.to_string());
                        } else {
                            deleted_bufs.insert(buf_id.to_string());
                            upserted_bufs.remove(&buf_id.to_string());
                        }
                    }
                }
                if had_buffers {
                    if let Ok(mut stmt) = self.conn.prepare(
                        "SELECT DISTINCT entity_id FROM sync_ops
                         WHERE entity_type = 'block' AND entity_id NOT IN (SELECT id FROM blocks)",
                    ) {
                        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                            for id_s in rows.flatten() {
                                if let Ok(bid) = BlockId::parse(&id_s) {
                                    touched_blocks.insert(bid);
                                }
                            }
                        }
                    }
                }
                for blk_id in &touched_blocks {
                    let prev_active_buf = active_block_buffer(&self.conn, &blk_id.to_string());
                    if let Ok(m) = self.rematerialize_block_with_kt(*blk_id, &kt) {
                        let next_active_buf =
                            (m.state == BlockState::Active).then(|| m.buffer_id.to_string());
                        if prev_active_buf != next_active_buf {
                            summary.buffer_counts_changed = true;
                        }
                        if m.state == BlockState::Active {
                            upserted_blks.insert(blk_id.to_string());
                            deleted_blks.remove(&blk_id.to_string());
                        } else {
                            deleted_blks.insert(blk_id.to_string());
                            upserted_blks.remove(&blk_id.to_string());
                            summary.trash_changed = true;
                        }
                    }
                }
            }

            // Step C (C7): Prune any local unacked (`server_acked = 0`) shred marks targeting keys
            // now live on ACTIVE blocks/buffers (e.g. offline DELETE revived by remote Update-Wins)!
            let cancelled_unacked = self.cancel_active_unacked_shred_marks_in_tx()?;
            if cancelled_unacked > 0 {
                summary.trash_changed = true;
            }

            // Step D: Reconcile local outbox against newly received shred marks & imminent shreds BEFORE
            // nullifying key_record so offline Tier 1 edits rekey & Tier 2 edits save mnw1!
            if marks_changed || !shred_keys_to_execute.is_empty() {
                let imminent: BTreeSet<KeyId> = shred_keys_to_execute.keys().copied().collect();
                let (rekey_ops, rekeyed_t1) = self.reconcile_outbox_with_imminent_shreds(&imminent)?;
                if !rekey_ops.is_empty() {
                    summary.needs_vault_rekey.extend(rekey_ops);
                }
                summary.rekeyed_tier1_ops += rekeyed_t1;
            }

            // Step E (C3): Execute server-confirmed key shreds with INV-KEY-LIVENESS guard, AND sweep
            // any previously deferred `shred_marks.state = 'executed'` rows whose key is now eligible!
            let mut shredded_now: BTreeSet<KeyId> = BTreeSet::new();
            for (kid, meta) in shred_keys_to_execute {
                if self.execute_shred_in_tx(kid, meta)? {
                    shredded_now.insert(kid);
                }
            }
            for kid in self.sweep_unexecuted_shreds_in_tx()? {
                shredded_now.insert(kid);
            }
            if !shredded_now.is_empty() {
                summary.trash_changed = true;
                for kid in &shredded_now {
                    summary.executed_shreds.push(kid.to_string());
                }
                // Step F: Rematerialize entities referencing freshly shredded keys (O(affected))
                let mut post_bufs = BTreeSet::new();
                let mut post_blks = BTreeSet::new();
                collect_entities_for_keys(&self.conn, &shredded_now, &mut post_bufs, &mut post_blks);
                let kt = self.load_key_table()?;
                for buf_id in post_bufs {
                    if let Ok(m) = self.rematerialize_buffer_with_kt(buf_id, &kt) {
                        if m.state == BlockState::Active {
                            upserted_bufs.insert(buf_id.to_string());
                            deleted_bufs.remove(&buf_id.to_string());
                        } else {
                            deleted_bufs.insert(buf_id.to_string());
                            upserted_bufs.remove(&buf_id.to_string());
                        }
                    }
                }
                for blk_id in post_blks {
                    let prev_active_buf = active_block_buffer(&self.conn, &blk_id.to_string());
                    if let Ok(m) = self.rematerialize_block_with_kt(blk_id, &kt) {
                        let next_active_buf =
                            (m.state == BlockState::Active).then(|| m.buffer_id.to_string());
                        if prev_active_buf != next_active_buf {
                            summary.buffer_counts_changed = true;
                        }
                        if m.state == BlockState::Active {
                            upserted_blks.insert(blk_id.to_string());
                            deleted_blks.remove(&blk_id.to_string());
                        } else {
                            deleted_blks.insert(blk_id.to_string());
                            upserted_blks.remove(&blk_id.to_string());
                        }
                    }
                }
            }

            summary.upserted_buffer_ids = upserted_bufs.into_iter().collect();
            summary.deleted_buffer_ids = deleted_bufs.into_iter().collect();
            summary.upserted_block_ids = upserted_blks.into_iter().collect();
            summary.deleted_block_ids = deleted_blks.into_iter().collect();
            need_mirror_refresh = !summary.upserted_block_ids.is_empty()
                || !summary.deleted_block_ids.is_empty()
                || !summary.upserted_buffer_ids.is_empty()
                || !summary.deleted_buffer_ids.is_empty()
                || !summary.executed_shreds.is_empty();
            Ok(())
        })();

        match tx_body {
            Ok(()) => {
                self.conn.execute_batch("COMMIT;").map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "commit apply_mutations")
                })?;
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                return Err(e);
            }
        }

        if !summary.executed_shreds.is_empty() {
            // SEC-01 / INV-SHRED-BOUND: scrub FTS5 segments, VACUUM under secure_delete=ON, truncate WAL, refresh mirror!
            self.full_forensic_shred_scrub()?;
        } else if need_mirror_refresh {
            self.refresh_mirror()?;
        }
        Ok(summary)
    }

    /// Re-encrypt a raw remote MNS1 check helper (ensures `MAGIC_MNS1` import stays used cleanly).
    pub fn peek_op_smk_kid(envelope: &[u8]) -> Result<SmkKid, CoreError> {
        Ok(SmkKid::from_bytes(peek_envelope_kid(MAGIC_MNS1, envelope)?))
    }
}

fn active_block_buffer(conn: &Connection, block_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT buffer_id, state FROM blocks WHERE id = ?1",
        [block_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|(buf_id, state)| (state == "ACTIVE").then_some(buf_id))
}

#[derive(Clone, Debug, Default)]
pub struct SyncApplySummary {
    pub upserted_block_ids: Vec<String>,
    pub deleted_block_ids: Vec<String>,
    pub upserted_buffer_ids: Vec<String>,
    pub deleted_buffer_ids: Vec<String>,
    pub buffer_counts_changed: bool,
    pub trash_changed: bool,
    pub clock_skew_ms: Option<i64>,
    pub integrity_alerts: Vec<(String, String)>,
    pub executed_shreds: Vec<String>,
    pub needs_vault_rekey: Vec<String>,
    pub pending_confirm_count: usize,
    pub vault_header_changed: bool,
    pub rekeyed_tier1_ops: usize,
}

impl SyncApplySummary {
    pub fn merge_from(&mut self, src: Self) {
        self.upserted_block_ids.extend(src.upserted_block_ids);
        self.deleted_block_ids.extend(src.deleted_block_ids);
        self.upserted_buffer_ids.extend(src.upserted_buffer_ids);
        self.deleted_buffer_ids.extend(src.deleted_buffer_ids);
        self.buffer_counts_changed |= src.buffer_counts_changed;
        self.trash_changed |= src.trash_changed;
        if src.clock_skew_ms.is_some() {
            self.clock_skew_ms = src.clock_skew_ms;
        }
        self.integrity_alerts.extend(src.integrity_alerts);
        self.executed_shreds.extend(src.executed_shreds);
        self.needs_vault_rekey.extend(src.needs_vault_rekey);
        self.pending_confirm_count += src.pending_confirm_count;
        self.vault_header_changed |= src.vault_header_changed;
        self.rekeyed_tier1_ops += src.rekeyed_tier1_ops;
    }
}

pub(super) fn resolve_primary_key_snapshot_path(base_dir: &Path, ks_arg: &str) -> PathBuf {
    let direct = Path::new(ks_arg);
    if direct.is_absolute() && direct.exists() {
        return direct.to_path_buf();
    }
    let under_keys = base_dir.join("keys").join(ks_arg);
    if under_keys.exists() {
        return under_keys;
    }
    let file_name = if ks_arg.ends_with(".mnks") {
        ks_arg.to_string()
    } else {
        format!("{ks_arg}.mnks")
    };
    let under_history = base_dir.join("keys").join("history").join(&file_name);
    if under_history.exists() {
        return under_history;
    }
    base_dir.join("keys").join(file_name)
}

pub(super) fn resolve_invited_key_snapshot_path(base_dir: &Path, space_id: &str, ks_arg: &str) -> PathBuf {
    let direct = Path::new(ks_arg);
    if direct.is_absolute() && direct.exists() {
        return direct.to_path_buf();
    }
    let under_keys = base_dir.join("keys").join(ks_arg);
    if under_keys.exists() {
        return under_keys;
    }
    let file_name = if ks_arg.ends_with(".mnks") {
        ks_arg.to_string()
    } else {
        format!("{ks_arg}.mnks")
    };
    let under_space_history = base_dir
        .join("keys")
        .join("history")
        .join(space_id)
        .join(&file_name);
    if under_space_history.exists() {
        return under_space_history;
    }
    under_space_history
}

pub(super) fn collect_primary_mna1_files(
    dir: &Path,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), CoreError> {
    for entry in std::fs::read_dir(dir)
        .map_err(|e| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("read archive dir: {e}"),
                "Check path",
            )
        })?
        .flatten()
    {
        let p = entry.path();
        if p.is_dir() {
            if p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.starts_with("sp_"))
            {
                continue;
            }
            collect_mna1_files(&p, out)?;
        } else if p.extension().is_some_and(|e| e == "mna1") {
            let bytes = std::fs::read(&p).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("read '{}': {e}", p.display()),
                    "Check archive file",
                )
            })?;
            out.push((p.to_string_lossy().into_owned(), bytes));
        }
    }
    Ok(())
}

pub(super) fn collect_mna1_files(dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), CoreError> {
    for entry in std::fs::read_dir(dir)
        .map_err(|e| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("read archive dir: {e}"),
                "Check path",
            )
        })?
        .flatten()
    {
        let p = entry.path();
        if p.is_dir() {
            collect_mna1_files(&p, out)?;
        } else if p.extension().is_some_and(|e| e == "mna1") {
            let bytes = std::fs::read(&p).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("read '{}': {e}", p.display()),
                    "Check archive file",
                )
            })?;
            out.push((p.to_string_lossy().into_owned(), bytes));
        }
    }
    Ok(())
}

/// Lightweight heuristic language sniffer when `--lang` is omitted (`mynote add`).
pub fn sniff_language(content: &str) -> String {
    let t = content.trim();
    if ((t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']')))
        && serde_json::from_str::<serde_json::Value>(t).is_ok()
    {
        return "json".to_string();
    }
    let upper = t.to_ascii_uppercase();
    if upper.starts_with("SELECT ") || upper.starts_with("INSERT ") || upper.starts_with("CREATE TABLE") {
        return "sql".to_string();
    }
    if t.starts_with("# ") || t.starts_with("## ") || t.contains("\n```") {
        return "markdown".to_string();
    }
    "text".to_string()
}
