//! Local SQLite share ledger (`block_shares` & `share_driver_profiles`) and OS keyring secrets.
//!
//! Security invariants:
//! - `#k=<master_key>` URL fragments are structurally forbidden from entering `block_shares.public_url`.
//! - Cloudflare publish tokens, per-share `manage_token`, and per-share `master_key` (used only for
//!   same-URL re-sync) live exclusively in OS credential storage (`save_plugin_secret`, plugin `"share"`).
//! - Failed remote revocations remain in `revoking` with `last_error` so local records are never
//!   silently deleted while remote copies stay accessible.

use super::LocalStore;
use crate::credentials::{delete_plugin_secret, load_plugin_secret, save_plugin_secret};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::share::{
    decode_share_config_material, encode_share_config_material, merge_share_config_plaintexts,
    seal_share_config_material, unseal_share_config_material_with_keyring, ShareConfigPlaintextV1,
    ShareDriverKind, ShareLifecycleStatus, ShareProtectionMode, ShareStorageBackend, SyncedBlockShareV1,
    SyncedShareTargetV1,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

pub const SHARE_SECRET_PLUGIN_ID: &str = "share";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShareDriverProfileRecord {
    pub profile_id: String,
    pub driver_kind: ShareDriverKind,
    pub label: String,
    pub config_json: String,
    pub is_default: bool,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockShareRecord {
    pub share_id: String,
    pub block_id: String,
    pub buffer_id: String,
    pub lang: String,
    pub title_preview: String,
    pub protection_mode: ShareProtectionMode,
    pub driver_kind: ShareDriverKind,
    pub profile_id: String,
    pub public_url: String,
    pub storage_backend: String,
    pub object_key: String,
    pub revision: u32,
    pub theme: String,
    pub server_enforced_ttl: bool,
    pub max_views: Option<u32>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub revoked_at_ms: Option<i64>,
    pub status: ShareLifecycleStatus,
    pub revocation_json: String,
    pub content_sha256: String,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ShareListFilter {
    pub block_id: Option<String>,
    pub status: Option<ShareLifecycleStatus>,
    pub limit: Option<usize>,
}

pub struct NewBlockShareInput<'a> {
    pub share_id: &'a str,
    pub block_id: &'a str,
    pub buffer_id: &'a str,
    pub lang: &'a str,
    pub title_preview: &'a str,
    pub protection_mode: ShareProtectionMode,
    pub driver_kind: ShareDriverKind,
    pub profile_id: &'a str,
    pub public_url: &'a str,
    pub storage_backend: &'a str,
    pub object_key: &'a str,
    pub revision: u32,
    pub theme: &'a str,
    pub server_enforced_ttl: bool,
    pub max_views: Option<u32>,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub revocation_json: &'a str,
    pub content_sha256: &'a str,
}

pub struct UpdateBlockShareSyncInput<'a> {
    pub share_id: &'a str,
    pub title_preview: &'a str,
    pub storage_backend: &'a str,
    pub object_key: &'a str,
    pub revision: u32,
    pub updated_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub revocation_json: &'a str,
    pub content_sha256: &'a str,
}

pub fn normalize_share_profile_id(raw: &str) -> Result<String, CoreError> {
    let s = raw.trim().to_ascii_lowercase();
    let valid = (2..=36).contains(&s.len())
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !valid {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid share target profile_id '{raw}'"),
            "Use 2..=36 lowercase ASCII characters matching [a-z0-9][a-z0-9_-]*",
        ));
    }
    Ok(s)
}

fn secret_coord_key(prefix: &str, id: &str, field: Option<&str>) -> String {
    let raw = match field {
        Some(f) => format!("{prefix}_{id}_{f}"),
        None => format!("{prefix}_{id}"),
    };
    let clean: String = raw
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.len() <= 64 {
        clean
    } else {
        let digest = blake3::hash(raw.as_bytes()).to_hex();
        let head_len = 64 - 1 - 16;
        format!("{}_{}", &clean[..head_len], &digest[..16])
    }
}

pub fn share_driver_secret_key(profile_id: &str, field: &str) -> String {
    secret_coord_key("drv", profile_id, Some(field))
}

pub fn share_manage_token_key(share_id: &str) -> String {
    secret_coord_key("tok", share_id, None)
}

pub fn share_master_key_secret_key(share_id: &str) -> String {
    secret_coord_key("key", share_id, None)
}

