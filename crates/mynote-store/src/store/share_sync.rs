//! E2EE multi-device share ledger + target state sync (`ShareStatePlaintextV1` inside `MNSC` v1).
//!
//! Security invariants:
//! - `#k=<master_key>` URL fragments are forbidden from `block_shares.public_url`.
//! - Live per-share `manage_token` and `master_key_b64u` exist solely in OS Keyring storage
//!   and SMK-encrypted `MNSC` v1 envelopes (`key_material(kind = 'share_config')`).
//! - Terminal statuses (`revoked`, `expired`) and `deleted_shares` tombstones strip secrets and
//!   scrub OS Keyring entries when applied locally.

use super::shares::{share_manage_token_key, share_master_key_secret_key};
use super::LocalStore;
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::share::{
    decode_share_config_material, encode_share_config_material, merge_share_state_plaintexts,
    seal_share_state_material, unseal_share_state_material_with_keyring, ShareConfigPlaintextV1,
    ShareLifecycleStatus, ShareProtectionMode, ShareStatePlaintextV1, SyncedBlockShareV1,
};
use std::collections::{BTreeMap, BTreeSet};

const SHARE_RECORD_TOMBSTONES_META: &str = "share_record_tombstones";
const SHARE_LEDGER_SYNC_SEEDED_META: &str = "share_ledger_sync_v1";

pub struct ShareStateSyncApplyOutcome {
    pub applied_changes: bool,
    pub merged: ShareStatePlaintextV1,
    pub needs_push_merged: bool,
}

fn db_err(msg: impl Into<String>) -> CoreError {
    CoreError::new(
        ErrorCode::IntegrityError,
        msg,
        "Check local SQLite database permissions and integrity",
    )
}

impl LocalStore {
    pub fn load_share_record_tombstones(&self) -> BTreeMap<String, i64> {
        self.get_local_meta(SHARE_RECORD_TOMBSTONES_META)
            .and_then(|s| serde_json::from_str::<BTreeMap<String, i64>>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_share_record_tombstones(&self, map: &BTreeMap<String, i64>) -> Result<(), CoreError> {
        let json = serde_json::to_string(map).map_err(|e| db_err(e.to_string()))?;
        self.set_local_meta(SHARE_RECORD_TOMBSTONES_META, &json)
    }

    pub fn share_ledger_sync_seeded(&self) -> bool {
        self.get_local_meta(SHARE_LEDGER_SYNC_SEEDED_META).as_deref() == Some("1")
    }

    pub fn set_share_ledger_sync_seeded(&self, seeded: bool) -> Result<(), CoreError> {
        self.set_local_meta(SHARE_LEDGER_SYNC_SEEDED_META, if seeded { "1" } else { "0" })
    }

    /// Record a local share lifecycle mutation or purge so the next sync round pushes `MNSC` v1.
    pub fn mark_share_ledger_locally_mutated(
        &self,
        purged_share: Option<(&str, i64)>,
    ) -> Result<(), CoreError> {
        let mut tombstones = self.load_share_record_tombstones();
        if let Some((sid, deleted_at_ms)) = purged_share {
            let cur = tombstones.get(sid).copied().unwrap_or(0);
            tombstones.insert(sid.to_string(), cur.max(deleted_at_ms));
            self.save_share_record_tombstones(&tombstones)?;
        } else {
            let live_ids: BTreeSet<String> = self
                .list_all_block_shares()?
                .into_iter()
                .map(|s| s.share_id)
                .collect();
            let before = tombstones.len();
            tombstones.retain(|sid, _| !live_ids.contains(sid));
            if tombstones.len() != before {
                self.save_share_record_tombstones(&tombstones)?;
            }
        }
        self.set_share_config_dirty(true)
    }

    pub fn export_local_share_state_plaintext(&self) -> Result<ShareStatePlaintextV1, CoreError> {
        let cfg = self.export_local_share_config_plaintext()?;
        let mut shares = Vec::new();
        for s in self.list_all_block_shares()? {
            let is_terminal = matches!(
                s.status,
                ShareLifecycleStatus::Revoked | ShareLifecycleStatus::Expired
            );
            let manage_token = if is_terminal {
                None
            } else {
                self.load_share_secret(&share_manage_token_key(&s.share_id))?
                    .map(|z| z.as_str().trim().to_string())
                    .filter(|t| !t.is_empty())
            };
            let master_key_b64u = if is_terminal || s.protection_mode == ShareProtectionMode::Public {
                None
            } else {
                self.load_share_secret(&share_master_key_secret_key(&s.share_id))?
                    .map(|z| z.as_str().trim().to_string())
                    .filter(|t| !t.is_empty())
            };
            shares.push(SyncedBlockShareV1 {
                share_id: s.share_id,
                block_id: s.block_id,
                buffer_id: s.buffer_id,
                lang: s.lang,
                title_preview: s.title_preview,
                protection_mode: s.protection_mode,
                driver_kind: s.driver_kind,
                profile_id: s.profile_id,
                public_url: s.public_url,
                storage_backend: s.storage_backend,
                object_key: s.object_key,
                revision: s.revision.max(1),
                theme: s.theme,
                server_enforced_ttl: s.server_enforced_ttl,
                max_views: s.max_views,
                created_at_ms: s.created_at_ms,
                updated_at_ms: s.updated_at_ms,
                expires_at_ms: s.expires_at_ms,
                revoked_at_ms: s.revoked_at_ms,
                status: s.status,
                revocation_json: s.revocation_json,
                content_sha256: s.content_sha256,
                manage_token,
                master_key_b64u,
            });
        }
        shares.sort_by(|a, b| a.share_id.cmp(&b.share_id));
        Ok(ShareStatePlaintextV1 {
            v: 1,
            targets: cfg.targets,
            deleted: cfg.deleted,
            shares,
            deleted_shares: self.load_share_record_tombstones(),
        })
    }

    pub fn seal_share_state_material_local(
        &self,
        plaintext: &ShareStatePlaintextV1,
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
        let mat = seal_share_state_material(self.current_smk_kid, smk, gen, plaintext, nonce)?;
        encode_share_config_material(&mat)
    }

    /// Apply merged share targets + share ledger rows to SQLite metadata and OS Keyring.
    pub fn apply_merged_share_state(&self, merged: &ShareStatePlaintextV1) -> Result<bool, CoreError> {
        let current = self.export_local_share_state_plaintext()?;
        if current == *merged {
            return Ok(false);
        }
        let cfg_slice = ShareConfigPlaintextV1 {
            v: merged.v,
            targets: merged.targets.clone(),
            deleted: merged.deleted.clone(),
        };
        let _ = self.apply_merged_share_config(&cfg_slice)?;
        for sid in merged.deleted_shares.keys() {
            let _ = self.delete_block_share_by_sync(sid)?;
        }
        for s in &merged.shares {
            self.upsert_synced_block_share(s)?;
        }
        self.save_share_record_tombstones(&merged.deleted_shares)?;
        Ok(true)
    }

    pub fn merge_and_apply_remote_share_state(
        &self,
        remote_blob: &[u8],
    ) -> Result<ShareStateSyncApplyOutcome, CoreError> {
        let mat = decode_share_config_material(remote_blob)?;
        let remote = unseal_share_state_material_with_keyring(&mat, &self.smks)?;
        let local = self.export_local_share_state_plaintext()?;
        let merged = merge_share_state_plaintexts(&local, &remote);
        let applied_changes = self.apply_merged_share_state(&merged)?;
        let needs_push_merged = merged != remote;
        Ok(ShareStateSyncApplyOutcome {
            applied_changes,
            merged,
            needs_push_merged,
        })
    }
}
