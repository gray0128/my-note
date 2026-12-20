use super::*;

impl LocalStore {
    /// Import Heynote 1.x / 2.x buffers losslessly (`M1-5`, Issue #6).
    pub fn import_heynote(
        &mut self,
        path: &Path,
        buffer_override: Option<&str>,
        dry_run: bool,
        actor: &str,
    ) -> Result<ImportSummaryDto, CoreError> {
        let parsed: Vec<ParsedHeynoteBuffer> = load_heynote_path(path, buffer_override)?;
        let mut duplicate_sources = Vec::new();
        let mut buffers_imported = 0usize;
        let mut blocks_imported = 0usize;

        for buf in &parsed {
            let meta_key = format!("imported_heynote_hash:{}", buf.source_hash);
            let already: Option<String> = self
                .conn
                .query_row("SELECT value FROM local_meta WHERE key = ?1", [&meta_key], |r| {
                    r.get(0)
                })
                .optional()
                .unwrap_or(None);
            if already.is_some() {
                duplicate_sources.push(buf.buffer_name.clone());
            }

            if dry_run {
                buffers_imported += 1;
                blocks_imported += buf.blocks.len();
                continue;
            }

            let target_buf_id = match self.resolve_buffer_id(&buf.buffer_name) {
                Ok(id) => id.to_string(),
                Err(_) => self.create_buffer(&buf.buffer_name, None, actor)?.id,
            };
            buffers_imported += 1;
            for blk in &buf.blocks {
                self.add_block(&target_buf_id, &blk.content, Some(&blk.lang), None, actor, None)?;
                blocks_imported += 1;
            }
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO local_meta (key, value) VALUES (?1, ?2)",
                    params![meta_key, buf.buffer_name],
                )
                .ok();
        }

