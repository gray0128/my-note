use super::*;

fn parse_exact_block_id_selector(raw: &str) -> Option<BlockId> {
    let trimmed = raw.trim();
    let unwrapped = trimmed.strip_suffix('*').unwrap_or(trimmed).trim_matches('"');
    if unwrapped.len() != 26 || !unwrapped.is_ascii() {
        return None;
    }
    BlockId::parse(&unwrapped.to_ascii_uppercase()).ok()
}

impl LocalStore {
    pub(super) fn current_entity_leaves(
        &self,
        entity_type: EntityType,
        entity_id: &str,
    ) -> Result<Vec<OpId>, CoreError> {
        let decoded = self.load_entity_decoded_ops(entity_type, entity_id)?;
        let dag: Vec<&DecodedOp> = decoded.iter().filter(|d| d.inner.op_type.is_dag_op()).collect();
        let mut refs = BTreeSet::new();
        for d in &dag {
            for p in &d.inner.parent_op_ids {
                refs.insert(*p);
            }
        }
        Ok(dag
            .iter()
            .filter(|d| !refs.contains(&d.op_id))
            .map(|d| d.op_id)
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn insert_sync_op(
        &self,
        op_id: OpId,
        server_seq: Option<i64>,
        entity_type: EntityType,
        entity_id: &str,
        parents: &[OpId],
        op_type: OpType,
        hlc: &Hlc,
        actor: &str,
        key_id: Option<KeyId>,
        smk_kid: SmkKid,
        envelope: &[u8],
        created_at_ms: i64,
    ) -> Result<(), CoreError> {
        let et = match entity_type {
            EntityType::Buffer => "buffer",
            EntityType::Block => "block",
        };
        let ot = match op_type {
            OpType::Create => "CREATE",
            OpType::Update => "UPDATE",
            OpType::SetMeta => "SET_META",
            OpType::Lock => "LOCK",
            OpType::Unlock => "UNLOCK",
            OpType::Resolve => "RESOLVE",
            OpType::Delete => "DELETE",
        };
        let parents_json = serde_json::to_string(parents).unwrap_or_else(|_| "[]".to_string());
        self.conn
            .execute(
                "INSERT INTO sync_ops
                 (op_id, server_seq, sync_blocked_reason, device_id, entity_type, entity_id,
                  parent_op_ids, op_type, hlc, actor, key_id, smk_kid, envelope, created_at_ms)
                 VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    op_id.to_string(),
                    server_seq,
                    self.device_id.as_str(),
                    et,
                    entity_id,
                    parents_json,
                    ot,
                    hlc.canonical_string(),
                    actor,
                    key_id.map(|k| k.to_string()),
                    smk_kid.to_string(),
                    envelope,
                    created_at_ms,
                ],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert sync_ops"))?;
        Ok(())
    }

    pub fn add_block(
        &mut self,
        buffer_selector: &str,
        content: &str,
        lang: Option<&str>,
        after_id: Option<&str>,
        actor: &str,
        idempotency_key: Option<&str>,
    ) -> Result<WriteReceipt, CoreError> {
        if let Some(ik) = idempotency_key {
            let replay: Option<(String, String)> = self
                .conn
                .query_row(
                    "SELECT entity_id, op_id FROM idempotency_keys WHERE idem_key = ?1",
                    [ik],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "check idem_key"))?;
            if let Some((entity_id, op_id)) = replay {
                let blk_id = BlockId::parse(&entity_id)?;
                let buf_id: String = self
                    .conn
                    .query_row("SELECT buffer_id FROM blocks WHERE id = ?1", [&entity_id], |r| {
                        r.get(0)
                    })
                    .unwrap_or_default();
                let heads = self
                    .current_entity_leaves(EntityType::Block, &entity_id)?
                    .into_iter()
                    .map(|o| o.to_string())
                    .collect();
                return Ok(WriteReceipt {
                    block_id: blk_id.to_string(),
                    op_id,
                    head_op_ids: heads,
                    buffer_id: buf_id,
                    idempotent_replay: Some(true),
                });
            }
        }

        let buf_id = self.resolve_buffer_id(buffer_selector)?;
        let pos = self.compute_block_position(buf_id, after_id, None)?;
        let detected_lang = lang
            .map(str::to_string)
            .unwrap_or_else(|| sniff_language(content));

        let now = now_ms();
        let blk_id = BlockId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let op_id = OpId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let key_id = KeyId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let bdek = Zeroizing::new(rand_bytes::<32>()?);
        let hlc = self.hlc_clock.tick(now);
        let keyring_gen = self.current_keyring()?.keyring_gen;
        let smk_kid = self.current_smk_kid;
        let smk = self.current_smk()?.clone();

        let mnb1 = encrypt_mnb1(
            blk_id.as_bytes(),
            op_id,
            key_id,
            &bdek,
            content,
            rand_bytes::<24>()?,
        )?;
        let krec = KeyRecordV1 {
            v: 1,
            key_id,
            block_id: blk_id.0,
            tier: 1,
            created_hlc: hlc.canonical_string(),
            created_by: self.device_id.clone(),
            bdek: bdek.to_vec(),
        };
        let mnr1 = encrypt_mnr1(smk_kid, &smk, keyring_gen, &krec, rand_bytes::<24>()?)?;
        let inner = InnerOpV1 {
            v: 1,
            entity_type: EntityType::Block,
            entity_id: blk_id.to_string(),
            op_type: OpType::Create,
            parent_op_ids: vec![],
            hlc: hlc.clone(),
            actor: actor.to_string(),
            body: OpBodyV1::BlockContent {
                buffer_id: Some(buf_id),
                position: Some(pos),
                lang: Some(detected_lang),
                public_hint: None,
                tier: 1,
                key_id,
                mnb1,
            },
        };
        let mns1 = encrypt_mns1(smk_kid, &smk, op_id, &self.device_id, &inner, rand_bytes::<24>()?)?;

        self.conn
            .execute(
                "INSERT INTO block_keys (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                 VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, 0)",
                params![
                    key_id.to_string(),
                    blk_id.to_string(),
                    keyring_gen as i64,
                    mnr1,
                    hlc.canonical_string(),
                    now as i64,
                ],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert block_key"))?;

        self.insert_sync_op(
            op_id,
            None,
            EntityType::Block,
            &blk_id.to_string(),
            &[],
            OpType::Create,
            &hlc,
            actor,
            Some(key_id),
            smk_kid,
            &mns1,
            now as i64,
        )?;

        if let Some(ik) = idempotency_key {
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO idempotency_keys (idem_key, command, entity_id, op_id, created_at_ms)
                     VALUES (?1, 'add', ?2, ?3, ?4)",
                    params![ik, blk_id.to_string(), op_id.to_string(), now as i64],
                )
                .ok();
        }

        let mat = self.rematerialize_block(blk_id)?;
        self.refresh_mirror()?;

        Ok(WriteReceipt {
            block_id: mat.id.to_string(),
            op_id: op_id.to_string(),
            head_op_ids: mat.head_op_ids().into_iter().map(|o| o.to_string()).collect(),
            buffer_id: mat.buffer_id.to_string(),
            idempotent_replay: None,
        })
    }

    pub(super) fn compute_block_position(
        &self,
        buf_id: BufferId,
        after_id: Option<&str>,
        before_id: Option<&str>,
    ) -> Result<String, CoreError> {
        self.compute_block_position_for(buf_id, None, after_id, before_id)
    }

    pub(super) fn compute_block_position_for(
        &self,
        buf_id: BufferId,
        exclude_block_id: Option<&str>,
        after_id: Option<&str>,
        before_id: Option<&str>,
    ) -> Result<String, CoreError> {
        if after_id.is_some() && before_id.is_some() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "cannot specify both after_id and before_id",
                "Pass at most one of --after or --before",
            ));
        }
        if let Some(ex) = exclude_block_id {
            if after_id == Some(ex) || before_id == Some(ex) {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("block '{ex}' cannot be positioned relative to itself"),
                    "Choose a different anchor block ID",
                ));
            }
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, position FROM blocks WHERE buffer_id = ?1 AND state = 'ACTIVE'
                 ORDER BY position COLLATE BINARY ASC, id ASC",
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query positions"))?;
        let rows: Vec<(String, String)> = stmt
            .query_map([buf_id.to_string()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map positions"))?
            .filter_map(Result::ok)
            .filter(|(id, _)| exclude_block_id != Some(id.as_str()))
            .collect();

        let (prev, next) = if let Some(aid) = after_id {
            let idx = rows.iter().position(|(id, _)| id == aid).ok_or_else(|| {
                CoreError::new(
                    ErrorCode::NotFound,
                    format!("block '{aid}' not found"),
                    "Check --after ID",
                )
            })?;
            let anchor_pos = rows[idx].1.as_str();
            let next_pos = rows[idx + 1..]
                .iter()
                .find(|(_, p)| p.as_str() > anchor_pos)
                .map(|(_, p)| p.as_str());
            (Some(anchor_pos), next_pos)
        } else if let Some(bid) = before_id {
            let idx = rows.iter().position(|(id, _)| id == bid).ok_or_else(|| {
                CoreError::new(
                    ErrorCode::NotFound,
                    format!("block '{bid}' not found"),
                    "Check --before ID",
                )
            })?;
            let anchor_pos = rows[idx].1.as_str();
            let prev_pos = rows[..idx]
                .iter()
                .rev()
                .find(|(_, p)| p.as_str() < anchor_pos)
                .map(|(_, p)| p.as_str());
            (prev_pos, Some(anchor_pos))
        } else {
            (rows.last().map(|(_, p)| p.as_str()), None)
        };
        fractional_index::between(prev, next, rand_bytes::<4>()?)
    }

    pub fn list_blocks(
        &self,
        buffer_selector: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BlockSummaryDto>, CoreError> {
        let buf_filter = buffer_selector.map(|s| self.resolve_buffer_id(s)).transpose()?;
        let sql = if buf_filter.is_some() {
            "SELECT b.id, b.buffer_id, buf.name, b.position, b.lang, b.is_locked, b.public_hint, b.display_op_id, b.updated_at_ms
             FROM blocks b JOIN buffers buf ON b.buffer_id = buf.id
             WHERE b.state = 'ACTIVE' AND b.buffer_id = ?1
             ORDER BY b.position COLLATE BINARY ASC, b.id ASC
             LIMIT ?2"
        } else {
            "SELECT b.id, b.buffer_id, buf.name, b.position, b.lang, b.is_locked, b.public_hint, b.display_op_id, b.updated_at_ms
             FROM blocks b JOIN buffers buf ON b.buffer_id = buf.id
             WHERE b.state = 'ACTIVE' AND buf.state = 'ACTIVE'
             ORDER BY buf.position COLLATE BINARY ASC, buf.id ASC, b.position COLLATE BINARY ASC, b.id ASC
             LIMIT ?1"
        };

        let mut stmt = self
            .conn
            .prepare(sql)
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "list blocks"))?;
        let map_summary = |r: &rusqlite::Row<'_>| -> rusqlite::Result<BlockSummaryRow> {
            Ok(BlockSummaryRow {
                id: r.get(0)?,
                buffer_id: r.get(1)?,
                buffer_name: r.get(2)?,
                position: r.get(3)?,
                lang: r.get(4)?,
                is_locked: r.get::<_, i64>(5)? != 0,
                public_hint: r.get(6)?,
                display_op_id: r.get(7)?,
                updated_at_ms: r.get(8)?,
            })
        };
        let raw_rows: Vec<BlockSummaryRow> = if let Some(bid) = buf_filter {
            stmt.query_map(params![bid.to_string(), limit as i64], map_summary)
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query blocks"))?
                .filter_map(Result::ok)
                .collect()
        } else {
            stmt.query_map(params![limit as i64], map_summary)
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query blocks"))?
                .filter_map(Result::ok)
                .collect()
        };

        let mut out = Vec::with_capacity(raw_rows.len());
        for row in raw_rows {
            out.push(self.build_summary_dto(
                row.id,
                row.buffer_id,
                row.buffer_name,
                row.position,
                row.lang,
                row.is_locked,
                row.public_hint,
                row.display_op_id,
                row.updated_at_ms,
            )?);
        }
        Ok(out)
    }

    pub fn search_blocks(
        &self,
        query: &str,
        buffer_selector: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BlockSummaryDto>, CoreError> {
        let buf_filter = buffer_selector.map(|s| self.resolve_buffer_id(s)).transpose()?;
        if limit == 0 {
            return Ok(Vec::new());
        }

        let mut out = Vec::new();
        let mut exact_hit_id: Option<String> = None;
        if let Some(exact_blk_id) = parse_exact_block_id_selector(query) {
            let exact_id_str = exact_blk_id.to_string();
            let exact_row: Option<BlockSummaryRow> = self
                .conn
                .query_row(
                    "SELECT b.id, b.buffer_id, buf.name, b.position, b.lang, b.is_locked, b.public_hint, b.display_op_id, b.updated_at_ms
                     FROM blocks b
                     JOIN buffers buf ON buf.id = b.buffer_id
                     WHERE b.id = ?1 AND b.state = 'ACTIVE' AND b.is_locked = 0",
                    [&exact_id_str],
                    |r| {
                        Ok(BlockSummaryRow {
                            id: r.get(0)?,
                            buffer_id: r.get(1)?,
                            buffer_name: r.get(2)?,
                            position: r.get(3)?,
                            lang: r.get(4)?,
                            is_locked: r.get::<_, i64>(5)? != 0,
                            public_hint: r.get(6)?,
                            display_op_id: r.get(7)?,
                            updated_at_ms: r.get(8)?,
                        })
                    },
                )
                .optional()
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "exact block id lookup"))?;
            if let Some(row) = exact_row {
                let matches_buf = buf_filter.is_none_or(|bf| row.buffer_id == bf.to_string());
                if matches_buf {
                    exact_hit_id = Some(row.id.clone());
                    out.push(self.build_summary_dto(
                        row.id,
                        row.buffer_id,
                        row.buffer_name,
                        row.position,
                        row.lang,
                        row.is_locked,
                        row.public_hint,
                        row.display_op_id,
                        row.updated_at_ms,
                    )?);
                }
            }
        }

        if out.len() >= limit {
            return Ok(out);
        }

        let mut stmt = self
            .conn
            .prepare(
                "SELECT DISTINCT b.id, b.buffer_id, buf.name, b.position, b.lang, b.is_locked, b.public_hint, b.display_op_id, b.updated_at_ms
                 FROM blocks_fts f
                 JOIN block_leaves l ON l.rowid = f.rowid
                 JOIN blocks b ON b.id = l.block_id
                 JOIN buffers buf ON buf.id = b.buffer_id
                 WHERE blocks_fts MATCH ?1 AND b.state = 'ACTIVE' AND b.is_locked = 0
                 ORDER BY bm25(blocks_fts)
                 LIMIT ?2",
            )
            .map_err(|e| {
                CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("FTS5 search query error: {e}"),
                    "Check search query syntax",
                )
            })?;

        let raw_rows: Vec<BlockSummaryRow> = stmt
            .query_map(params![query, (limit * 2) as i64], |r| {
                Ok(BlockSummaryRow {
                    id: r.get(0)?,
                    buffer_id: r.get(1)?,
                    buffer_name: r.get(2)?,
                    position: r.get(3)?,
                    lang: r.get(4)?,
                    is_locked: r.get::<_, i64>(5)? != 0,
                    public_hint: r.get(6)?,
                    display_op_id: r.get(7)?,
                    updated_at_ms: r.get(8)?,
                })
            })
            .map_err(|e| {
                CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("FTS5 match failed: {e}"),
                    "Escape special FTS operators with quotes",
                )
            })?
            .filter_map(Result::ok)
            .collect();

        for row in raw_rows {
            if exact_hit_id.as_deref() == Some(row.id.as_str()) {
                continue;
            }
            if let Some(bf) = buf_filter {
                if row.buffer_id != bf.to_string() {
                    continue;
                }
            }
            if out.len() >= limit {
                break;
            }
            out.push(self.build_summary_dto(
                row.id,
                row.buffer_id,
                row.buffer_name,
                row.position,
                row.lang,
                row.is_locked,
                row.public_hint,
                row.display_op_id,
                row.updated_at_ms,
            )?);
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_summary_dto(
        &self,
        id: String,
        buffer_id: String,
        buffer_name: String,
        position: String,
        lang: String,
        is_locked: bool,
        public_hint: Option<String>,
        display_op_id: Option<String>,
        updated_at_ms: i64,
    ) -> Result<BlockSummaryDto, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT op_id, actor, content, body_state FROM block_leaves WHERE block_id = ?1 ORDER BY hlc DESC, op_id DESC")
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query leaves"))?;
        let leaves: Vec<(String, String, Option<String>, String)> = stmt
            .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map leaves"))?
            .filter_map(Result::ok)
            .collect();

        let head_op_ids: Vec<String> = leaves.iter().map(|(o, _, _, _)| o.clone()).collect();
        let has_conflict = leaves.iter().filter(|(_, _, _, bs)| bs != "TOMBSTONE").count() > 1;
        let display_row = display_op_id
            .as_deref()
            .and_then(|d| leaves.iter().find(|(o, _, _, _)| o == d))
            .or_else(|| leaves.first());
        let actor = display_row
            .map(|(_, a, _, _)| a.clone())
            .unwrap_or_else(|| "human".to_string());

        let (byte_size, preview) = if is_locked {
            (None, None)
        } else if let Some((_, _, Some(text), _)) = display_row {
            (Some(text.len()), Some(truncate_preview(text, 240)))
        } else {
            (Some(0), Some(String::new()))
        };

        Ok(BlockSummaryDto {
            id,
            buffer_id,
            buffer_name,
            position,
            lang,
            is_locked,
            redacted: is_locked,
            public_hint,
            head_op_ids,
            display_op_id,
            has_conflict,
            byte_size,
            preview,
            actor,
            updated_at_ms,
        })
    }

    pub fn get_block(&self, block_id_str: &str) -> Result<BlockDetailDto, CoreError> {
        let blk_id = BlockId::parse(block_id_str)?;
        let row: BlockDetailRow = self
            .conn
            .query_row(
                "SELECT buffer_id, position, lang, public_hint, state, is_locked, display_op_id, updated_at_ms, deleted_at_ms
                 FROM blocks WHERE id = ?1",
                [blk_id.to_string()],
                |r| {
                    Ok(BlockDetailRow {
                        buffer_id: r.get(0)?,
                        position: r.get(1)?,
                        lang: r.get(2)?,
                        public_hint: r.get(3)?,
                        state: r.get(4)?,
                        is_locked: r.get::<_, i64>(5)? != 0,
                        display_op_id: r.get(6)?,
                        updated_at_ms: r.get(7)?,
                        deleted_at_ms: r.get(8)?,
                    })
                },
            )
            .optional()
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query block"))?
            .ok_or_else(|| {
                CoreError::new(
                    ErrorCode::NotFound,
                    format!("block '{block_id_str}' not found"),
                    "Run 'mynote ls --json' to list active blocks",
                )
            })?;

        if row.state == "TRASHED" {
            let (_, nb_ms) = self.block_trash_shred_status(&blk_id.to_string());
            return Err(CoreError::new(
                ErrorCode::InTrash,
                format!(
                    "block '{block_id_str}' is in the recycle bin (deleted_at_ms={})",
                    row.deleted_at_ms.unwrap_or(0)
                ),
                format!("Run 'mynote trash restore {block_id_str}' to undo the deletion"),
            )
            .with_details(serde_json::json!({
                "deleted_at_ms": row.deleted_at_ms,
                "shred_not_before_ms": nb_ms,
            })));
        }
        if row.state == "SHREDDED" {
            return Err(CoreError::new(
                ErrorCode::KeyShredded,
                format!("block '{block_id_str}' has been shredded"),
                "Shredded blocks cannot be read or recovered",
            ));
        }

        let is_locked = row.is_locked;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT op_id, hlc, device_id, actor, body_state, tier, content
                 FROM block_leaves WHERE block_id = ?1 ORDER BY hlc DESC, op_id DESC",
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query block_leaves"))?;
        let raw_leaves: Vec<BlockLeafRow> = stmt
            .query_map([blk_id.to_string()], |r| {
                Ok(BlockLeafRow {
                    op_id: r.get(0)?,
                    hlc: r.get(1)?,
                    device_id: r.get(2)?,
                    actor: r.get(3)?,
                    body_state: r.get(4)?,
                    tier: r.get(5)?,
                    content: r.get(6)?,
                })
            })
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map block_leaves"))?
            .filter_map(Result::ok)
            .collect();

        let head_op_ids: Vec<String> = raw_leaves.iter().map(|r| r.op_id.clone()).collect();
        let has_unlocked_concurrent_version = is_locked && raw_leaves.iter().any(|r| r.tier == Some(1));

        let mut versions: Vec<BlockVersionDto> = Vec::new();
        let mut display_content: Option<String> = None;

        for leaf in raw_leaves {
            if leaf.body_state == "TOMBSTONE" {
                continue;
            }
            let is_display = row.display_op_id.as_deref() == Some(leaf.op_id.as_str());
            let exposed_content = if is_locked { None } else { leaf.content };
            if is_display {
                display_content = exposed_content.clone();
            }
            versions.push(BlockVersionDto {
                op_id: leaf.op_id,
                hlc: leaf.hlc,
                device_id: leaf.device_id,
                actor: leaf.actor,
                is_display,
                is_locked: leaf.tier == Some(2),
                key_id: None,
                content: exposed_content,
                mnb1_b64: None,
                mnw1_b64: None,
            });
        }

        // Display version ALWAYS first
        versions.sort_by(|a, b| {
            b.is_display
                .cmp(&a.is_display)
                .then_with(|| (&b.hlc, &b.op_id).cmp(&(&a.hlc, &a.op_id)))
        });

        let has_conflict = versions.len() > 1;

        Ok(BlockDetailDto {
            id: blk_id.to_string(),
            buffer_id: row.buffer_id,
            position: row.position,
            lang: row.lang,
            is_locked,
            redacted: is_locked,
            has_unlocked_concurrent_version,
            public_hint: row.public_hint,
            head_op_ids,
            display_op_id: row.display_op_id,
            has_conflict,
            content: display_content,
            versions,
            updated_at_ms: row.updated_at_ms,
        })
    }

    pub fn update_block(
        &mut self,
        block_id_str: &str,
        new_content: &str,
        expected_heads: &[String],
        force: bool,
        actor: &str,
    ) -> Result<WriteReceipt, CoreError> {
        let detail = self.get_block(block_id_str)?;
        self.check_bootstrap_gate(EntityType::Block, &detail.id, OpType::Update)?;
        if detail.is_locked {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                format!("block '{block_id_str}' is locked (Tier 2 Vault)"),
                "Unlock the block interactively in desktop UI or TTY before editing",
            ));
        }
        if !force && detail.versions.iter().any(|v| v.content.is_none()) {
            return Err(CoreError::new(
                ErrorCode::KeyMissing,
                format!(
                    "block '{block_id_str}' has unreadable leaves (KEY_UNAVAILABLE or DECRYPT_FAILED); refusing plaintext overwrite"
                ),
                "Sync missing keys or unlock keyring before editing this block",
            ));
        }
        let actual_set: BTreeSet<String> = detail.head_op_ids.iter().cloned().collect();
        if !force {
            let expected_set: BTreeSet<String> = expected_heads.iter().cloned().collect();
            if expected_set != actual_set {
                return Err(CoreError::new(
                    ErrorCode::HeadMismatch,
                    format!("block {block_id_str} heads changed concurrently"),
                    format!(
                        "Run 'mynote block get {block_id_str} --json' to inspect latest versions, then retry with --expected-head {}",
                        detail.head_op_ids.join(" --expected-head ")
                    ),
                )
                .with_details(serde_json::json!({
                    "expected_heads": expected_heads,
                    "actual_heads": detail.head_op_ids,
                })));
            }
        }

        let blk_id = BlockId::parse(block_id_str)?;
        let key_id = self.find_active_block_key(blk_id)?;
        let bdek = self.unwrap_tier1_bdek(key_id)?;

        let parents: Vec<OpId> = detail
            .head_op_ids
            .iter()
            .map(|s| OpId::parse(s))
            .collect::<Result<_, _>>()?;
        let now = now_ms();
        let op_id = OpId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let hlc = self.hlc_clock.tick(now);
        let smk_kid = self.current_smk_kid;
        let smk = self.current_smk()?.clone();

        let mnb1 = encrypt_mnb1(
            blk_id.as_bytes(),
            op_id,
            key_id,
            &bdek,
            new_content,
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
                buffer_id: None,
                position: None,
                lang: None,
                public_hint: None,
                tier: 1,
                key_id,
                mnb1,
            },
        };
        let mns1 = encrypt_mns1(smk_kid, &smk, op_id, &self.device_id, &inner, rand_bytes::<24>()?)?;
        self.insert_sync_op(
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
        let mat = self.rematerialize_block(blk_id)?;
        self.refresh_mirror()?;

        Ok(WriteReceipt {
            block_id: mat.id.to_string(),
            op_id: op_id.to_string(),
            head_op_ids: mat.head_op_ids().into_iter().map(|o| o.to_string()).collect(),
            buffer_id: mat.buffer_id.to_string(),
            idempotent_replay: None,
        })
    }

    pub fn append_block(
        &mut self,
        block_id_str: &str,
        suffix: &str,
        expected_heads: Option<&[String]>,
        actor: &str,
    ) -> Result<WriteReceipt, CoreError> {
        let detail = self.get_block(block_id_str)?;
        self.check_bootstrap_gate(EntityType::Block, &detail.id, OpType::Update)?;
        if detail.is_locked {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                format!("block '{block_id_str}' is locked"),
                "Unlock the block before appending",
            ));
        }
        if detail.has_conflict {
            return Err(CoreError::new(
                ErrorCode::ConflictPresent,
                format!("block '{block_id_str}' has {} concurrent versions", detail.versions.len()),
                format!(
                    "Inspect with 'mynote block get {block_id_str} --json', then merge via 'mynote block update {block_id_str} --expected-head ...'"
                ),
            ));
        }
        let heads = match expected_heads {
            Some(h) if !h.is_empty() => h.to_vec(),
            _ => detail.head_op_ids.clone(),
        };
        let mut combined = detail.content.ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                format!(
                    "block '{block_id_str}' content is unreadable; refusing to append over unavailable body"
                ),
                "Sync missing keys or unlock keyring before modifying this block",
            )
        })?;
        if !combined.is_empty() && !combined.ends_with('\n') && !suffix.starts_with('\n') {
            combined.push('\n');
        }
        combined.push_str(suffix);
        self.update_block(block_id_str, &combined, &heads, false, actor)
    }

    pub fn move_block(
        &mut self,
        block_id_str: &str,
        to_buf: Option<&str>,
        after_id: Option<&str>,
        before_id: Option<&str>,
        lang: Option<&str>,
        actor: &str,
    ) -> Result<WriteReceipt, CoreError> {
        let detail = self.get_block(block_id_str)?;
        self.check_bootstrap_gate(EntityType::Block, &detail.id, OpType::SetMeta)?;
        let blk_id = BlockId::parse(block_id_str)?;
        let current_buf = BufferId::parse(&detail.buffer_id)?;
        let target_buf = match to_buf {
            Some(s) => self.resolve_buffer_id(s)?,
            None => current_buf,
        };
        let moving_across_buffers = target_buf != current_buf;
        let new_pos = if after_id.is_some() || before_id.is_some() || moving_across_buffers {
            Some(self.compute_block_position_for(target_buf, Some(&detail.id), after_id, before_id)?)
        } else {
            None
        };

        if !moving_across_buffers && new_pos.is_none() && lang.is_none() {
            return Ok(WriteReceipt {
                block_id: detail.id,
                op_id: detail
                    .display_op_id
                    .or_else(|| detail.head_op_ids.first().cloned())
                    .unwrap_or_default(),
                head_op_ids: detail.head_op_ids,
                buffer_id: detail.buffer_id,
                idempotent_replay: Some(true),
            });
        }

        let now = now_ms();
        let op_id = OpId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let hlc = self.hlc_clock.tick(now);
        let smk_kid = self.current_smk_kid;
        let smk = self.current_smk()?.clone();

        let inner = InnerOpV1 {
            v: 1,
            entity_type: EntityType::Block,
            entity_id: blk_id.to_string(),
            op_type: OpType::SetMeta,
            parent_op_ids: vec![],
            hlc: hlc.clone(),
            actor: actor.to_string(),
            body: OpBodyV1::BlockMeta {
                buffer_id: moving_across_buffers.then_some(target_buf),
                position: new_pos,
                lang: lang.map(str::to_string),
                public_hint: None,
            },
        };
        let mns1 = encrypt_mns1(smk_kid, &smk, op_id, &self.device_id, &inner, rand_bytes::<24>()?)?;
        self.insert_sync_op(
            op_id,
            None,
            EntityType::Block,
            &blk_id.to_string(),
            &[],
            OpType::SetMeta,
            &hlc,
            actor,
            None,
            smk_kid,
            &mns1,
            now as i64,
        )?;
        let mat = self.rematerialize_block(blk_id)?;
        self.refresh_mirror()?;

        Ok(WriteReceipt {
            block_id: mat.id.to_string(),
            op_id: op_id.to_string(),
            head_op_ids: mat.head_op_ids().into_iter().map(|o| o.to_string()).collect(),
            buffer_id: mat.buffer_id.to_string(),
            idempotent_replay: None,
        })
    }

    pub fn delete_block(
        &mut self,
        block_id_str: &str,
        expected_heads: Option<&[String]>,
        actor: &str,
    ) -> Result<DeleteReceipt, CoreError> {
        let detail = self.get_block(block_id_str)?;
        self.check_bootstrap_gate(EntityType::Block, &detail.id, OpType::Delete)?;
        if let Some(exp) = expected_heads {
            if !exp.is_empty() {
                let exp_set: BTreeSet<String> = exp.iter().cloned().collect();
                let act_set: BTreeSet<String> = detail.head_op_ids.iter().cloned().collect();
                if exp_set != act_set {
                    return Err(CoreError::new(
                        ErrorCode::HeadMismatch,
                        format!("block {block_id_str} heads changed concurrently"),
                        format!("Run 'mynote block get {block_id_str} --json' and retry"),
                    )
                    .with_details(serde_json::json!({
                        "expected_heads": exp,
                        "actual_heads": detail.head_op_ids,
                    })));
                }
            }
        }
        let blk_id = BlockId::parse(block_id_str)?;
        let parents: Vec<OpId> = detail
            .head_op_ids
            .iter()
            .map(|s| OpId::parse(s))
            .collect::<Result<_, _>>()?;
        let now = now_ms();
        let op_id = OpId::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let hlc = self.hlc_clock.tick(now);
        let smk_kid = self.current_smk_kid;
        let smk = self.current_smk()?.clone();

        let inner = InnerOpV1 {
            v: 1,
            entity_type: EntityType::Block,
            entity_id: blk_id.to_string(),
            op_type: OpType::Delete,
            parent_op_ids: parents.clone(),
            hlc: hlc.clone(),
            actor: actor.to_string(),
            body: OpBodyV1::Tombstone {
                deleted_at_ms: now as i64,
            },
        };
        let mns1 = encrypt_mns1(smk_kid, &smk, op_id, &self.device_id, &inner, rand_bytes::<24>()?)?;
        self.insert_sync_op(
            op_id,
            None,
            EntityType::Block,
            &blk_id.to_string(),
            &parents,
            OpType::Delete,
            &hlc,
            actor,
            None,
            smk_kid,
            &mns1,
            now as i64,
        )?;
        let mat = self.rematerialize_block(blk_id)?;
        let (shred_state, shred_not_before_ms) = if self.key_self_check()?.0 {
            let keys = self.collect_entity_unshredded_key_ids(EntityType::Block, &blk_id.to_string())?;
            if keys.is_empty() {
                ("unscheduled".to_string(), None)
            } else {
                self.queue_local_shred_marks(&keys, mynote_core::vault::T_GRACE_DEFAULT_MS, now as i64)?;
                ("pending_sync".to_string(), None)
            }
        } else {
            ("withheld_self_check".to_string(), None)
        };
        self.refresh_mirror()?;

        Ok(DeleteReceipt {
            block_id: mat.id.to_string(),
            op_id: op_id.to_string(),
            head_op_ids: mat.head_op_ids().into_iter().map(|o| o.to_string()).collect(),
            buffer_id: mat.buffer_id.to_string(),
            in_trash: true,
            shred_not_before_ms,
            shred_state,
        })
    }
}