const SHARE_TABLES_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS share_driver_profiles (
    profile_id    TEXT PRIMARY KEY,
    driver_kind   TEXT NOT NULL,
    label         TEXT NOT NULL,
    config_json   TEXT NOT NULL,
    is_default    INTEGER NOT NULL CHECK (is_default IN (0, 1)),
    updated_at_ms INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS block_shares (
    share_id            TEXT PRIMARY KEY,
    block_id            TEXT NOT NULL,
    buffer_id           TEXT NOT NULL,
    lang                TEXT NOT NULL,
    title_preview       TEXT NOT NULL,
    protection_mode     TEXT NOT NULL CHECK (protection_mode IN ('secret_link', 'password', 'public')),
    driver_kind         TEXT NOT NULL,
    profile_id          TEXT NOT NULL,
    public_url          TEXT NOT NULL,
    storage_backend     TEXT NOT NULL DEFAULT 'cf_r2',
    object_key          TEXT NOT NULL DEFAULT '',
    revision            INTEGER NOT NULL DEFAULT 1,
    theme               TEXT NOT NULL DEFAULT 'auto',
    server_enforced_ttl INTEGER NOT NULL CHECK (server_enforced_ttl IN (0, 1)),
    max_views           INTEGER,
    created_at_ms       INTEGER NOT NULL,
    updated_at_ms       INTEGER NOT NULL DEFAULT 0,
    expires_at_ms       INTEGER,
    revoked_at_ms       INTEGER,
    status              TEXT NOT NULL CHECK (status IN ('active', 'revoking', 'revoked', 'expired')),
    revocation_json     TEXT NOT NULL,
    content_sha256      TEXT NOT NULL,
    last_error          TEXT
) STRICT;

CREATE INDEX IF NOT EXISTS idx_block_shares_block_status
    ON block_shares (block_id, status);

CREATE INDEX IF NOT EXISTS idx_block_shares_expiry
    ON block_shares (status, expires_at_ms)
    WHERE status = 'active' AND expires_at_ms IS NOT NULL;
"#;

const SELECT_SHARE_COLS: &str =
    "share_id, block_id, buffer_id, lang, title_preview, protection_mode, driver_kind, profile_id, \
     public_url, storage_backend, object_key, revision, theme, server_enforced_ttl, max_views, \
     created_at_ms, updated_at_ms, expires_at_ms, revoked_at_ms, status, revocation_json, \
     content_sha256, last_error";

fn map_share_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BlockShareRecord> {
    let mode_s: String = r.get(5)?;
    let drv_s: String = r.get(6)?;
    let rev_i: i64 = r.get(11)?;
    let server_ttl: i64 = r.get(13)?;
    let max_views: Option<i64> = r.get(14)?;
    let created_at_ms: i64 = r.get(15)?;
    let updated_at_ms: i64 = r.get(16)?;
    let status_s: String = r.get(19)?;
    Ok(BlockShareRecord {
        share_id: r.get(0)?,
        block_id: r.get(1)?,
        buffer_id: r.get(2)?,
        lang: r.get(3)?,
        title_preview: r.get(4)?,
        protection_mode: ShareProtectionMode::parse(&mode_s).unwrap_or(ShareProtectionMode::SecretLink),
        driver_kind: ShareDriverKind::parse(&drv_s).unwrap_or(ShareDriverKind::CloudflareShare),
        profile_id: r.get(7)?,
        public_url: r.get(8)?,
        storage_backend: r.get(9)?,
        object_key: r.get(10)?,
        revision: rev_i.max(1) as u32,
        theme: r.get(12)?,
        server_enforced_ttl: server_ttl != 0,
        max_views: max_views.and_then(|v| u32::try_from(v).ok()),
        created_at_ms,
        updated_at_ms: if updated_at_ms > 0 {
            updated_at_ms
        } else {
            created_at_ms
        },
        expires_at_ms: r.get(17)?,
        revoked_at_ms: r.get(18)?,
        status: ShareLifecycleStatus::parse(&status_s).unwrap_or(ShareLifecycleStatus::Active),
        revocation_json: r.get(20)?,
        content_sha256: r.get(21)?,
        last_error: r.get(22)?,
    })
}

fn db_err(msg: impl Into<String>) -> CoreError {
    CoreError::new(
        ErrorCode::IntegrityError,
        msg,
        "Check local SQLite database permissions and integrity",
    )
}

impl LocalStore {
    pub fn ensure_share_tables(&self) -> Result<(), CoreError> {
        self.conn
            .execute_batch(SHARE_TABLES_DDL)
            .map_err(|e| db_err(format!("failed ensuring share tables: {e}")))?;
        // Safe additive column upgrade if an older pre-3-plane uncommitted table exists locally.
        for (col, ddl) in [
            (
                "storage_backend",
                "ALTER TABLE block_shares ADD COLUMN storage_backend TEXT NOT NULL DEFAULT 'cf_r2'",
            ),
            (
                "object_key",
                "ALTER TABLE block_shares ADD COLUMN object_key TEXT NOT NULL DEFAULT ''",
            ),
            (
                "revision",
                "ALTER TABLE block_shares ADD COLUMN revision INTEGER NOT NULL DEFAULT 1",
            ),
            (
                "theme",
                "ALTER TABLE block_shares ADD COLUMN theme TEXT NOT NULL DEFAULT 'auto'",
            ),
            (
                "updated_at_ms",
                "ALTER TABLE block_shares ADD COLUMN updated_at_ms INTEGER NOT NULL DEFAULT 0",
            ),
        ] {
            let has_col: bool = self
                .conn
                .prepare("PRAGMA table_info(block_shares)")
                .map_err(|e| db_err(e.to_string()))?
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(|e| db_err(e.to_string()))?
                .filter_map(Result::ok)
                .any(|name| name == col);
            if !has_col {
                self.conn.execute_batch(ddl).map_err(|e| db_err(e.to_string()))?;
            }
        }
        Ok(())
    }

    pub fn save_share_secret(&self, key: &str, secret: &str) -> Result<(), CoreError> {
        save_plugin_secret(self.data_dir(), SHARE_SECRET_PLUGIN_ID, key, secret)
    }

    pub fn load_share_secret(&self, key: &str) -> Result<Option<Zeroizing<String>>, CoreError> {
        load_plugin_secret(self.data_dir(), SHARE_SECRET_PLUGIN_ID, key)
    }

    pub fn delete_share_secret(&self, key: &str) {
        delete_plugin_secret(self.data_dir(), SHARE_SECRET_PLUGIN_ID, key);
    }

    pub fn delete_all_share_secrets_for(&self, share_id: &str) {
        self.delete_share_secret(&share_manage_token_key(share_id));
        self.delete_share_secret(&share_master_key_secret_key(share_id));
    }

    pub fn list_share_driver_profiles(&self) -> Result<Vec<ShareDriverProfileRecord>, CoreError> {
        self.ensure_share_tables()?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT profile_id, driver_kind, label, config_json, is_default, updated_at_ms
                 FROM share_driver_profiles
                 WHERE driver_kind = 'cloudflare_share'
                 ORDER BY is_default DESC, profile_id ASC",
            )
            .map_err(|e| db_err(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                let kind_s: String = r.get(1)?;
                let is_def: i64 = r.get(4)?;
                Ok(ShareDriverProfileRecord {
                    profile_id: r.get(0)?,
                    driver_kind: ShareDriverKind::parse(&kind_s).unwrap_or(ShareDriverKind::CloudflareShare),
                    label: r.get(2)?,
                    config_json: r.get(3)?,
                    is_default: is_def != 0,
                    updated_at_ms: r.get(5)?,
                })
            })
            .map_err(|e| db_err(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| db_err(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn get_share_driver_profile(
        &self,
        profile_id: &str,
    ) -> Result<Option<ShareDriverProfileRecord>, CoreError> {
        self.ensure_share_tables()?;
        self.conn
            .query_row(
                "SELECT profile_id, driver_kind, label, config_json, is_default, updated_at_ms
                 FROM share_driver_profiles WHERE profile_id = ?1",
                [profile_id],
                |r| {
                    let kind_s: String = r.get(1)?;
                    let is_def: i64 = r.get(4)?;
                    Ok(ShareDriverProfileRecord {
                        profile_id: r.get(0)?,
                        driver_kind: ShareDriverKind::parse(&kind_s)
                            .unwrap_or(ShareDriverKind::CloudflareShare),
                        label: r.get(2)?,
                        config_json: r.get(3)?,
                        is_default: is_def != 0,
                        updated_at_ms: r.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(|e| db_err(e.to_string()))
    }

    pub fn upsert_share_driver_profile(&self, rec: &ShareDriverProfileRecord) -> Result<(), CoreError> {
        self.ensure_share_tables()?;
        let pid = normalize_share_profile_id(&rec.profile_id)?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| db_err(e.to_string()))?;
        if rec.is_default {
            tx.execute("UPDATE share_driver_profiles SET is_default = 0", [])
                .map_err(|e| db_err(e.to_string()))?;
        }
        tx.execute(
            "INSERT INTO share_driver_profiles (profile_id, driver_kind, label, config_json, is_default, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(profile_id) DO UPDATE SET
               driver_kind = excluded.driver_kind,
               label = excluded.label,
               config_json = excluded.config_json,
               is_default = excluded.is_default,
               updated_at_ms = excluded.updated_at_ms",
            params![
                pid,
                rec.driver_kind.as_str(),
                rec.label.trim(),
                rec.config_json,
                i64::from(rec.is_default),
                rec.updated_at_ms,
            ],
        )
        .map_err(|e| db_err(e.to_string()))?;
        tx.commit().map_err(|e| db_err(e.to_string()))
    }

    pub fn delete_share_driver_profile(&self, profile_id: &str) -> Result<bool, CoreError> {
        self.ensure_share_tables()?;
        let changed = self
            .conn
            .execute(
                "DELETE FROM share_driver_profiles WHERE profile_id = ?1",
                [profile_id],
            )
            .map_err(|e| db_err(e.to_string()))?;
        for field in [
            "api_token",
            "access_key_id",
            "secret_access_key",
            "password",
            "server_key",
        ] {
            self.delete_share_secret(&share_driver_secret_key(profile_id, field));
        }
        Ok(changed > 0)
    }

    /// Persist a newly created share record while rejecting any URL carrying a `#fragment`.
    pub fn insert_block_share(&self, input: &NewBlockShareInput<'_>) -> Result<BlockShareRecord, CoreError> {
        self.ensure_share_tables()?;
        if input.public_url.contains('#') {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "refusing to persist URL containing secret #fragment in SQLite",
                "Strip URL fragments before recording share metadata",
            ));
        }
        self.conn
            .execute(
                "INSERT INTO block_shares (
                    share_id, block_id, buffer_id, lang, title_preview,
                    protection_mode, driver_kind, profile_id, public_url,
                    storage_backend, object_key, revision, theme,
                    server_enforced_ttl, max_views, created_at_ms, updated_at_ms,
                    expires_at_ms, revoked_at_ms, status, revocation_json, content_sha256, last_error
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16, ?17, NULL, 'active', ?18, ?19, NULL)",
                params![
                    input.share_id,
                    input.block_id,
                    input.buffer_id,
                    input.lang,
                    input.title_preview,
                    input.protection_mode.as_str(),
                    input.driver_kind.as_str(),
                    input.profile_id,
                    input.public_url,
                    input.storage_backend,
                    input.object_key,
                    i64::from(input.revision.max(1)),
                    input.theme,
                    i64::from(input.server_enforced_ttl),
                    input.max_views.map(i64::from),
                    input.created_at_ms,
                    input.expires_at_ms,
                    input.revocation_json,
                    input.content_sha256,
                ],
            )
            .map_err(|e| db_err(format!("failed inserting block share: {e}")))?;

        self.get_block_share(input.share_id)?
            .ok_or_else(|| db_err("share missing after insert"))
    }

    pub fn update_block_share_synced(
        &self,
        input: &UpdateBlockShareSyncInput<'_>,
    ) -> Result<BlockShareRecord, CoreError> {
        self.ensure_share_tables()?;
        self.conn
            .execute(
                "UPDATE block_shares
                 SET title_preview = ?2,
                     storage_backend = ?3,
                     object_key = ?4,
                     revision = ?5,
                     updated_at_ms = ?6,
                     expires_at_ms = ?7,
                     revocation_json = ?8,
                     content_sha256 = ?9,
                     status = 'active',
                     last_error = NULL
                 WHERE share_id = ?1",
                params![
                    input.share_id,
                    input.title_preview,
                    input.storage_backend,
                    input.object_key,
                    i64::from(input.revision.max(1)),
                    input.updated_at_ms,
                    input.expires_at_ms,
                    input.revocation_json,
                    input.content_sha256,
                ],
            )
            .map_err(|e| db_err(format!("failed updating synced share: {e}")))?;
        self.get_block_share(input.share_id)?
            .ok_or_else(|| db_err("share missing after sync update"))
    }

    pub fn get_block_share(&self, share_id: &str) -> Result<Option<BlockShareRecord>, CoreError> {
        self.ensure_share_tables()?;
        let sql = format!("SELECT {SELECT_SHARE_COLS} FROM block_shares WHERE share_id = ?1");
        self.conn
            .query_row(&sql, [share_id], map_share_row)
            .optional()
            .map_err(|e| db_err(e.to_string()))
    }

    pub fn list_block_shares(&self, filter: &ShareListFilter) -> Result<Vec<BlockShareRecord>, CoreError> {
        self.ensure_share_tables()?;
        let limit = filter.limit.unwrap_or(200).clamp(1, 1000) as i64;
        let status_s = filter.status.map(|s| s.as_str().to_string());
        let sql = format!(
            "SELECT {SELECT_SHARE_COLS} FROM block_shares
             WHERE (?1 IS NULL OR block_id = ?1)
               AND (?2 IS NULL OR status = ?2)
             ORDER BY updated_at_ms DESC, created_at_ms DESC, share_id DESC
             LIMIT ?3"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(|e| db_err(e.to_string()))?;
        let rows = stmt
            .query_map(
                params![filter.block_id.as_deref(), status_s.as_deref(), limit],
                map_share_row,
            )
            .map_err(|e| db_err(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| db_err(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn list_all_block_shares(&self) -> Result<Vec<BlockShareRecord>, CoreError> {
        self.ensure_share_tables()?;
        let sql = format!("SELECT {SELECT_SHARE_COLS} FROM block_shares ORDER BY share_id ASC");
        let mut stmt = self.conn.prepare(&sql).map_err(|e| db_err(e.to_string()))?;
        let rows = stmt
            .query_map([], map_share_row)
            .map_err(|e| db_err(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| db_err(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn upsert_synced_block_share(&self, rec: &SyncedBlockShareV1) -> Result<(), CoreError> {
        self.ensure_share_tables()?;
        if rec.public_url.contains('#') {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "refusing to persist URL containing secret #fragment in SQLite",
                "Strip URL fragments before recording share metadata",
            ));
        }
        self.conn
            .execute(
                "INSERT INTO block_shares (
                    share_id, block_id, buffer_id, lang, title_preview,
                    protection_mode, driver_kind, profile_id, public_url,
                    storage_backend, object_key, revision, theme,
                    server_enforced_ttl, max_views, created_at_ms, updated_at_ms,
                    expires_at_ms, revoked_at_ms, status, revocation_json, content_sha256, last_error
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5,
                    ?6, ?7, ?8, ?9,
                    ?10, ?11, ?12, ?13,
                    ?14, ?15, ?16, ?17,
                    ?18, ?19, ?20, ?21, ?22, NULL
                )
                ON CONFLICT(share_id) DO UPDATE SET
                    block_id = excluded.block_id,
                    buffer_id = excluded.buffer_id,
                    lang = excluded.lang,
                    title_preview = excluded.title_preview,
                    protection_mode = excluded.protection_mode,
                    driver_kind = excluded.driver_kind,
                    profile_id = excluded.profile_id,
                    public_url = excluded.public_url,
                    storage_backend = excluded.storage_backend,
                    object_key = excluded.object_key,
                    revision = excluded.revision,
                    theme = excluded.theme,
                    server_enforced_ttl = excluded.server_enforced_ttl,
                    max_views = excluded.max_views,
                    created_at_ms = excluded.created_at_ms,
                    updated_at_ms = excluded.updated_at_ms,
                    expires_at_ms = excluded.expires_at_ms,
                    revoked_at_ms = excluded.revoked_at_ms,
                    status = excluded.status,
                    revocation_json = excluded.revocation_json,
                    content_sha256 = excluded.content_sha256,
                    last_error = CASE
                        WHEN excluded.status = 'revoking' AND block_shares.status = 'revoking'
                            THEN block_shares.last_error
                        ELSE NULL
                    END",
                params![
                    rec.share_id,
                    rec.block_id,
                    rec.buffer_id,
                    rec.lang,
                    rec.title_preview,
                    rec.protection_mode.as_str(),
                    rec.driver_kind.as_str(),
                    rec.profile_id,
                    rec.public_url,
                    rec.storage_backend,
                    rec.object_key,
                    i64::from(rec.revision.max(1)),
                    rec.theme,
                    i64::from(rec.server_enforced_ttl),
                    rec.max_views.map(i64::from),
                    rec.created_at_ms,
                    rec.updated_at_ms,
                    rec.expires_at_ms,
                    rec.revoked_at_ms,
                    rec.status.as_str(),
                    rec.revocation_json,
                    rec.content_sha256,
                ],
            )
            .map_err(|e| db_err(format!("failed upserting synced share: {e}")))?;

        if matches!(
            rec.status,
            ShareLifecycleStatus::Revoked | ShareLifecycleStatus::Expired
        ) {
            self.delete_all_share_secrets_for(&rec.share_id);
        } else {
            if let Some(tok) = rec
                .manage_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                self.save_share_secret(&share_manage_token_key(&rec.share_id), tok)?;
            }
            if rec.protection_mode != ShareProtectionMode::Public {
                if let Some(mk) = rec
                    .master_key_b64u
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.save_share_secret(&share_master_key_secret_key(&rec.share_id), mk)?;
                }
            }
        }
        Ok(())
    }

    pub fn delete_block_share_by_sync(&self, share_id: &str) -> Result<bool, CoreError> {
        self.ensure_share_tables()?;
        let changed = self
            .conn
            .execute("DELETE FROM block_shares WHERE share_id = ?1", [share_id])
            .map_err(|e| db_err(e.to_string()))?;
        self.delete_all_share_secrets_for(share_id);
        Ok(changed > 0)
    }

    pub fn list_active_and_revoking_shares(&self) -> Result<Vec<BlockShareRecord>, CoreError> {
        self.ensure_share_tables()?;
        let sql = format!(
            "SELECT {SELECT_SHARE_COLS} FROM block_shares
             WHERE status IN ('active', 'revoking')
             ORDER BY created_at_ms ASC"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(|e| db_err(e.to_string()))?;
        let rows = stmt
            .query_map([], map_share_row)
            .map_err(|e| db_err(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| db_err(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn active_share_counts_by_block(&self) -> Result<BTreeMap<String, usize>, CoreError> {
        self.ensure_share_tables()?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT block_id, COUNT(*) FROM block_shares
                 WHERE status IN ('active', 'revoking')
                 GROUP BY block_id",
            )
            .map_err(|e| db_err(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| db_err(e.to_string()))?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (bid, cnt) = row.map_err(|e| db_err(e.to_string()))?;
            out.insert(bid, cnt.max(0) as usize);
        }
        Ok(out)
    }

    pub fn due_expired_shares_for_sweep(&self, now_ms: i64) -> Result<Vec<BlockShareRecord>, CoreError> {
        self.ensure_share_tables()?;
        let sql = format!(
            "SELECT {SELECT_SHARE_COLS} FROM block_shares
             WHERE (status = 'active' AND expires_at_ms IS NOT NULL AND expires_at_ms <= ?1)
                OR status = 'revoking'
             ORDER BY expires_at_ms ASC, created_at_ms ASC
             LIMIT 100"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(|e| db_err(e.to_string()))?;
        let rows = stmt
            .query_map([now_ms], map_share_row)
            .map_err(|e| db_err(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| db_err(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn mark_share_revoked(&self, share_id: &str, now_ms: i64) -> Result<(), CoreError> {
        self.ensure_share_tables()?;
        self.conn
            .execute(
                "UPDATE block_shares
                 SET status = 'revoked', revoked_at_ms = ?2, last_error = NULL
                 WHERE share_id = ?1",
                params![share_id, now_ms],
            )
            .map_err(|e| db_err(e.to_string()))?;
        self.delete_all_share_secrets_for(share_id);
        Ok(())
    }

    pub fn mark_share_expired(&self, share_id: &str, now_ms: i64) -> Result<(), CoreError> {
        self.ensure_share_tables()?;
        self.conn
            .execute(
                "UPDATE block_shares
                 SET status = 'expired', revoked_at_ms = COALESCE(revoked_at_ms, ?2), last_error = NULL
                 WHERE share_id = ?1",
                params![share_id, now_ms],
            )
            .map_err(|e| db_err(e.to_string()))?;
        self.delete_all_share_secrets_for(share_id);
        Ok(())
    }

    pub fn mark_share_revoking_error(&self, share_id: &str, err_msg: &str) -> Result<(), CoreError> {
        self.ensure_share_tables()?;
        self.conn
            .execute(
                "UPDATE block_shares
                 SET status = 'revoking', last_error = ?2
                 WHERE share_id = ?1",
                params![share_id, err_msg],
            )
            .map_err(|e| db_err(e.to_string()))?;
        Ok(())
    }

    pub fn purge_inactive_share_record(&self, share_id: &str, force_abandon: bool) -> Result<(), CoreError> {
        self.ensure_share_tables()?;
        let Some(rec) = self.get_block_share(share_id)? else {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("share '{share_id}' not found"),
                "List shares via 'mynote share ls'",
            ));
        };
        if matches!(rec.status, ShareLifecycleStatus::Active) {
            return Err(CoreError::new(
                ErrorCode::ConflictPresent,
                format!("cannot remove active share '{share_id}' before revoking it"),
                "Revoke the share first via 'mynote share revoke'",
            ));
        }
        if matches!(rec.status, ShareLifecycleStatus::Revoking) && !force_abandon {
            return Err(CoreError::new(
                ErrorCode::ConflictPresent,
                format!("share '{share_id}' is still pending remote revocation"),
                "Retry revoke or pass --force-abandon to drop the local record only",
            ));
        }
        self.conn
            .execute("DELETE FROM block_shares WHERE share_id = ?1", [share_id])
            .map_err(|e| db_err(e.to_string()))?;
        self.delete_all_share_secrets_for(share_id);
        Ok(())
    }

    // ---------- E2EE multi-device share config sync (`MNSC` v1 in `key_material`) ----------

    pub fn get_share_config_material(&self) -> Result<Option<(i64, Vec<u8>)>, CoreError> {
        self.conn
            .query_row(
                "SELECT gen, blob FROM key_material WHERE kind = 'share_config'",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)),
            )
            .optional()
            .map_err(|e| db_err(e.to_string()))
    }

    pub fn upsert_share_config_material(&self, gen: i64, blob: &[u8], now_ms: i64) -> Result<(), CoreError> {
        let _ = decode_share_config_material(blob)?;
        if let Some((cur_gen, cur_blob)) = self.get_share_config_material()? {
            if gen < cur_gen {
                return Err(CoreError::new(
                    ErrorCode::CasMismatch,
                    format!("stale share_config gen {gen} < local gen {cur_gen}"),
                    "Fetch latest share_config from relay before retrying",
                ));
            }
            if gen == cur_gen && cur_blob != blob {
                return Err(CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("conflicting share_config payload at gen={gen}"),
                    "Reconcile share_config with relay",
                ));
            }
            if gen == cur_gen {
                return Ok(());
            }
        }
        self.conn
            .execute(
                "INSERT OR REPLACE INTO key_material (kind, gen, blob, updated_at_ms)
                 VALUES ('share_config', ?1, ?2, ?3)",
                params![gen, blob, now_ms],
            )
            .map_err(|e| db_err(e.to_string()))?;
        Ok(())
    }

    pub fn share_config_dirty(&self) -> bool {
        self.get_local_meta("share_config_dirty").as_deref() == Some("1")
    }

    pub fn set_share_config_dirty(&self, dirty: bool) -> Result<(), CoreError> {
        self.set_local_meta("share_config_dirty", if dirty { "1" } else { "0" })
    }

    pub fn load_share_target_tombstones(&self) -> BTreeMap<String, i64> {
        self.get_local_meta("share_target_tombstones")
            .and_then(|s| serde_json::from_str::<BTreeMap<String, i64>>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_share_target_tombstones(&self, map: &BTreeMap<String, i64>) -> Result<(), CoreError> {
        let json = serde_json::to_string(map).map_err(|e| db_err(e.to_string()))?;
        self.set_local_meta("share_target_tombstones", &json)
    }

    /// Record a local user mutation so the next sync round seals and pushes `share_config`.
    pub fn mark_share_config_locally_mutated(
        &self,
        deleted_profile: Option<(&str, i64)>,
    ) -> Result<(), CoreError> {
        let mut tombstones = self.load_share_target_tombstones();
        if let Some((pid, deleted_at_ms)) = deleted_profile {
            let cur = tombstones.get(pid).copied().unwrap_or(0);
            tombstones.insert(pid.to_string(), cur.max(deleted_at_ms));
            self.save_share_target_tombstones(&tombstones)?;
        } else {
            let live_ids: std::collections::BTreeSet<String> = self
                .list_share_driver_profiles()?
                .into_iter()
                .map(|p| p.profile_id)
                .collect();
            let before = tombstones.len();
            tombstones.retain(|pid, _| !live_ids.contains(pid));
            if tombstones.len() != before {
                self.save_share_target_tombstones(&tombstones)?;
            }
        }
        self.set_share_config_dirty(true)
    }

    pub fn export_local_share_config_plaintext(&self) -> Result<ShareConfigPlaintextV1, CoreError> {
        #[derive(Deserialize)]
        struct RawCfg {
            #[serde(default)]
            endpoint: String,
            #[serde(default)]
            storage_backend: ShareStorageBackend,
        }
        let mut targets = Vec::new();
        for p in self.list_share_driver_profiles()? {
            let cfg: RawCfg = serde_json::from_str(&p.config_json).unwrap_or(RawCfg {
                endpoint: String::new(),
                storage_backend: ShareStorageBackend::Auto,
            });
            let api_token = self
                .load_share_secret(&share_driver_secret_key(&p.profile_id, "api_token"))?
                .map(|z| z.as_str().to_string());
            targets.push(SyncedShareTargetV1 {
                profile_id: p.profile_id,
                driver_kind: p.driver_kind,
                label: p.label,
                endpoint: cfg.endpoint,
                storage_backend: cfg.storage_backend,
                api_token,
                is_default: p.is_default,
                updated_at_ms: p.updated_at_ms,
            });
        }
        targets.sort_by(|a, b| a.profile_id.cmp(&b.profile_id));
        Ok(ShareConfigPlaintextV1 {
            v: 1,
            targets,
            deleted: self.load_share_target_tombstones(),
        })
    }

    pub fn seal_share_config_material_local(
        &self,
        plaintext: &ShareConfigPlaintextV1,
        gen: i64,
    ) -> Result<Vec<u8>, CoreError> {
        let smk = self.current_smk()?;
        let mut nonce = [0u8; 24];
        getrandom::fill(&mut nonce).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("CSPRNG failed sealing share_config: {e}"),
                "Retry",
            )
        })?;
        let mat = seal_share_config_material(self.current_smk_kid, smk, gen, plaintext, nonce)?;
        encode_share_config_material(&mat)
    }

    /// Apply merged share config targets to SQLite metadata + OS Keyring (never stores tokens in SQLite).
    pub fn apply_merged_share_config(&self, merged: &ShareConfigPlaintextV1) -> Result<bool, CoreError> {
        #[derive(Serialize)]
        struct RawCfg<'a> {
            endpoint: &'a str,
            storage_backend: ShareStorageBackend,
        }
        let current = self.export_local_share_config_plaintext()?;
        if &current == merged {
            return Ok(false);
        }
        for pid in merged.deleted.keys() {
            let _ = self.delete_share_driver_profile(pid)?;
        }
        for t in &merged.targets {
            let cfg_json = serde_json::to_string(&RawCfg {
                endpoint: &t.endpoint,
                storage_backend: t.storage_backend,
            })
            .map_err(|e| db_err(e.to_string()))?;
            let rec = ShareDriverProfileRecord {
                profile_id: t.profile_id.clone(),
                driver_kind: t.driver_kind,
                label: t.label.clone(),
                config_json: cfg_json,
                is_default: t.is_default,
                updated_at_ms: t.updated_at_ms,
            };
            self.upsert_share_driver_profile(&rec)?;
            if let Some(tok) = t.api_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                self.save_share_secret(&share_driver_secret_key(&t.profile_id, "api_token"), tok)?;
            }
        }
        self.save_share_target_tombstones(&merged.deleted)?;
        Ok(true)
    }

    pub fn merge_and_apply_remote_share_config(
        &self,
        remote_blob: &[u8],
    ) -> Result<ShareConfigSyncApplyOutcome, CoreError> {
        let mat = decode_share_config_material(remote_blob)?;
        let remote = unseal_share_config_material_with_keyring(&mat, &self.smks)?;
        let local = self.export_local_share_config_plaintext()?;
        let merged = merge_share_config_plaintexts(&local, &remote);
        let applied_changes = self.apply_merged_share_config(&merged)?;
        let needs_push_merged = merged != remote;
        Ok(ShareConfigSyncApplyOutcome {
            applied_changes,
            merged,
            needs_push_merged,
        })
    }
}

pub struct ShareConfigSyncApplyOutcome {
    pub applied_changes: bool,
    pub merged: ShareConfigPlaintextV1,
    pub needs_push_merged: bool,
}