        Ok(ImportSummaryDto {
            dry_run,
            buffers_imported,
            blocks_imported,
            duplicate_sources,
        })
    }

    /// Rotate SMK generation by sealing a new SMK via device-stored `recovery_pk` (NO 24 words required!),
    /// re-wrapping all active `block_keys` with `wrap_gen + 1`, and PERMANENTLY retaining old SMK generations (`F-05`).
    /// Fully atomic: decrypts/re-wraps all keys in memory first, persists the new SMK alongside old SMKs
    /// on disk (`0600` + `fsync`), then commits all SQLite updates inside a single `BEGIN IMMEDIATE` transaction.
    pub fn rotate_smk(&mut self) -> Result<(u32, SmkKid), CoreError> {
        let now = now_ms();
        let mut kr = self.current_keyring()?;
        let new_smk_kid = SmkKid::from_ulid(self.ulid_gen.next(now, rand_bytes::<10>()?));
        let new_smk = Zeroizing::new(rand_bytes::<32>()?);
        let sealed = seal_mnrs(
            &kr.recovery_pk,
            MNRS_KIND_SMK,
            new_smk_kid.as_bytes(),
            &new_smk,
            rand_bytes::<32>()?,
            rand_bytes::<24>()?,
        )?;

        kr.keyring_gen += 1;
        kr.current_smk_kid = new_smk_kid;
        kr.smk_entries.push(sealed);

        // Phase 1: Decrypt & re-wrap ALL active keys in memory before mutating disk or SQLite.
        let active_keys: Vec<(String, i64, Vec<u8>)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT key_id, wrap_gen, key_record FROM block_keys WHERE key_record IS NOT NULL")
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "scan keys for rotate")
                })?;
            let rows: Vec<(String, i64, Vec<u8>)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map keys for rotate"))?
                .filter_map(Result::ok)
                .collect();
            rows
        };

        let mut rewrapped_rows: Vec<(String, Vec<u8>)> = Vec::with_capacity(active_keys.len());
        for (kid_s, old_gen, mnr1) in active_keys {
            let kid = KeyId::parse(&kid_s)?;
            let old_smk_kid = SmkKid::from_bytes(peek_envelope_kid(MAGIC_MNR1, &mnr1)?);
            let old_smk = self.smks.get(&old_smk_kid).ok_or_else(|| {
                CoreError::new(
                    ErrorCode::KeyMissing,
                    format!("missing old SMK {old_smk_kid}"),
                    "Unlock keyring before rotating SMK",
                )
            })?;
            let rec = decrypt_mnr1(old_smk_kid, old_smk, kid, old_gen as u32, &mnr1)?;
            let rewrapped = encrypt_mnr1(new_smk_kid, &new_smk, kr.keyring_gen, &rec, rand_bytes::<24>()?)?;
            rewrapped_rows.push((kid_s, rewrapped));
        }

        let kr_blob = rmp_serde::to_vec_named(&kr)
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "encode keyring"))?;

        // Phase 2: Persist new SMK generation (retaining all old generations) BEFORE SQLite commit.
        let smk_path = self.data_dir.join("smk_keyring.local.json");
        let mut next_smks = self.smks.clone();
        next_smks.insert(new_smk_kid, new_smk);
        Self::save_local_smks(&smk_path, new_smk_kid, &next_smks)?;

        // Phase 3: Commit all re-wrapped keys, keyring blob, and drill flag atomically in SQLite.
        let tx_res: Result<(), CoreError> = (|| {
            self.conn
                .execute_batch("BEGIN IMMEDIATE;")
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "begin rotate_smk"))?;
            let body: Result<(), CoreError> = (|| {
                for (kid_s, rewrapped) in &rewrapped_rows {
                    self.conn
                        .execute(
                            "UPDATE block_keys SET wrap_gen = ?1, key_record = ?2, server_acked = 0 WHERE key_id = ?3",
                            params![kr.keyring_gen as i64, rewrapped, kid_s],
                        )
                        .map_err(|e| {
                            CoreError::new(ErrorCode::IntegrityError, e.to_string(), "rewrap block_key")
                        })?;
                }
                self.conn
                    .execute(
                        "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('keyring', ?1, ?2, ?3)",
                        params![kr.keyring_gen as i64, kr_blob, now as i64],
                    )
                    .map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save rotated keyring")
                    })?;
                self.conn
                    .execute(
                        "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('recovery_drill_due', '1')",
                        [],
                    )
                    .map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "set recovery_drill_due")
                    })?;
                Ok(())
            })();
            match body {
                Ok(()) => self.conn.execute_batch("COMMIT;").map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "commit rotate_smk")
                }),
                Err(e) => {
                    let _ = self.conn.execute_batch("ROLLBACK;");
                    Err(e)
                }
            }
        })();

        if let Err(e) = tx_res {
            // Roll back current_smk_kid pointer on disk while retaining old SMKs intact.
            let _ = Self::save_local_smks(&smk_path, self.current_smk_kid, &self.smks);
            return Err(e);
        }

        self.smks = next_smks;
        self.current_smk_kid = new_smk_kid;
        Ok((kr.keyring_gen, new_smk_kid))
    }

    /// Offline sandbox recovery drill (`mynote recovery drill`, read-only on user notes, updates drill timestamp).
    pub fn recovery_drill(&self, words: &str) -> Result<RecoveryDrillDto, CoreError> {
        let kp = RecoveryKeypair::from_mnemonic_words(words)?;
        let kr = self.current_keyring()?;
        let unsealed = kp.unseal_all_smks(&kr)?;
        if unsealed.len() != kr.smk_entries.len() {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                "recovery bundle did not unseal all SMK generations",
                "Verify recovery bundle matches this vault",
            ));
        }
        let vh_blob: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT blob FROM key_material WHERE kind = 'vault_header'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or(None);
        let has_vault = if let Some(blob) = vh_blob {
            let vh: mynote_core::crypto::VaultHeaderV1 = rmp_serde::from_slice(&blob).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("corrupt VaultHeaderV1 during recovery drill: {e}"),
                    "Sync the latest VaultHeaderV1",
                )
            })?;
            let _ = mynote_core::vault::unseal_vault_with_recovery(&kp, &vh)?;
            true
        } else {
            false
        };
        let drilled_at_ms = now_ms() as i64;
        if self.get_local_meta("space_owner_pk").is_none() {
            let _ = self.set_local_meta("space_owner_pk", &kp.owner_pk_hex());
        }
        let _ = self.set_local_meta("recovery_drill_due", "0");
        let _ = self.set_local_meta("last_recovery_drill_ms", &drilled_at_ms.to_string());
        Ok(RecoveryDrillDto {
            ok: true,
            keyring_generations: unsealed.len(),
            includes_vkek: has_vault,
            drilled_at_ms,
        })
    }

    /// Run daily `VACUUM INTO` automatic backup (`0600`), updating `last_local_backup_ms` and pruning
    /// `auto-*.db` files older than `T_snap` (30 days, `docs/threat-model.md`, H9).
    pub fn create_auto_backup(&self, label: &str) -> Result<PathBuf, CoreError> {
        if label.is_empty()
            || label.len() > 64
            || label.contains("..")
            || !label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("invalid backup label '{label}'"),
                "Backup label must match [A-Za-z0-9._-]{1,64} without '..'",
            ));
        }
        let backups_dir = self.data_dir.join("backups");
        let dest = backups_dir.join(format!("auto-{label}.db"));
        vacuum_into(&self.conn, &dest)?;
        let now = now_ms() as i64;
        self.set_local_meta("last_local_backup_ms", &now.to_string())?;
        // Prune auto-*.db backups older than T_snap (30 days) so shredded data does not linger.
        const T_SNAP_SECS: u64 = 30 * 86_400;
        let now_sys = std::time::SystemTime::now();
        if let Ok(rd) = std::fs::read_dir(&backups_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p == dest {
                    continue;
                }
                if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                    if name.starts_with("auto-") && name.ends_with(".db") {
                        if let Ok(meta) = ent.metadata() {
                            if let Ok(mtime) = meta.modified() {
                                if let Ok(age) = now_sys.duration_since(mtime) {
                                    if age.as_secs() > T_SNAP_SECS {
                                        let _ = std::fs::remove_file(&p);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(dest)
    }

    /// Run read-only key liveness self-check (`INV-KEY-LIVENESS`, H9) with ZERO SQLite writes.
    /// Checks all ACTIVE blocks' live leaves AND ACTIVE buffers:
    /// - Fails if any live key is missing, shredded, pending/scheduled for shred, or fails local MNR1 unwrap;
    /// - Fails if any active leaf is in `DECRYPT_FAILED`;
    /// - Does NOT false-positive on a concurrent leaf whose key was already legitimately shredded on an
    ///   otherwise readable active block (`KEY_UNAVAILABLE` with `kt.is_shredded(&kid)`).
    pub fn key_self_check(&self) -> Result<(bool, Vec<KeyId>), CoreError> {
        let kt = self.load_key_table()?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT bl.block_id, bl.key_id, bl.body_state
                 FROM block_leaves bl
                 JOIN blocks b ON b.id = bl.block_id
                 WHERE b.state = 'ACTIVE' AND bl.body_state != 'TOMBSTONE'",
            )
            .map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "scan active block leaf keys",
                )
            })?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "map active block leaf keys",
                )
            })?;
        let mut by_block: BTreeMap<String, Vec<(Option<String>, String)>> = BTreeMap::new();
        for row in rows {
            let (bid, kid_opt, body_state) = row.map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "read active block leaf key",
                )
            })?;
            by_block.entry(bid).or_default().push((kid_opt, body_state));
        }
        let mut missing: BTreeSet<KeyId> = BTreeSet::new();
        let mut has_decrypt_failed = false;
        for leaves in by_block.values() {
            let has_readable_live_leaf = leaves.iter().any(|(kid_opt, body_state)| {
                if body_state != "PLAINTEXT" && body_state != "SEALED" {
                    return false;
                }
                match kid_opt.as_deref().and_then(|s| KeyId::parse(s).ok()) {
                    Some(kid) => {
                        kt.is_key_available(&kid)
                            && !kt.has_pending_or_scheduled_mark(&kid)
                            && self.unwrap_bdek(kid).is_ok()
                    }
                    None => false,
                }
            });
            for (kid_opt, body_state) in leaves {
                if body_state == "DECRYPT_FAILED" {
                    has_decrypt_failed = true;
                    if let Some(ref ks) = kid_opt {
                        if let Ok(kid) = KeyId::parse(ks) {
                            missing.insert(kid);
                        }
                    }
                    continue;
                }
                if let Some(kid_s) = kid_opt {
                    if let Ok(kid) = KeyId::parse(kid_s) {
                        if body_state == "KEY_UNAVAILABLE" && kt.is_shredded(&kid) && has_readable_live_leaf {
                            // Legitimately shredded concurrent branch on an otherwise readable active
                            // block; do not permanently wedge shredding on future trashed items.
                            continue;
                        }
                        if body_state == "KEY_UNAVAILABLE"
                            || !kt.is_key_available(&kid)
                            || kt.has_pending_or_scheduled_mark(&kid)
                            || self.unwrap_bdek(kid).is_err()
                        {
                            missing.insert(kid);
                        }
                    }
                }
            }
        }
        // Also check ACTIVE buffers' keys!
        let mut bstmt = self
            .conn
            .prepare("SELECT DISTINCT key_id FROM buffers WHERE state = 'ACTIVE'")
            .map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "scan active buffer keys",
                )
            })?;
        let brows = bstmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| {
            CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map active buffer keys")
        })?;
        for row in brows {
            let kid_s = row.map_err(|e| {
                CoreError::new(ErrorCode::IntegrityError, e.to_string(), "read active buffer key")
            })?;
            if let Ok(kid) = KeyId::parse(&kid_s) {
                if !kt.is_key_available(&kid)
                    || kt.has_pending_or_scheduled_mark(&kid)
                    || self.unwrap_bdek(kid).is_err()
                {
                    missing.insert(kid);
                }
            }
        }
        let missing_vec: Vec<KeyId> = missing.into_iter().collect();
        Ok((missing_vec.is_empty() && !has_decrypt_failed, missing_vec))
    }

    /// Inject a remote concurrent op (e.g. from another device) and re-materialize cleanly.
    /// Useful for sync apply and multi-leaf / locked-block testing (`G09`, `G10`).
    pub fn apply_remote_block_op_for_sync(
        &mut self,
        p: RemoteBlockOpParams,
    ) -> Result<MaterializedBlock, CoreError> {
        let now = now_ms() as i64;
        if let Some((wrap_gen, mnr1)) = p.new_key_record {
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO block_keys (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)",
                    params![
                        p.key_id.to_string(),
                        p.block_id.to_string(),
                        p.tier as i64,
                        wrap_gen as i64,
                        mnr1,
                        p.hlc.canonical_string(),
                        now,
                    ],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert remote key"))?;
        }
        let smk_kid = self.current_smk_kid;
        let smk = self.current_smk()?.clone();
        let inner = InnerOpV1 {
            v: 1,
            entity_type: EntityType::Block,
            entity_id: p.block_id.to_string(),
            op_type: p.op_type,
            parent_op_ids: p.parents.clone(),
            hlc: p.hlc.clone(),
            actor: "human".to_string(),
            body: OpBodyV1::BlockContent {
                buffer_id: None,
                position: None,
                lang: None,
                public_hint: p.public_hint.map(Some),
                tier: p.tier,
                key_id: p.key_id,
                mnb1: p.mnb1,
            },
        };
        let mns1 = encrypt_mns1(
            smk_kid,
            &smk,
            p.op_id,
            &p.remote_device,
            &inner,
            rand_bytes::<24>()?,
        )?;
        let parents_json = serde_json::to_string(&p.parents).unwrap_or_else(|_| "[]".to_string());
        let ot = match p.op_type {
            OpType::Create => "CREATE",
            OpType::Update => "UPDATE",
            OpType::Lock => "LOCK",
            OpType::Unlock => "UNLOCK",
            OpType::Resolve => "RESOLVE",
            OpType::Delete => "DELETE",
            OpType::SetMeta => "SET_META",
        };
        self.conn
            .execute(
                "INSERT OR IGNORE INTO sync_ops
                 (op_id, server_seq, sync_blocked_reason, device_id, entity_type, entity_id,
                  parent_op_ids, op_type, hlc, actor, key_id, smk_kid, envelope, created_at_ms)
                 VALUES (?1, 1, NULL, ?2, 'block', ?3, ?4, ?5, ?6, 'human', ?7, ?8, ?9, ?10)",
                params![
                    p.op_id.to_string(),
                    p.remote_device.as_str(),
                    p.block_id.to_string(),
                    parents_json,
                    ot,
                    p.hlc.canonical_string(),
                    p.key_id.to_string(),
                    smk_kid.to_string(),
                    mns1,
                    now,
                ],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert remote op"))?;
        let mat = self.rematerialize_block(p.block_id)?;
        self.refresh_mirror()?;
        Ok(mat)
    }

    /// Pure offline disaster recovery (`mynote restore --from-archive <local-dir> --to <empty-dir>`, `INV-RECOVERY`).
    pub fn restore_from_archive_dir(
        archive_dir: &Path,
        recovery_words: &str,
        target_dir: &Path,
        dry_run: bool,
    ) -> Result<RestoreSummaryDto, CoreError> {
        Self::restore_from_archive_dir_with_space(
            archive_dir,
            recovery_words,
            target_dir,
            dry_run,
            None,
            None,
        )
    }

    /// Pure offline disaster recovery supporting both legacy flat `keys/latest.mnks` + `ops/<epoch>/`
    /// and multi-tenant `keys/latest/<space_id>.mnks` + `ops/<space_id>/<epoch>/` (`F-MT-05`).
    pub fn restore_from_archive_dir_with_space(
        archive_dir: &Path,
        recovery_words: &str,
        target_dir: &Path,
        dry_run: bool,
        space_id: Option<&str>,
        key_snapshot: Option<&str>,
    ) -> Result<RestoreSummaryDto, CoreError> {
        if !dry_run && target_dir.exists() {
            let mut entries = std::fs::read_dir(target_dir).map_err(|e| {
                CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("cannot read target dir: {e}"),
                    "Check --to path",
                )
            })?;
            if entries.next().is_some() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "target directory '{}' is not empty; refusing to overwrite",
                        target_dir.display()
                    ),
                    "Pass an empty or non-existent directory to --to <empty-data-dir>",
                ));
            }
        }

        let base_dir: PathBuf = if archive_dir.join("keys").exists() || archive_dir.join("ops").exists() {
            archive_dir.to_path_buf()
        } else if archive_dir.join("archives").exists() {
            archive_dir.join("archives")
        } else {
            archive_dir.to_path_buf()
        };

        let ks_arg = key_snapshot
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("latest.mnks");
        let is_default_latest = ks_arg == "latest.mnks" || ks_arg == "latest";

        let (resolved_space_id, latest_path) =
            if let Some(raw_sid) = space_id.map(str::trim).filter(|s| !s.is_empty()) {
                if raw_sid == "primary" {
                    let p = if is_default_latest {
                        base_dir.join("keys").join("latest.mnks")
                    } else {
                        resolve_primary_key_snapshot_path(&base_dir, ks_arg)
                    };
                    ("primary".to_string(), p)
                } else {
                    let inv = mynote_core::space::InvitedSpaceId::parse(raw_sid)?;
                    let p = if is_default_latest {
                        base_dir
                            .join("keys")
                            .join("latest")
                            .join(format!("{}.mnks", inv.as_str()))
                    } else {
                        resolve_invited_key_snapshot_path(&base_dir, inv.as_str(), ks_arg)
                    };
                    (inv.as_str().to_string(), p)
                }
            } else {
                let flat_path = if is_default_latest {
                    base_dir.join("keys").join("latest.mnks")
                } else {
                    resolve_primary_key_snapshot_path(&base_dir, ks_arg)
                };
                if flat_path.exists() {
                    ("primary".to_string(), flat_path)
                } else if is_default_latest {
                    let latest_dir = base_dir.join("keys").join("latest");
                    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
                    if latest_dir.is_dir() {
                        if let Ok(rd) = std::fs::read_dir(&latest_dir) {
                            for ent in rd.flatten() {
                                let p = ent.path();
                                if p.is_file() && p.extension().is_some_and(|e| e == "mnks") {
                                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                                        if mynote_core::space::InvitedSpaceId::parse(stem).is_ok() {
                                            candidates.push((stem.to_string(), p));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    candidates.sort_by(|a, b| a.0.cmp(&b.0));
                    if candidates.len() == 1 {
                        candidates.remove(0)
                    } else if candidates.len() > 1 {
                        let ids: Vec<&str> = candidates.iter().map(|(s, _)| s.as_str()).collect();
                        return Err(CoreError::new(
                            ErrorCode::InvalidArgument,
                            format!(
                                "multiple space archives found ({}); specify --space-id <space_id>",
                                ids.join(", ")
                            ),
                            "Re-run with --space-id <sp_...> (or --space-id primary)",
                        ));
                    } else {
                        ("primary".to_string(), flat_path)
                    }
                } else {
                    ("primary".to_string(), flat_path)
                }
            };

        let latest_bytes = std::fs::read(&latest_path).map_err(|e| {
            CoreError::new(
                ErrorCode::NotFound,
                format!("missing '{}': {e}", latest_path.display()),
                "Export R2 'archives/' directory containing keys/latest.mnks (or keys/latest/<space_id>.mnks) and ops/",
            )
        })?;
        let (mnks_hdr, mnks_body) = mynote_core::crypto::decode_mnks(&latest_bytes)?;

        let mut segments = Vec::new();
        let ops_root = base_dir.join("ops");
        if resolved_space_id == "primary" {
            if ops_root.exists() {
                collect_primary_mna1_files(&ops_root, &mut segments)?;
            }
        } else {
            let space_ops = ops_root.join(&resolved_space_id);
            if space_ops.exists() {
                collect_mna1_files(&space_ops, &mut segments)?;
            }
        }
        segments.sort_by(|a, b| a.0.cmp(&b.0));

        let restored_snap = offline_restore_from_r2(recovery_words, &segments, &latest_bytes)?;
        let kp = RecoveryKeypair::from_mnemonic_words(recovery_words)?;
        let all_bufs = restored_snap.all_buffers();
        let all_blks = restored_snap.all_blocks();
        let active_or_trashed = all_blks
            .iter()
            .filter(|b| b.state != BlockState::Shredded)
            .count();
        let skipped_shredded = all_blks
            .iter()
            .filter(|b| b.state == BlockState::Shredded)
            .count();

        if !dry_run {
            let backups_dir = target_dir.join("backups");
            let mirror_dir = target_dir.join("mirror");
            ensure_private_dir(target_dir)?;
            ensure_private_dir(&backups_dir)?;
            let _ = ensure_private_dir(&mirror_dir);
            let db_path = target_dir.join("mynote.db");
            let conn = Connection::open(&db_path)
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "open restored db"))?;
            init_connection(&conn, Some(&backups_dir))?;
            ensure_private_sqlite_files(&db_path)?;

            let dev = DeviceId::from_random_bytes(rand_bytes::<10>()?);
            conn.execute(
                "INSERT INTO local_meta (key, value) VALUES ('device_id', ?1)",
                [dev.as_str()],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert device_id"))?;
            conn.execute(
                "INSERT INTO local_meta (key, value) VALUES ('bootstrap_completed', '1')",
                [],
            )
            .map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    e.to_string(),
                    "insert bootstrap_completed",
                )
            })?;
            conn.execute(
                "INSERT INTO local_meta (key, value) VALUES ('space_owner_pk', ?1)",
                [kp.owner_pk_hex()],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert space_owner_pk"))?;
            conn.execute(
                "INSERT INTO local_meta (key, value) VALUES ('space_id', ?1)",
                [&resolved_space_id],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert space_id"))?;
            let kr_blob = rmp_serde::to_vec_named(&mnks_body.keyring)
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "encode keyring"))?;
            conn.execute(
                "INSERT INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('keyring', ?1, ?2, ?3)",
                params![
                    mnks_body.keyring.keyring_gen as i64,
                    kr_blob,
                    mnks_hdr.created_at_ms
                ],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert keyring"))?;

            // H6: Restore VaultHeaderV1 so Tier 2 Vault blocks can be unlocked offline after restore!
            if let Some(ref vh) = mnks_body.vault_header {
                let vh_blob = rmp_serde::to_vec_named(vh).map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "encode vault_header")
                })?;
                conn.execute(
                    "INSERT INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('vault_header', ?1, ?2, ?3)",
                    params![vh.updated_at_ms, vh_blob, vh.updated_at_ms],
                )
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert vault_header")
                })?;
            }

            for rec in &mnks_body.records {
                let (blk_id_s, tier) = if let Some(mnr1) = &rec.key_record {
                    let smk_kid = SmkKid::from_bytes(peek_envelope_kid(MAGIC_MNR1, mnr1)?);
                    if let Some(smk) = restored_snap.smks.get(&smk_kid) {
                        if let Ok(kr) = decrypt_mnr1(smk_kid, smk, rec.key_id, rec.wrap_gen, mnr1) {
                            (kr.block_id.to_string(), kr.tier as i64)
                        } else {
                            (Ulid::ZERO.to_string(), 1)
                        }
                    } else {
                        (Ulid::ZERO.to_string(), 1)
                    }
                } else {
                    (Ulid::ZERO.to_string(), 1)
                };
                conn.execute(
                    "INSERT OR REPLACE INTO block_keys (key_id, block_id, tier, wrap_gen, key_record, created_hlc, created_at_ms, server_acked)
                     VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, 1)",
                    params![
                        rec.key_id.to_string(),
                        blk_id_s,
                        tier,
                        rec.wrap_gen as i64,
                        rec.key_record,
                        rec.created_at_ms,
                    ],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert block_key"))?;
            }

            // H6: Restore all shred_marks (creating NULL block_keys tombstones if absent for FK safety)
            for mark in &mnks_body.marks {
                conn.execute(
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
                        "ensure block_key for mark",
                    )
                })?;
                conn.execute(
                    "INSERT OR REPLACE INTO shred_marks
                     (mark_id, key_id, requested_by, requested_at_ms, seen_seq, grace_ms, not_before_ms,
                      state, confirmed_at_ms, cancelled_by, executed_at_ms, server_acked)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 1)",
                    params![
                        mark.mark_id.to_string(),
                        mark.key_id.to_string(),
                        mark.requested_by.as_str(),
                        mark.requested_at_ms,
                        mark.seen_seq,
                        mark.grace_ms,
                        mark.not_before_ms,
                        m2_vault_shred::shred_state_to_str(mark.state),
                        mark.confirmed_at_ms,
                        mark.cancelled_by.as_ref().map(|d| d.as_str()),
                        mark.executed_at_ms,
                    ],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert shred_mark"))?;
            }

            for op in restored_snap.ops.values() {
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
                let parents_json = serde_json::to_string(&op.parent_op_ids).unwrap_or_else(|_| "[]".into());
                conn.execute(
                    "INSERT OR IGNORE INTO sync_ops
                     (op_id, server_seq, sync_blocked_reason, device_id, entity_type, entity_id,
                      parent_op_ids, op_type, hlc, actor, key_id, smk_kid, envelope, created_at_ms)
                     VALUES (?1, NULL, NULL, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        op.op_id.to_string(),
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
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "insert sync_op"))?;
            }

            Self::save_local_smks(
                &target_dir.join("smk_keyring.local.json"),
                mnks_body.keyring.current_smk_kid,
                &restored_snap.smks,
            )?;
            drop(conn);

            // Re-open restored store and rematerialize every buffer & block + mirror
            let restored_store = Self::open(target_dir)?;
            let kt = restored_store.load_key_table()?;
            for b in &all_bufs {
                let _ = restored_store.rematerialize_buffer_with_kt(b.id, &kt);
            }
            for blk in &all_blks {
                let _ = restored_store.rematerialize_block_with_kt(blk.id, &kt);
            }
            restored_store.refresh_mirror()?;
        }

        Ok(RestoreSummaryDto {
            restored_blocks: active_or_trashed,
            restored_buffers: all_bufs.len(),
            skipped_shredded,
            archive_segments: segments.len(),
            key_snapshot_at_ms: mnks_hdr.created_at_ms,
            data_dir: target_dir.to_string_lossy().into_owned(),
            space_id: Some(resolved_space_id),
        })
    }
}
