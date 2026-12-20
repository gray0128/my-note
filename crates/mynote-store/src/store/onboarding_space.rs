use super::*;

impl LocalStore {
    /// Initialize an empty data directory, or re-pair a `device_revoked` desktop store in-place (`F-MT-04`),
    /// when joining an existing cloud space via `mynote device claim` (`kind = "add"`).
    /// Non-revoked already-initialized directories are refused (`INVALID_ARGUMENT`).
    pub fn open_for_claim(
        data_dir: impl AsRef<Path>,
        device_id: DeviceId,
        smks_in: &[SmkGenerationBytes],
        sync_url: &str,
        device_token: &str,
        scope: &str,
    ) -> Result<Self, CoreError> {
        if smks_in.is_empty() && scope != "clip-write" {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                "pairing payload contains zero SMK generations",
                "Re-generate the pairing code on the existing desktop",
            ));
        }
        let data_dir = data_dir.as_ref().to_path_buf();
        let db_path = data_dir.join("mynote.db");
        let smk_path = data_dir.join("smk_keyring.local.json");
        if db_path.exists() || smk_path.exists() {
            if db_path.exists() && smk_path.exists() {
                if let Ok(mut store) = Self::open(&data_dir) {
                    if store.is_device_revoked() {
                        store.re_pair_revoked_in_place(device_id, smks_in, sync_url, device_token, scope)?;
                        return Ok(store);
                    }
                    if store.is_unclaimed_fresh() {
                        store.replace_unclaimed_for_claim(
                            now_ms(),
                            device_id,
                            smks_in,
                            sync_url,
                            device_token,
                            scope,
                        )?;
                        return Ok(store);
                    }
                }
            }
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "target data directory '{}' is already initialized; refusing to overwrite existing local data",
                    data_dir.display()
                ),
                "Use an empty --data-dir for claiming a new device, or use 'mynote device refresh' for an existing device",
            ));
        }
        let backups_dir = data_dir.join("backups");
        let mirror_dir = data_dir.join("mirror");
        ensure_private_dir(&data_dir)?;
        ensure_private_dir(&backups_dir)?;
        ensure_private_dir(&mirror_dir)?;
        exclude_from_os_backups(&data_dir);

        let conn = Connection::open(&db_path).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("cannot open SQLite: {e}"),
                "Check directory permissions",
            )
        })?;
        init_connection(&conn, Some(&backups_dir))?;
        ensure_private_sqlite_files(&db_path)?;

        let mut map = BTreeMap::new();
        let mut latest_kid = smks_in
            .first()
            .map(|e| e.smk_kid)
            .unwrap_or_else(|| SmkKid::from_ulid(Ulid::ZERO));
        for entry in smks_in {
            map.insert(entry.smk_kid, Zeroizing::new(entry.key));
            if entry.smk_kid > latest_kid {
                latest_kid = entry.smk_kid;
            }
        }

        let norm_url = sync_url.trim().trim_end_matches('/');
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('device_id', ?1)",
            [device_id.as_str()],
        )
        .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save device_id"))?;
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('bootstrap_completed', '0')",
            [],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('last_seq', '0')",
            [],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('sync_url', ?1)",
            [norm_url],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('last_sync_url', ?1)",
            [norm_url],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('device_scope', ?1)",
            [scope],
        )
        .ok();
        if let Ok(sid) = mynote_core::space::parse_device_token_space_id(device_token) {
            let _ = conn.execute(
                "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('space_id', ?1)",
                [sid.as_str()],
            );
            if let mynote_core::space::SpaceId::Invited(inv) = sid {
                if let Ok(loc) = mynote_core::space::encode_space_locator(norm_url, &inv) {
                    let _ = conn.execute(
                        "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('space_locator', ?1)",
                        [loc],
                    );
                }
            }
        }

        Self::save_local_smks(&smk_path, latest_kid, &map)?;
        save_device_credentials(
            &data_dir,
            &DeviceCredentials {
                sync_url: norm_url.to_string(),
                device_token: device_token.to_string(),
                scope: scope.to_string(),
            },
        )?;
        drop(conn);
        Self::open(&data_dir)
    }

    /// Re-pair a `device_revoked` desktop store in-place without wiping `mynote.db`, `mirror/`, or
    /// `clip_cache/` (`F-MT-04`). Verifies compatible `sync_url` and overlapping SMK generations,
    /// merges any newly rotated SMKs, updates `device_id` + `hlc_clock`, resets `last_seq = 0`, and
    /// installs the new `DeviceCredentials` (clearing `device_revoked_at_ms`).
    pub fn re_pair_revoked_in_place(
        &mut self,
        new_device_id: DeviceId,
        smks_in: &[SmkGenerationBytes],
        sync_url: &str,
        device_token: &str,
        scope: &str,
    ) -> Result<(), CoreError> {
        if !self.is_device_revoked() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "cannot re-pair an active non-revoked desktop store in-place",
                "Use 'mynote device refresh' to refresh keys on an active device, or an empty --data-dir to claim a new device",
            ));
        }
        if smks_in.is_empty() {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                "pairing payload contains zero SMK generations",
                "Re-generate a read-write or read pairing code on an active desktop",
            ));
        }
        let norm_url = sync_url.trim().trim_end_matches('/');
        if norm_url.is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "pairing sync_url cannot be empty",
                "Re-generate the pairing code on an active desktop",
            ));
        }
        if let Some(prev_url) = self
            .get_local_meta("sync_url")
            .or_else(|| self.get_local_meta("last_sync_url"))
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty())
        {
            if prev_url != norm_url {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "pairing sync_url '{norm_url}' does not match revoked store sync_url '{prev_url}'"
                    ),
                    "Generate a pairing ticket from an active desktop in the same sync space, or use an empty --data-dir",
                ));
            }
        }

        for entry in smks_in {
            if let Some(existing) = self.smks.get(&entry.smk_kid) {
                if existing.as_ref() != entry.key {
                    return Err(CoreError::new(
                        ErrorCode::IntegrityError,
                        format!(
                            "pairing SMK generation '{}' conflicts with existing local key material",
                            entry.smk_kid
                        ),
                        "Verify the pairing code came from the same vault",
                    ));
                }
            }
        }
        if !self.smks.is_empty() {
            let has_overlap = smks_in.iter().any(|e| self.smks.contains_key(&e.smk_kid));
            if !has_overlap {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "pairing SMK keyring has no overlap with revoked store SMK generations",
                    "Generate a pairing ticket from an active desktop in the same space, or use an empty --data-dir",
                ));
            }
        } else if let Ok(kr) = self.current_keyring() {
            let has_kr_overlap = smks_in.iter().any(|e| e.smk_kid == kr.current_smk_kid);
            if !has_kr_overlap {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "pairing SMK keyring does not match revoked store keyring",
                    "Generate a pairing ticket from an active desktop in the same space, or use an empty --data-dir",
                ));
            }
        }

        let mut next_smks = self.smks.clone();
        let mut next_cur_kid = self.current_smk_kid;
        for entry in smks_in {
            next_smks.insert(entry.smk_kid, Zeroizing::new(entry.key));
            if entry.smk_kid > next_cur_kid {
                next_cur_kid = entry.smk_kid;
            }
        }
        Self::save_local_smks(
            &self.data_dir.join("smk_keyring.local.json"),
            next_cur_kid,
            &next_smks,
        )?;
        self.smks = next_smks;
        self.current_smk_kid = next_cur_kid;

        let mut priors = vec![self.hlc_clock.current()];
        if let Some(db_h) = self.last_hlc_string().and_then(|s| Hlc::parse(&s).ok()) {
            priors.push(db_h);
        }
        self.set_local_meta("device_id", new_device_id.as_str())?;
        self.set_local_meta("last_seq", "0")?;
        self.hlc_clock = Self::build_hlc_clock_for_device(new_device_id.clone(), &priors);
        self.device_id = new_device_id;
        self.save_credentials(&DeviceCredentials {
            sync_url: norm_url.to_string(),
            device_token: device_token.to_string(),
            scope: scope.to_string(),
        })?;
        let _ = self.backfill_unknown_block_keys()?;
        let _ = self.rematerialize_unavailable()?;
        Ok(())
    }

    /// Initialize an empty data directory when recovering an existing cloud account via
    /// `mynote device bootstrap --revoke-existing` (Disaster Recovery Path #1).
    /// Installs the registered `device_id`, remote `keyring` (`gen`, `blob`), sync credentials, and an
    /// empty local SMK store (awaiting `mynote keyring unlock` with the user's 24-word recovery bundle),
    /// WITHOUT generating a conflicting gen=1 keyring or dummy `"scratch"` buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn open_for_recovery_bootstrap(
        data_dir: impl AsRef<Path>,
        device_id: DeviceId,
        sync_url: &str,
        device_token: &str,
        scope: &str,
        keyring_gen: u32,
        keyring_blob: &[u8],
    ) -> Result<Self, CoreError> {
        let data_dir = data_dir.as_ref().to_path_buf();
        if data_dir.join("mynote.db").exists() || data_dir.join("smk_keyring.local.json").exists() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "target data directory '{}' is already initialized; refusing recovery bootstrap overwrite",
                    data_dir.display()
                ),
                "Use an empty --data-dir for disaster recovery bootstrap",
            ));
        }
        let backups_dir = data_dir.join("backups");
        let mirror_dir = data_dir.join("mirror");
        ensure_private_dir(&data_dir)?;
        ensure_private_dir(&backups_dir)?;
        ensure_private_dir(&mirror_dir)?;
        exclude_from_os_backups(&data_dir);

        let db_path = data_dir.join("mynote.db");
        let conn = Connection::open(&db_path).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("cannot open SQLite: {e}"),
                "Check directory permissions",
            )
        })?;
        init_connection(&conn, Some(&backups_dir))?;
        ensure_private_sqlite_files(&db_path)?;

        let now = now_ms() as i64;
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('device_id', ?1)",
            [device_id.as_str()],
        )
        .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save device_id"))?;
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('bootstrap_completed', '0')",
            [],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('last_seq', '0')",
            [],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('sync_url', ?1)",
            [sync_url],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('device_scope', ?1)",
            [scope],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('keyring', ?1, ?2, ?3)",
            params![keyring_gen as i64, keyring_blob, now],
        )
        .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save remote keyring"))?;

        let empty_smks: SmkMap = BTreeMap::new();
        Self::save_local_smks(
            &data_dir.join("smk_keyring.local.json"),
            SmkKid::from_ulid(Ulid::ZERO),
            &empty_smks,
        )?;
        save_device_credentials(
            &data_dir,
            &DeviceCredentials {
                sync_url: sync_url.to_string(),
                device_token: device_token.to_string(),
                scope: scope.to_string(),
            },
        )?;
        drop(conn);
        Self::open(&data_dir)
    }

    pub fn get_local_meta(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM local_meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .unwrap_or(None)
    }

    pub fn set_local_meta(&self, key: &str, value: &str) -> Result<(), CoreError> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO local_meta (key, value) VALUES (?1, ?2)",
                params![key, value],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "set local_meta"))?;
        Ok(())
    }

    pub fn load_credentials(&self) -> Result<Option<DeviceCredentials>, CoreError> {
        load_device_credentials(&self.data_dir)
    }

    pub fn save_credentials(&self, creds: &DeviceCredentials) -> Result<(), CoreError> {
        save_device_credentials(&self.data_dir, creds)?;
        let norm_url = creds.sync_url.trim().trim_end_matches('/');
        self.set_local_meta("sync_url", norm_url)?;
        self.set_local_meta("last_sync_url", norm_url)?;
        self.set_local_meta("device_scope", &creds.scope)?;
        if let Ok(sid) = mynote_core::space::parse_device_token_space_id(&creds.device_token) {
            match sid {
                mynote_core::space::SpaceId::Primary => {
                    self.set_local_meta("space_id", "primary")?;
                    let _ = self
                        .conn
                        .execute("DELETE FROM local_meta WHERE key = 'space_locator'", []);
                }
                mynote_core::space::SpaceId::Invited(inv) => {
                    self.set_local_meta("space_id", inv.as_str())?;
                    if let Ok(loc) = mynote_core::space::encode_space_locator(norm_url, &inv) {
                        self.set_local_meta("space_locator", &loc)?;
                    }
                }
            }
        }
        self.clear_device_revoked()?;
        Ok(())
    }

    pub fn space_owner_pk_hex(&self) -> Option<String> {
        self.get_local_meta("space_owner_pk")
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    }

    pub fn space_id(&self) -> String {
        if let Some(sid) = self
            .get_local_meta("space_id")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            return sid;
        }
        if let Some(creds) = self.load_credentials().ok().flatten() {
            if let Ok(sid) = mynote_core::space::parse_device_token_space_id(&creds.device_token) {
                return sid.as_str().to_string();
            }
        }
        "primary".to_string()
    }

    pub fn space_locator(&self) -> Option<String> {
        if let Some(loc) = self
            .get_local_meta("space_locator")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            return Some(loc);
        }
        let sid = self.space_id();
        if sid == "primary" {
            return None;
        }
        let inv = mynote_core::space::InvitedSpaceId::parse(&sid).ok()?;
        let url = self
            .get_local_meta("sync_url")
            .or_else(|| self.get_local_meta("last_sync_url"))?;
        mynote_core::space::encode_space_locator(&url, &inv).ok()
    }

    pub fn bind_invited_space(
        &self,
        space_id: &str,
        space_locator: &str,
        creds: &DeviceCredentials,
    ) -> Result<(), CoreError> {
        let inv = mynote_core::space::InvitedSpaceId::parse(space_id)?;
        self.save_credentials(creds)?;
        self.set_local_meta("space_id", inv.as_str())?;
        self.set_local_meta("space_locator", space_locator)?;
        Ok(())
    }

    pub fn create_pre_join_backup(&self, ts_ms: u64) -> Result<PathBuf, CoreError> {
        let backups_dir = self.data_dir.join("backups");
        ensure_private_dir(&backups_dir)?;
        let dest = backups_dir.join(format!("pre-join-{}.db", ts_ms.max(1)));
        vacuum_into(&self.conn, &dest)?;
        Ok(dest)
    }

    /// Atomically replace an `UnclaimedFresh` desktop store in-process when joining an existing
    /// cloud space via `POST /v1/local/space/claim` (`F-MT-01`, `G1` `pre-join-<ts>.db` backup first).
    pub fn replace_unclaimed_for_claim(
        &mut self,
        ts_ms: u64,
        new_device_id: DeviceId,
        smks_in: &[SmkGenerationBytes],
        sync_url: &str,
        device_token: &str,
        scope: &str,
    ) -> Result<PathBuf, CoreError> {
        if !self.is_unclaimed_fresh() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "local store is not UnclaimedFresh; refusing to overwrite existing local notes or sync state",
                "Export your local notes or start with a fresh --data-dir before joining another space",
            ));
        }
        if smks_in.is_empty() && scope != "clip-write" {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                "pairing payload contains zero SMK generations",
                "Generate a read-write or read pairing code on an active desktop",
            ));
        }
        let norm_url = sync_url.trim().trim_end_matches('/');
        if norm_url.is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "pairing sync_url cannot be empty",
                "Re-generate the pairing code on an active desktop",
            ));
        }
        let backup_path = self.create_pre_join_backup(ts_ms)?;

        let mut next_smks = BTreeMap::new();
        let mut latest_kid = smks_in
            .first()
            .map(|e| e.smk_kid)
            .unwrap_or_else(|| SmkKid::from_ulid(Ulid::ZERO));
        for entry in smks_in {
            next_smks.insert(entry.smk_kid, Zeroizing::new(entry.key));
            if entry.smk_kid > latest_kid {
                latest_kid = entry.smk_kid;
            }
        }

        self.conn
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "begin claim swap"))?;
        let tx_res: Result<(), CoreError> = (|| {
            self.conn
                .execute_batch(
                    "DELETE FROM block_leaves;
                     DELETE FROM blocks_fts;
                     DELETE FROM blocks;
                     DELETE FROM buffers;
                     DELETE FROM sync_ops;
                     DELETE FROM shred_marks;
                     DELETE FROM block_keys;
                     DELETE FROM key_material;
                     DELETE FROM idempotency_keys;
                     DELETE FROM local_meta WHERE key IN (
                         'space_owner_pk', 'journal_epoch', 'last_seq', 'bootstrap_completed',
                         'space_id', 'space_locator', 'sync_url', 'last_sync_url', 'device_scope',
                         'device_revoked_at_ms', 'remote_min_version', 'remote_latest_version',
                         'upgrade_required_min_version'
                     );",
                )
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "clear unclaimed tables")
                })?;
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('device_id', ?1)",
                    [new_device_id.as_str()],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "set device_id"))?;
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('bootstrap_completed', '0')",
                    [],
                )
                .map_err(|e| {
                    CoreError::new(
                        ErrorCode::IntegrityError,
                        e.to_string(),
                        "set bootstrap_completed",
                    )
                })?;
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('last_seq', '0')",
                    [],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "set last_seq"))?;
            Ok(())
        })();
        match tx_res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT;").map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "commit claim swap")
                })?;
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                return Err(e);
            }
        }

        Self::save_local_smks(
            &self.data_dir.join("smk_keyring.local.json"),
            latest_kid,
            &next_smks,
        )?;
        self.save_credentials(&DeviceCredentials {
            sync_url: norm_url.to_string(),
            device_token: device_token.to_string(),
            scope: scope.to_string(),
        })?;
        self.device_id = new_device_id.clone();
        self.hlc_clock = Self::build_hlc_clock_for_device(new_device_id, &[]);
        self.current_smk_kid = latest_kid;
        self.smks = next_smks;
        if let Some(mut w) = self.initial_recovery_words.take() {
            zeroize::Zeroize::zeroize(&mut w);
        }
        self.refresh_mirror()?;
        Ok(backup_path)
    }

    /// Atomically replace an `UnclaimedFresh` desktop store in-process during `POST /v1/local/space/recover`
    /// (`F-MT-01`, `G1` `pre-join-<ts>.db` backup first).
    pub fn replace_unclaimed_for_space_recovery(
        &mut self,
        ts_ms: u64,
        init: SpaceRecoveryInitInput<'_>,
    ) -> Result<PathBuf, CoreError> {
        if !self.is_unclaimed_fresh() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "local store is not UnclaimedFresh; refusing to overwrite existing local notes or sync state",
                "Export your local notes or use an empty --data-dir for space recovery",
            ));
        }
        if init.unsealed_smks.is_empty() {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                "unsealed SMK keyring is empty",
                "Verify 24-word recovery bundle matches this space",
            ));
        }
        let inv = mynote_core::space::InvitedSpaceId::parse(init.space_id)?;
        let norm_url = init.sync_url.trim().trim_end_matches('/');
        let backup_path = self.create_pre_join_backup(ts_ms)?;

        let mut next_smks = BTreeMap::new();
        for (kid, key) in init.unsealed_smks {
            next_smks.insert(*kid, key.clone());
        }
        let now = now_ms() as i64;

        self.conn.execute_batch("BEGIN IMMEDIATE;").map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                e.to_string(),
                "begin space recovery swap",
            )
        })?;
        let tx_res: Result<(), CoreError> = (|| {
            self.conn
                .execute_batch(
                    "DELETE FROM block_leaves;
                     DELETE FROM blocks_fts;
                     DELETE FROM blocks;
                     DELETE FROM buffers;
                     DELETE FROM sync_ops;
                     DELETE FROM shred_marks;
                     DELETE FROM block_keys;
                     DELETE FROM key_material;
                     DELETE FROM idempotency_keys;
                     DELETE FROM local_meta WHERE key IN (
                         'space_owner_pk', 'journal_epoch', 'last_seq', 'bootstrap_completed',
                         'space_id', 'space_locator', 'sync_url', 'last_sync_url', 'device_scope',
                         'device_revoked_at_ms', 'remote_min_version', 'remote_latest_version',
                         'upgrade_required_min_version'
                     );",
                )
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "clear unclaimed tables")
                })?;
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('device_id', ?1)",
                    [init.device_id.as_str()],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "set device_id"))?;
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('bootstrap_completed', '0')",
                    [],
                )
                .map_err(|e| {
                    CoreError::new(
                        ErrorCode::IntegrityError,
                        e.to_string(),
                        "set bootstrap_completed",
                    )
                })?;
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('last_seq', '0')",
                    [],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "set last_seq"))?;
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('space_owner_pk', ?1)",
                    [init.owner_pk_hex],
                )
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "set space_owner_pk")
                })?;
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('keyring', ?1, ?2, ?3)",
                    params![init.keyring_gen as i64, init.keyring_blob, now],
                )
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save keyring"))?;
            if let Some((vh_gen, vh_blob)) = init.vault_header {
                self.conn
                    .execute(
                        "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('vault_header', ?1, ?2, ?3)",
                        params![vh_gen, vh_blob, now],
                    )
                    .map_err(|e| {
                        CoreError::new(
                            ErrorCode::IntegrityError,
                            e.to_string(),
                            "save vault_header",
                        )
                    })?;
            }
            if let Some((ck_gen, ck_blob)) = init.clip_key_material {
                self.conn
                    .execute(
                        "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('clip_key', ?1, ?2, ?3)",
                        params![ck_gen, ck_blob, now],
                    )
                    .map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save clip_key")
                    })?;
            }
            Ok(())
        })();
        match tx_res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT;").map_err(|e| {
                    CoreError::new(
                        ErrorCode::IntegrityError,
                        e.to_string(),
                        "commit space recovery swap",
                    )
                })?;
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                return Err(e);
            }
        }

        Self::save_local_smks(
            &self.data_dir.join("smk_keyring.local.json"),
            init.current_smk_kid,
            &next_smks,
        )?;
        self.bind_invited_space(
            inv.as_str(),
            init.space_locator,
            &DeviceCredentials {
                sync_url: norm_url.to_string(),
                device_token: init.device_token.to_string(),
                scope: "read-write".to_string(),
            },
        )?;
        self.device_id = init.device_id.clone();
        self.hlc_clock = Self::build_hlc_clock_for_device(init.device_id, &[]);
        self.current_smk_kid = init.current_smk_kid;
        self.smks = next_smks;
        if let Some(mut w) = self.initial_recovery_words.take() {
            zeroize::Zeroize::zeroize(&mut w);
        }
        self.refresh_mirror()?;
        Ok(backup_path)
    }

    /// Initialize an empty or `UnclaimedFresh` data directory for `mynote space recover --space ...`.
    pub fn open_for_space_recovery(
        data_dir: impl AsRef<Path>,
        init: SpaceRecoveryInitInput<'_>,
    ) -> Result<Self, CoreError> {
        let data_dir = data_dir.as_ref().to_path_buf();
        let db_path = data_dir.join("mynote.db");
        let smk_path = data_dir.join("smk_keyring.local.json");
        if db_path.exists() || smk_path.exists() {
            if db_path.exists() && smk_path.exists() {
                let mut store = Self::open(&data_dir)?;
                if store.is_unclaimed_fresh() {
                    store.replace_unclaimed_for_space_recovery(now_ms(), init)?;
                    return Ok(store);
                }
            }
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "target data directory '{}' already contains local data; refusing space recovery overwrite",
                    data_dir.display()
                ),
                "Pass an empty --data-dir for 'mynote space recover'",
            ));
        }
        if init.unsealed_smks.is_empty() {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                "unsealed SMK keyring is empty",
                "Verify 24-word recovery bundle matches this space",
            ));
        }
        let inv = mynote_core::space::InvitedSpaceId::parse(init.space_id)?;
        let norm_url = init.sync_url.trim().trim_end_matches('/');

        let backups_dir = data_dir.join("backups");
        let mirror_dir = data_dir.join("mirror");
        ensure_private_dir(&data_dir)?;
        ensure_private_dir(&backups_dir)?;
        ensure_private_dir(&mirror_dir)?;
        exclude_from_os_backups(&data_dir);

        let conn = Connection::open(&db_path).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("cannot open SQLite: {e}"),
                "Check directory permissions",
            )
        })?;
        init_connection(&conn, Some(&backups_dir))?;
        ensure_private_sqlite_files(&db_path)?;

        let now = now_ms() as i64;
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('device_id', ?1)",
            [init.device_id.as_str()],
        )
        .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save device_id"))?;
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('bootstrap_completed', '0')",
            [],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('last_seq', '0')",
            [],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('space_owner_pk', ?1)",
            [init.owner_pk_hex],
        )
        .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save space_owner_pk"))?;
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('space_id', ?1)",
            [inv.as_str()],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('space_locator', ?1)",
            [init.space_locator],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('sync_url', ?1)",
            [norm_url],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('last_sync_url', ?1)",
            [norm_url],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO local_meta (key, value) VALUES ('device_scope', 'read-write')",
            [],
        )
        .ok();
        conn.execute(
            "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('keyring', ?1, ?2, ?3)",
            params![init.keyring_gen as i64, init.keyring_blob, now],
        )
        .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save keyring"))?;
        if let Some((vh_gen, vh_blob)) = init.vault_header {
            conn.execute(
                "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('vault_header', ?1, ?2, ?3)",
                params![vh_gen, vh_blob, now],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save vault_header"))?;
        }
        if let Some((ck_gen, ck_blob)) = init.clip_key_material {
            conn.execute(
                "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('clip_key', ?1, ?2, ?3)",
                params![ck_gen, ck_blob, now],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save clip_key"))?;
        }

        let mut next_smks = BTreeMap::new();
        for (kid, key) in init.unsealed_smks {
            next_smks.insert(*kid, key.clone());
        }
        Self::save_local_smks(&smk_path, init.current_smk_kid, &next_smks)?;
        save_device_credentials(
            &data_dir,
            &DeviceCredentials {
                sync_url: norm_url.to_string(),
                device_token: init.device_token.to_string(),
                scope: "read-write".to_string(),
            },
        )?;
        drop(conn);
        Self::open(&data_dir)
    }
}
