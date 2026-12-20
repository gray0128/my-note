use super::*;

impl LocalStore {
    pub(crate) fn current_smk(&self) -> Result<&Zeroizing<[u8; 32]>, CoreError> {
        self.smks.get(&self.current_smk_kid).ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                format!("SMK generation {} missing from local store", self.current_smk_kid),
                "Run 'mynote keyring unlock' with your 24-word recovery bundle",
            )
        })
    }

    pub(super) fn load_key_table(&self) -> Result<KeyTableState, CoreError> {
        let mut kt = KeyTableState::default();
        let mut stmt = self
            .conn
            .prepare("SELECT key_id, wrap_gen, key_record, created_at_ms FROM block_keys")
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query block_keys"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<Vec<u8>>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map block_keys"))?;
        for row in rows {
            let (kid, wrap_gen, key_record, created_at_ms) =
                row.map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "row block_keys"))?;
            kt.insert_record(KeyRecordRow {
                key_id: KeyId::parse(&kid)?,
                wrap_gen: wrap_gen as u32,
                key_record,
                created_at_ms,
            });
        }
        for mark in self.load_shred_marks(true)? {
            kt.insert_mark(mark);
        }
        if let Ok(mut mstmt) = self.conn.prepare("SELECT kind, gen, blob FROM key_material") {
            if let Ok(mrows) = mstmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            }) {
                for mrow in mrows.flatten() {
                    match mrow.0.as_str() {
                        "keyring" => kt.update_keyring_material(mrow.1 as u32, mrow.2),
                        "vault_header" => kt.update_vault_header_material(mrow.1, mrow.2),
                        _ => {}
                    }
                }
            }
        }
        Ok(kt)
    }

    pub(super) fn unwrap_key_record_full(&self, key_id: KeyId) -> Result<KeyRecordV1, CoreError> {
        let row: Option<(i64, Option<Vec<u8>>)> = self
            .conn
            .query_row(
                "SELECT wrap_gen, key_record FROM block_keys WHERE key_id = ?1",
                [key_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "lookup key_id"))?;
        let (wrap_gen, maybe_mnr1) = row.ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                format!("key {key_id} not found"),
                "Run 'mynote sync pull'",
            )
        })?;
        let mnr1 = maybe_mnr1.ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyShredded,
                format!("key {key_id} has been permanently shredded"),
                "Shredded blocks cannot be recovered after the grace period",
            )
        })?;
        let smk_kid = SmkKid::from_bytes(peek_envelope_kid(MAGIC_MNR1, &mnr1)?);
        let smk = self.smks.get(&smk_kid).ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                format!("SMK generation {smk_kid} missing locally"),
                "Run 'mynote keyring unlock'",
            )
        })?;
        decrypt_mnr1(smk_kid, smk, key_id, wrap_gen as u32, &mnr1)
    }

    pub(super) fn unwrap_bdek(&self, key_id: KeyId) -> Result<(u8, Vec<u8>), CoreError> {
        let rec = self.unwrap_key_record_full(key_id)?;
        Ok((rec.tier, rec.bdek))
    }

    /// Unwrap a Tier 1 32-byte BDEK, rejecting Tier 2 Vault keys (`BlockLocked`) and malformed lengths (`IntegrityError`).
    pub(super) fn unwrap_tier1_bdek(&self, key_id: KeyId) -> Result<Zeroizing<[u8; 32]>, CoreError> {
        let (tier, bdek_vec) = self.unwrap_bdek(key_id)?;
        if tier != 1 {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                format!("key {key_id} belongs to Tier {tier} Vault and cannot be unwrapped on Tier 1 path"),
                "Unlock Vault in the desktop UI before editing locked blocks",
            ));
        }
        if bdek_vec.len() != 32 {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                format!("invalid Tier 1 BDEK length {} for key {key_id}", bdek_vec.len()),
                "Verify key integrity or restore from backup",
            ));
        }
        let mut bdek = Zeroizing::new([0u8; 32]);
        bdek.copy_from_slice(&bdek_vec);
        Ok(bdek)
    }

    pub(super) fn load_entity_decoded_ops(
        &self,
        entity_type: EntityType,
        entity_id: &str,
    ) -> Result<Vec<DecodedOp>, CoreError> {
        let et = match entity_type {
            EntityType::Buffer => "buffer",
            EntityType::Block => "block",
        };
        let mut stmt = self
            .conn
            .prepare(
                "SELECT op_id, device_id, key_id, smk_kid, envelope, created_at_ms
                 FROM sync_ops WHERE entity_type = ?1 AND entity_id = ?2 ORDER BY hlc ASC",
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "query sync_ops"))?;
        let rows = stmt
            .query_map(params![et, entity_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map sync_ops"))?;

        let mut out = Vec::new();
        for row in rows {
            let (op_id_s, dev_s, key_s, smk_s, env, created_at_ms) =
                row.map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "read sync_op"))?;
            let op_id = OpId::parse(&op_id_s)?;
            let device_id = DeviceId::parse(dev_s)?;
            let key_id = key_s.as_deref().map(KeyId::parse).transpose()?;
            let smk_kid = SmkKid::parse(&smk_s)?;
            if let Some(smk) = self.smks.get(&smk_kid) {
                if let Ok(inner) = decrypt_mns1(smk_kid, smk, op_id, &device_id, key_id, &env) {
                    out.push(DecodedOp {
                        op_id,
                        device_id,
                        created_at_ms,
                        inner,
                    });
                }
            }
        }
        Ok(out)
    }

    pub(super) fn rematerialize_block(&self, block_id: BlockId) -> Result<MaterializedBlock, CoreError> {
        let kt = self.load_key_table()?;
        self.rematerialize_block_with_kt(block_id, &kt)
    }

    pub(super) fn rematerialize_block_with_kt(
        &self,
        block_id: BlockId,
        kt: &KeyTableState,
    ) -> Result<MaterializedBlock, CoreError> {
        let decoded = self.load_entity_decoded_ops(EntityType::Block, &block_id.to_string())?;
        let has_unshredded_key: bool = decoded
            .iter()
            .filter_map(|d| d.inner.key_id())
            .any(|k| !kt.is_shredded(&k));

        let mat = materialize_block(
            block_id,
            &decoded,
            has_unshredded_key,
            |op_id, kid, tier, mnb1| {
                if kt.is_shredded(&kid) {
                    return LeafBody::KeyUnavailable {
                        key_id: kid,
                        shredded: true,
                    };
                }
                match tier {
                    2 => match self.unwrap_key_record_full(kid) {
                        Ok(rec) if rec.tier == 2 && rec.bdek.len() == 93 => LeafBody::Sealed {
                            key_id: kid,
                            mnb1: mnb1.to_vec(),
                        },
                        Ok(_) => LeafBody::DecryptFailed {
                            error_code: ErrorCode::IntegrityError.as_str().to_string(),
                        },
                        Err(e) if e.code() == ErrorCode::KeyShredded => LeafBody::KeyUnavailable {
                            key_id: kid,
                            shredded: true,
                        },
                        Err(_) => LeafBody::KeyUnavailable {
                            key_id: kid,
                            shredded: false,
                        },
                    },
                    1 => match self.unwrap_bdek(kid) {
                        Ok((1, bdek_vec)) if bdek_vec.len() == 32 => {
                            let mut bdek = Zeroizing::new([0u8; 32]);
                            bdek.copy_from_slice(&bdek_vec);
                            match decrypt_mnb1(block_id.as_bytes(), op_id, kid, &bdek, mnb1) {
                                Ok(pt) => LeafBody::Plaintext(pt),
                                Err(e) => LeafBody::DecryptFailed {
                                    error_code: e.code().as_str().to_string(),
                                },
                            }
                        }
                        Ok(_) => LeafBody::DecryptFailed {
                            error_code: ErrorCode::IntegrityError.as_str().to_string(),
                        },
                        Err(e) if e.code() == ErrorCode::KeyShredded => LeafBody::KeyUnavailable {
                            key_id: kid,
                            shredded: true,
                        },
                        Err(_) => LeafBody::KeyUnavailable {
                            key_id: kid,
                            shredded: false,
                        },
                    },
                    _ => LeafBody::DecryptFailed {
                        error_code: ErrorCode::IntegrityError.as_str().to_string(),
                    },
                }
            },
        )
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("block {block_id} not found"),
                "Check block ID",
            )
        })?;

        let state_str = match mat.state {
            BlockState::Active => "ACTIVE",
            BlockState::Trashed => "TRASHED",
            BlockState::Shredded => "SHREDDED",
        };

        self.conn
            .execute_batch("SAVEPOINT mynote_remat_block;")
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "savepoint remat_block"))?;

        let write_res: Result<(), CoreError> = (|| {
            // Remove old FTS entries for this block's leaves BEFORE replacing block_leaves
            self.conn
                .execute(
                    "DELETE FROM blocks_fts WHERE rowid IN (SELECT rowid FROM block_leaves WHERE block_id = ?1)",
                    [block_id.to_string()],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "cleanup fts"))?;

            self.conn
                .execute(
                    "INSERT INTO blocks (
                        id, buffer_id, position, lang, public_hint,
                        buffer_id_hlc, position_hlc, lang_hlc, public_hint_hlc,
                        state, is_locked, display_op_id, leaf_count, updated_at_ms, deleted_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                     ON CONFLICT(id) DO UPDATE SET
                        buffer_id=excluded.buffer_id, position=excluded.position, lang=excluded.lang,
                        public_hint=excluded.public_hint, buffer_id_hlc=excluded.buffer_id_hlc,
                        position_hlc=excluded.position_hlc, lang_hlc=excluded.lang_hlc,
                        public_hint_hlc=excluded.public_hint_hlc, state=excluded.state,
                        is_locked=excluded.is_locked, display_op_id=excluded.display_op_id,
                        leaf_count=excluded.leaf_count, updated_at_ms=excluded.updated_at_ms,
                        deleted_at_ms=excluded.deleted_at_ms",
                    params![
                        mat.id.to_string(),
                        mat.buffer_id.to_string(),
                        mat.position,
                        mat.lang,
                        mat.public_hint,
                        mat.field_hlc.buffer_id.canonical_string(),
                        mat.field_hlc.position.canonical_string(),
                        mat.field_hlc.lang.canonical_string(),
                        mat.field_hlc.public_hint.canonical_string(),
                        state_str,
                        if mat.is_locked { 1i64 } else { 0i64 },
                        mat.display_op_id.map(|o| o.to_string()),
                        mat.leaves.len() as i64,
                        mat.updated_at_ms,
                        mat.deleted_at_ms,
                    ],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "upsert blocks"))?;

            self.conn
                .execute(
                    "DELETE FROM block_leaves WHERE block_id = ?1",
                    [block_id.to_string()],
                )
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "clear block_leaves")
                })?;

            for leaf in &mat.leaves {
                let row = match &leaf.body {
                    LeafBody::Plaintext(s) => {
                        let kid = decoded
                            .iter()
                            .find(|d| d.op_id == leaf.op_id)
                            .and_then(|d| d.inner.key_id())
                            .map(|k| k.to_string());
                        LeafInsertRow {
                            body_state: "PLAINTEXT",
                            tier: Some(1),
                            key_id: kid,
                            content: Some(s.as_str()),
                            ciphertext: None,
                        }
                    }
                    LeafBody::Sealed { key_id, mnb1 } => LeafInsertRow {
                        body_state: "SEALED",
                        tier: Some(2),
                        key_id: Some(key_id.to_string()),
                        content: None,
                        ciphertext: Some(mnb1.as_slice()),
                    },
                    LeafBody::Tombstone { .. } => LeafInsertRow {
                        body_state: "TOMBSTONE",
                        tier: None,
                        key_id: None,
                        content: None,
                        ciphertext: None,
                    },
                    LeafBody::KeyUnavailable { key_id, .. } => LeafInsertRow {
                        body_state: "KEY_UNAVAILABLE",
                        tier: leaf.tier.map(i64::from),
                        key_id: Some(key_id.to_string()),
                        content: None,
                        ciphertext: None,
                    },
                    LeafBody::DecryptFailed { .. } => LeafInsertRow {
                        body_state: "DECRYPT_FAILED",
                        tier: leaf.tier.map(i64::from),
                        key_id: None,
                        content: None,
                        ciphertext: None,
                    },
                };

                self.conn
                    .execute(
                        "INSERT INTO block_leaves
                         (block_id, op_id, hlc, device_id, actor, body_state, tier, key_id, content, ciphertext)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                        params![
                            mat.id.to_string(),
                            leaf.op_id.to_string(),
                            leaf.hlc.canonical_string(),
                            leaf.device_id.as_str(),
                            leaf.actor,
                            row.body_state,
                            row.tier,
                            row.key_id,
                            row.content,
                            row.ciphertext,
                        ],
                    )
                    .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert block_leaf"))?;

                // FTS5 INVARIANT: ONLY index ACTIVE unlocked PLAINTEXT leaves!
                if mat.state == BlockState::Active && !mat.is_locked {
                    if let LeafBody::Plaintext(pt) = &leaf.body {
                        let rowid = self.conn.last_insert_rowid();
                        self.conn
                            .execute(
                                "INSERT INTO blocks_fts (rowid, content, public_hint) VALUES (?1, ?2, ?3)",
                                params![rowid, pt, mat.public_hint.as_deref().unwrap_or("")],
                            )
                            .map_err(|e| {
                                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert fts")
                            })?;
                    }
                }
            }
            Ok(())
        })();

        match write_res {
            Ok(()) => {
                self.conn
                    .execute_batch("RELEASE SAVEPOINT mynote_remat_block;")
                    .map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "release savepoint")
                    })?;
                Ok(mat)
            }
            Err(e) => {
                let _ = self.conn.execute_batch(
                    "ROLLBACK TO SAVEPOINT mynote_remat_block; RELEASE SAVEPOINT mynote_remat_block;",
                );
                Err(e)
            }
        }
    }

    pub(super) fn rematerialize_buffer(&self, buffer_id: BufferId) -> Result<MaterializedBuffer, CoreError> {
        let kt = self.load_key_table()?;
        self.rematerialize_buffer_with_kt(buffer_id, &kt)
    }

    pub(super) fn rematerialize_buffer_with_kt(
        &self,
        buffer_id: BufferId,
        kt: &KeyTableState,
    ) -> Result<MaterializedBuffer, CoreError> {
        let decoded = self.load_entity_decoded_ops(EntityType::Buffer, &buffer_id.to_string())?;
        let has_unshredded_key = decoded
            .iter()
            .filter_map(|d| d.inner.key_id())
            .any(|k| !kt.is_shredded(&k));

        let mat = materialize_buffer(buffer_id, &decoded, has_unshredded_key, |op_id, kid, mnb1| {
            let (1, bdek_vec) = self.unwrap_bdek(kid).ok()? else {
                return None;
            };
            if bdek_vec.len() != 32 {
                return None;
            }
            let mut bdek = Zeroizing::new([0u8; 32]);
            bdek.copy_from_slice(&bdek_vec);
            decrypt_mnb1(buffer_id.as_bytes(), op_id, kid, &bdek, mnb1).ok()
        })
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("buffer {buffer_id} not found"),
                "Check buffer ID",
            )
        })?;

        let state_str = match mat.state {
            BlockState::Active => "ACTIVE",
            BlockState::Trashed => "TRASHED",
            BlockState::Shredded => "SHREDDED",
        };
        self.conn
            .execute(
                "INSERT INTO buffers (id, name, key_id, position, name_hlc, position_hlc, state, updated_at_ms, deleted_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                    name=excluded.name, key_id=excluded.key_id, position=excluded.position,
                    name_hlc=excluded.name_hlc, position_hlc=excluded.position_hlc,
                    state=excluded.state, updated_at_ms=excluded.updated_at_ms,
                    deleted_at_ms=excluded.deleted_at_ms",
                params![
                    mat.id.to_string(),
                    mat.name,
                    mat.key_id.to_string(),
                    mat.position,
                    mat.field_hlc.name.canonical_string(),
                    mat.field_hlc.position.canonical_string(),
                    state_str,
                    mat.updated_at_ms,
                    mat.deleted_at_ms,
                ],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "upsert buffer"))?;
        Ok(mat)
    }

    /// Default-on unidirectional read-only Markdown mirror (`F-19`).
    /// Atomically projects ACTIVE unlocked blocks to `<data_dir>/mirror/<buffer>.md`;
    /// locked blocks output ONLY a redacted placeholder comment; trashed/deleted items removed.
    pub fn refresh_mirror(&self) -> Result<(), CoreError> {
        let mirror_dir = self.data_dir.join("mirror");
        std::fs::create_dir_all(&mirror_dir).ok();
        let active_buffers = self.list_buffers()?;
        let mut live_filenames = BTreeSet::new();

        for buf in &active_buffers {
            let fname = format!("{}.md", sanitize_mirror_name(&buf.name));
            live_filenames.insert(fname.clone());
            let mut md = format!("# {}\n\n", buf.name);

            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, lang, is_locked, public_hint, display_op_id
                     FROM blocks
                     WHERE buffer_id = ?1 AND state = 'ACTIVE'
                     ORDER BY position COLLATE BINARY ASC, id ASC",
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "mirror query"))?;
            let rows = stmt
                .query_map([&buf.id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                })
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "mirror rows"))?;

            for row in rows {
                let (blk_id, lang, is_locked, hint, disp_op) =
                    row.map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "mirror row"))?;
                if is_locked != 0 {
                    let h = hint.as_deref().unwrap_or("locked");
                    md.push_str(&format!("<!-- LOCKED BLOCK: {blk_id} (hint: {h}) -->\n\n"));
                } else if let Some(op_id) = disp_op {
                    let content: Option<String> = self
                        .conn
                        .query_row(
                            "SELECT content FROM block_leaves WHERE block_id = ?1 AND op_id = ?2 AND body_state = 'PLAINTEXT'",
                            params![blk_id, op_id],
                            |r| r.get(0),
                        )
                        .optional()
                        .unwrap_or(None);
                    if let Some(body) = content {
                        md.push_str(&format!("<!-- BLOCK: {blk_id} lang={lang} -->\n"));
                        if lang == "markdown" || lang == "text" {
                            md.push_str(&body);
                            md.push_str("\n\n");
                        } else {
                            md.push_str(&format!("```{lang}\n{body}\n```\n\n"));
                        }
                    }
                }
            }

            let target = mirror_dir.join(&fname);
            let tmp = mirror_dir.join(format!(".{fname}.tmp"));
            std::fs::write(&tmp, md.as_bytes()).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("mirror write failed: {e}"),
                    "Check disk space",
                )
            })?;
            std::fs::rename(&tmp, &target).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("mirror rename failed: {e}"),
                    "Check mirror dir",
                )
            })?;
        }

        // Remove stale mirror files for deleted/renamed buffers
        if let Ok(entries) = std::fs::read_dir(&mirror_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().is_some_and(|e| e == "md") {
                    if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                        if !live_filenames.contains(name) {
                            let _ = std::fs::remove_file(p);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
