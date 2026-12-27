//! Local desktop SQLite store (`M1-4`) implementing full M1 wire-format writes,
//! multi-leaf materialization, FTS5 indexing, default read-only Markdown mirror (`F-19`),
//! `VACUUM INTO` backups, Heynote import (`M1-5`), SMK rotation, and offline restore (`INV-RECOVERY`).

use crate::credentials::{
    delete_device_credentials, exclude_from_os_backups, load_device_credentials, save_device_credentials,
    write_atomic_0600, DeviceCredentials,
};
use crate::heynote::{load_heynote_path, ParsedHeynoteBuffer};
use crate::schema::{init_connection, vacuum_into};
use mynote_core::crypto::{
    decrypt_mnb1, decrypt_mnr1, decrypt_mns1, encrypt_mnb1, encrypt_mnr1, encrypt_mns1, peek_envelope_kid,
    seal_mnrs, KeyRecordV1, RecoveryKeypair, RecoveryKeyringV1, SmkGenerationBytes, MAGIC_MNR1, MAGIC_MNS1,
    MNRS_KIND_SMK,
};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::fractional_index;
use mynote_core::hlc::{Hlc, HlcClock};
use mynote_core::ids::{
    BlockId, BufferId, DeviceId, JournalEpoch, KeyId, MonotonicUlidGen, OpId, SmkKid, Ulid,
};
use mynote_core::keys::KeyTableState;
use mynote_core::materialize::{materialize_block, materialize_buffer, DecodedOp};
use mynote_core::model::{
    BlockState, EntityType, InnerOpV1, KeyMaterialKind, KeyRecordRow, LeafBody, MaterializedBlock,
    MaterializedBuffer, OpBodyV1, OpType, ShredMarkState,
};
use mynote_core::sim::offline_restore_from_r2;
use mynote_core::sync::{EngineSnapshot, LocalOpRecord, StoreMutation};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

pub type SmkMap = BTreeMap<SmkKid, Zeroizing<[u8; 32]>>;

/// Parameters for applying a remote block op during sync or conflict/lock simulation.
#[derive(Clone, Debug)]
pub struct RemoteBlockOpParams {
    pub remote_device: DeviceId,
    pub block_id: BlockId,
    pub op_id: OpId,
    pub parents: Vec<OpId>,
    pub op_type: OpType,
    pub hlc: Hlc,
    pub tier: u8,
    pub key_id: KeyId,
    pub new_key_record: Option<(u32, Vec<u8>)>,
    pub mnb1: Vec<u8>,
    pub public_hint: Option<String>,
}

pub(super) struct BlockSummaryRow {
    pub(super) id: String,
    pub(super) buffer_id: String,
    pub(super) buffer_name: String,
    pub(super) position: String,
    pub(super) lang: String,
    pub(super) is_locked: bool,
    pub(super) public_hint: Option<String>,
    pub(super) display_op_id: Option<String>,
    pub(super) updated_at_ms: i64,
}

pub(super) struct BlockDetailRow {
    pub(super) buffer_id: String,
    pub(super) position: String,
    pub(super) lang: String,
    pub(super) public_hint: Option<String>,
    pub(super) state: String,
    pub(super) is_locked: bool,
    pub(super) display_op_id: Option<String>,
    pub(super) updated_at_ms: i64,
    pub(super) deleted_at_ms: Option<i64>,
}

pub(super) struct BlockLeafRow {
    pub(super) op_id: String,
    pub(super) hlc: String,
    pub(super) device_id: String,
    pub(super) actor: String,
    pub(super) body_state: String,
    pub(super) tier: Option<i64>,
    pub(super) content: Option<String>,
}

pub(super) struct LeafInsertRow<'a> {
    pub(super) body_state: &'static str,
    pub(super) tier: Option<i64>,
    pub(super) key_id: Option<String>,
    pub(super) content: Option<&'a str>,
    pub(super) ciphertext: Option<&'a [u8]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WriteReceipt {
    pub block_id: String,
    pub op_id: String,
    pub head_op_ids: Vec<String>,
    pub buffer_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotent_replay: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeleteReceipt {
    pub block_id: String,
    pub op_id: String,
    pub head_op_ids: Vec<String>,
    pub buffer_id: String,
    pub in_trash: bool,
    pub shred_not_before_ms: Option<i64>,
    pub shred_state: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockSummaryDto {
    pub id: String,
    pub buffer_id: String,
    pub buffer_name: String,
    pub position: String,
    pub lang: String,
    pub is_locked: bool,
    pub redacted: bool,
    pub public_hint: Option<String>,
    pub head_op_ids: Vec<String>,
    pub display_op_id: Option<String>,
    pub has_conflict: bool,
    pub byte_size: Option<usize>,
    pub preview: Option<String>,
    pub actor: String,
    pub updated_at_ms: i64,
}

#[path = "../m2_vault_shred.rs"]
mod m2_vault_shred;
pub use m2_vault_shred::{
    BlockHistoryContentDto, BlockedTier2OpDto, Tier2OpInput, TrashActionKeys, VaultHeaderDto,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockVersionDto {
    pub op_id: String,
    pub hlc: String,
    pub device_id: String,
    pub actor: String,
    pub is_display: bool,
    pub is_locked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnb1_b64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnw1_b64: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockDetailDto {
    pub id: String,
    pub buffer_id: String,
    pub position: String,
    pub lang: String,
    pub is_locked: bool,
    pub redacted: bool,
    pub has_unlocked_concurrent_version: bool,
    pub public_hint: Option<String>,
    pub head_op_ids: Vec<String>,
    pub display_op_id: Option<String>,
    pub has_conflict: bool,
    pub content: Option<String>,
    pub versions: Vec<BlockVersionDto>,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BufferDto {
    pub id: String,
    pub name: String,
    pub position: String,
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_count: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BufferPatch<'a> {
    pub name: Option<&'a str>,
    pub after_id: Option<&'a str>,
    pub before_id: Option<&'a str>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrashItemDto {
    pub id: String,
    pub buffer_id: String,
    pub buffer_name: String,
    pub is_locked: bool,
    pub preview: Option<String>,
    pub deleted_at_ms: i64,
    pub deleted_by_device: String,
    pub actor: String,
    pub shred_not_before_ms: Option<i64>,
    pub shred_state: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntryDto {
    pub op_id: String,
    pub op_type: String,
    pub hlc: String,
    pub device_id: String,
    pub actor: String,
    pub content_available: bool,
    pub has_content: bool,
    pub is_locked: bool,
    pub shredded: bool,
    pub key_id: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct ResolvedRevertTarget {
    pub detail: BlockDetailDto,
    pub target: HistoryEntryDto,
    pub skipped_actor_ops: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RevertPreviewDto {
    pub dry_run: bool,
    pub block_id: String,
    pub current_head_op_id: Option<String>,
    pub target_op_id: String,
    pub target_actor: String,
    pub target_hlc: String,
    pub target_op_type: String,
    pub skipped_actor_ops: usize,
    pub is_locked: bool,
    pub preview: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImportSummaryDto {
    pub dry_run: bool,
    pub buffers_imported: usize,
    pub blocks_imported: usize,
    pub duplicate_sources: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecoveryDrillDto {
    pub ok: bool,
    pub keyring_generations: usize,
    pub includes_vkek: bool,
    pub drilled_at_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RestoreSummaryDto {
    pub restored_blocks: usize,
    pub restored_buffers: usize,
    pub skipped_shredded: usize,
    pub archive_segments: usize,
    pub key_snapshot_at_ms: i64,
    pub data_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
}

pub struct SpaceRecoveryInitInput<'a> {
    pub device_id: DeviceId,
    pub space_id: &'a str,
    pub space_locator: &'a str,
    pub owner_pk_hex: &'a str,
    pub sync_url: &'a str,
    pub device_token: &'a str,
    pub keyring_gen: u32,
    pub keyring_blob: &'a [u8],
    pub vault_header: Option<(i64, &'a [u8])>,
    pub clip_key_material: Option<(i64, &'a [u8])>,
    pub unsealed_smks: &'a [(SmkKid, Zeroizing<[u8; 32]>)],
    pub current_smk_kid: SmkKid,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeySelfCheckDto {
    pub ok: bool,
    pub last_run_ms: i64,
    pub blocks_missing_key: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrashStatusDto {
    pub count: usize,
    pub pending_confirm_count: usize,
    pub next_shred_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyncStatusDto {
    pub sync_state: String,
    pub epoch: Option<String>,
    pub last_seq: i64,
    pub pending_ops: usize,
    pub blocked_ops: usize,
    pub clock_skew_ms: i64,
    pub key_self_check: KeySelfCheckDto,
    pub trash: TrashStatusDto,
    pub recovery_drill_due: bool,
    pub last_recovery_drill_ms: Option<i64>,
    pub last_local_backup_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_client_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_client_version: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub update_available: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub upgrade_required: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadOnlyVersionHints {
    pub db_exists: bool,
    pub remote_min_version: Option<String>,
    pub remote_latest_version: Option<String>,
    pub upgrade_required_min_version: Option<String>,
    pub sync_state: String,
    pub pending_ops: usize,
    pub redacted_locked_count: usize,
}

#[derive(Serialize, Deserialize)]
pub(super) struct LocalSmkFile {
    pub(super) current_smk_kid: String,
    /// Map of `smk_kid -> hex(32B SMK)` (all historical generations permanently retained).
    pub(super) generations: BTreeMap<String, String>,
}

pub struct LocalStore {
    pub(crate) data_dir: PathBuf,
    pub(crate) conn: Connection,
    pub(super) device_id: DeviceId,
    pub(crate) ulid_gen: MonotonicUlidGen,
    pub(super) hlc_clock: HlcClock,
    pub(crate) current_smk_kid: SmkKid,
    pub(crate) smks: BTreeMap<SmkKid, Zeroizing<[u8; 32]>>,
    /// Present ONLY on the very first initialization call so CLI/UI can show it once.
    pub initial_recovery_words: Option<String>,
}

pub(super) fn op_type_str(op_type: OpType) -> &'static str {
    match op_type {
        OpType::Create => "CREATE",
        OpType::Update => "UPDATE",
        OpType::SetMeta => "SET_META",
        OpType::Lock => "LOCK",
        OpType::Unlock => "UNLOCK",
        OpType::Resolve => "RESOLVE",
        OpType::Delete => "DELETE",
    }
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1)
}

pub(crate) fn rand_bytes<const N: usize>() -> Result<[u8; N], CoreError> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("OS CSPRNG failure: {e}"),
            "Check system entropy source",
        )
    })?;
    Ok(buf)
}

pub(super) fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn next_patch_semver_fallback(current_version: &str) -> String {
    if let Some(norm) = mynote_core::normalize_semver(current_version) {
        let core = norm.split_once('+').map(|(pre, _)| pre).unwrap_or(norm.as_str());
        let (core_nums, has_pre) = match core.split_once('-') {
            Some((c, _)) => (c, true),
            None => (core, false),
        };
        if has_pre {
            return core_nums.to_string();
        }
        let mut parts = core_nums.split('.');
        if let (Some(maj), Some(min), Some(pat)) = (parts.next(), parts.next(), parts.next()) {
            if let Ok(p) = pat.parse::<u64>() {
                return format!("{maj}.{min}.{}", p.saturating_add(1));
            }
        }
    }
    "999999.0.0".to_string()
}

pub(super) fn decode_hex_32(s: &str) -> Result<Zeroizing<[u8; 32]>, CoreError> {
    if s.len() != 64 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            "corrupt SMK hex length",
            "Re-unlock keyring with 24-word recovery bundle",
        ));
    }
    let mut out = Zeroizing::new([0u8; 32]);
    for i in 0..32 {
        out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(|_| {
            CoreError::new(
                ErrorCode::IntegrityError,
                "corrupt SMK hex byte",
                "Re-unlock keyring with 24-word recovery bundle",
            )
        })?;
    }
    Ok(out)
}

pub(super) fn truncate_preview(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

pub(super) fn sanitize_mirror_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "unnamed".to_string()
    } else {
        out
    }
}

pub fn ensure_private_dir(path: &Path) -> Result<(), CoreError> {
    std::fs::create_dir_all(path).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("cannot create dir '{}': {e}", path.display()),
            "Check directory permissions",
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).map_err(|e| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("cannot set 0700 on '{}': {e}", path.display()),
                "Check directory ownership and permissions",
            )
        })?;
    }
    #[cfg(windows)]
    {
        crate::credentials::apply_windows_private_acl(path, true)?;
    }
    Ok(())
}

pub(crate) fn ensure_private_sqlite_files(db_path: &Path) -> Result<(), CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if db_path.exists() {
            std::fs::set_permissions(db_path, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("cannot set 0600 on '{}': {e}", db_path.display()),
                    "Check SQLite file ownership and permissions",
                )
            })?;
        }
        for suffix in ["-wal", "-shm"] {
            let sidecar = PathBuf::from(format!("{}{suffix}", db_path.display()));
            if sidecar.exists() {
                let _ = std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    #[cfg(windows)]
    {
        if db_path.exists() {
            crate::credentials::apply_windows_private_acl(db_path, false)?;
        }
        for suffix in ["-wal", "-shm"] {
            let sidecar = PathBuf::from(format!("{}{suffix}", db_path.display()));
            if sidecar.exists() {
                let _ = crate::credentials::apply_windows_private_acl(&sidecar, false);
            }
        }
    }
    Ok(())
}

mod blocks;
mod buffers;
mod history_trash;
mod materialize;
mod onboarding_space;
mod recovery_backup;
mod share_sync;
mod shares;
mod sync_apply;
mod version_and_state;

pub use share_sync::ShareStateSyncApplyOutcome;
pub use shares::{
    normalize_share_profile_id, share_driver_secret_key, share_manage_token_key, share_master_key_secret_key,
    BlockShareRecord, NewBlockShareInput, ShareConfigSyncApplyOutcome, ShareDriverProfileRecord,
    ShareListFilter, UpdateBlockShareSyncInput, SHARE_SECRET_PLUGIN_ID,
};

use sync_apply::{
    collect_mna1_files, collect_primary_mna1_files, resolve_invited_key_snapshot_path,
    resolve_primary_key_snapshot_path,
};
pub use sync_apply::{sniff_language, SyncApplySummary};

impl LocalStore {
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, CoreError> {
        Self::open_with_device_id(data_dir, None)
    }

    pub fn open_with_device_id(
        data_dir: impl AsRef<Path>,
        preset_device_id: Option<DeviceId>,
    ) -> Result<Self, CoreError> {
        let data_dir = data_dir.as_ref().to_path_buf();
        let backups_dir = data_dir.join("backups");
        let mirror_dir = data_dir.join("mirror");
        ensure_private_dir(&data_dir)?;
        ensure_private_dir(&backups_dir)?;
        ensure_private_dir(&mirror_dir)?;

        let db_path = data_dir.join("mynote.db");
        let conn = Connection::open(&db_path).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("cannot open SQLite '{}': {e}", db_path.display()),
                "Verify SQLite file permissions and integrity",
            )
        })?;
        init_connection(&conn, Some(&backups_dir))?;
        ensure_private_sqlite_files(&db_path)?;

        let smk_file_path = data_dir.join("smk_keyring.local.json");
        let mut ulid_gen = MonotonicUlidGen::new();

        // Load or initialize device_id + SMK + unified 24-word recovery bundle
        let existing_device: Option<String> = conn
            .query_row("SELECT value FROM local_meta WHERE key = 'device_id'", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "DB query failed"))?;

        let (device_id, current_smk_kid, smks, initial_recovery_words, is_fresh) = if let Some(dev_str) =
            existing_device
        {
            let dev = DeviceId::parse(dev_str)?;
            let (cur_kid, map) = Self::load_local_smks(&smk_file_path)?;
            (dev, cur_kid, map, None, false)
        } else {
            let dev = match preset_device_id {
                Some(d) => d,
                None => DeviceId::from_random_bytes(rand_bytes::<10>()?),
            };
            let now = now_ms();
            let entropy = Zeroizing::new(rand_bytes::<32>()?);
            let (kp, words) = RecoveryKeypair::from_entropy(&entropy)?;
            let smk1_kid = SmkKid::from_ulid(ulid_gen.next(now, rand_bytes::<10>()?));
            let smk1 = Zeroizing::new(rand_bytes::<32>()?);
            let sealed1 = seal_mnrs(
                &kp.recovery_pk,
                MNRS_KIND_SMK,
                smk1_kid.as_bytes(),
                &smk1,
                rand_bytes::<32>()?,
                rand_bytes::<24>()?,
            )?;
            let keyring = RecoveryKeyringV1 {
                v: 1,
                recovery_kid: kp.recovery_kid,
                recovery_pk: kp.recovery_pk,
                keyring_gen: 1,
                current_smk_kid: smk1_kid,
                smk_entries: vec![sealed1],
            };
            let kr_blob = rmp_serde::to_vec_named(&keyring)
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "encode keyring"))?;

            conn.execute(
                "INSERT INTO local_meta (key, value) VALUES ('device_id', ?1)",
                [dev.as_str()],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save device_id"))?;
            conn.execute(
                "INSERT INTO local_meta (key, value) VALUES ('bootstrap_completed', '0')",
                [],
            )
            .ok();
            conn.execute(
                "INSERT INTO local_meta (key, value) VALUES ('space_owner_pk', ?1)",
                [kp.owner_pk_hex()],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save space_owner_pk"))?;
            conn.execute(
                "INSERT INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('keyring', 1, ?1, ?2)",
                params![kr_blob, now as i64],
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "save keyring"))?;

            let mut map = BTreeMap::new();
            map.insert(smk1_kid, smk1);
            Self::save_local_smks(&smk_file_path, smk1_kid, &map)?;
            (dev, smk1_kid, map, Some(words), true)
        };

        let last_hlc_str: Option<String> = conn
            .query_row("SELECT MAX(hlc) FROM sync_ops", [], |r| r.get(0))
            .optional()
            .ok()
            .flatten();
        let prior_hlcs: Vec<Hlc> = last_hlc_str
            .and_then(|s| Hlc::parse(&s).ok())
            .into_iter()
            .collect();
        let hlc_clock = Self::build_hlc_clock_for_device(device_id.clone(), &prior_hlcs);

        let mut store = Self {
            data_dir,
            conn,
            device_id,
            ulid_gen,
            hlc_clock,
            current_smk_kid,
            smks,
            initial_recovery_words,
        };

        if is_fresh {
            exclude_from_os_backups(&store.data_dir);
            store.create_buffer("scratch", None, "human")?;
        } else {
            let _ = store.clear_satisfied_upgrade_gate(env!("CARGO_PKG_VERSION"));
            if !store.smks.is_empty() {
                // Read-only fast-path if no placeholder Ulid::ZERO block_keys exist.
                let _ = store.backfill_unknown_block_keys();
            }
        }
        Ok(store)
    }

    pub(super) fn save_local_smks(
        path: &Path,
        current: SmkKid,
        smks: &BTreeMap<SmkKid, Zeroizing<[u8; 32]>>,
    ) -> Result<(), CoreError> {
        let mut generations = BTreeMap::new();
        for (k, v) in smks {
            generations.insert(k.to_string(), encode_hex(v.as_ref()));
        }
        let file = LocalSmkFile {
            current_smk_kid: current.to_string(),
            generations,
        };
        let bytes = serde_json::to_vec_pretty(&file)
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "serialize SMK store"))?;
        write_atomic_0600(path, &bytes)
    }

    pub(super) fn load_local_smks(path: &Path) -> Result<(SmkKid, SmkMap), CoreError> {
        let bytes = std::fs::read(path).map_err(|e| {
            CoreError::new(
                ErrorCode::KeyMissing,
                format!("missing local SMK keystore '{}': {e}", path.display()),
                "Run 'mynote keyring unlock' with your 24-word recovery bundle",
            )
        })?;
        let file: LocalSmkFile = serde_json::from_slice(&bytes)
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "corrupt SMK keystore"))?;
        let cur = SmkKid::parse(&file.current_smk_kid)?;
        let mut map = BTreeMap::new();
        for (k, v) in file.generations {
            map.insert(SmkKid::parse(&k)?, decode_hex_32(&v)?);
        }
        Ok((cur, map))
    }

    pub(super) fn build_hlc_clock_for_device(device_id: DeviceId, prior_hlcs: &[Hlc]) -> HlcClock {
        let now = now_ms();
        let mut clock = HlcClock::new(device_id, now);
        for h in prior_hlcs {
            let _ = clock.receive(now, h);
        }
        clock
    }

    /// Reload local `device_id` / `hlc_clock` and SMK generations from disk (e.g. after CLI
    /// `keyring rotate` / `keyring unlock` / `device claim` while the daemon is already running)
    /// and backfill any placeholder `Ulid::ZERO` `block_keys`.
    pub fn reload_smks_from_disk(&mut self) -> Result<bool, CoreError> {
        let _ = self.clear_satisfied_upgrade_gate(env!("CARGO_PKG_VERSION"));
        if let Some(dev_str) = self.get_local_meta("device_id") {
            let disk_dev = DeviceId::parse(dev_str)?;
            if disk_dev != self.device_id {
                let mut priors = vec![self.hlc_clock.current()];
                if let Some(db_h) = self.last_hlc_string().and_then(|s| Hlc::parse(&s).ok()) {
                    priors.push(db_h);
                }
                self.hlc_clock = Self::build_hlc_clock_for_device(disk_dev.clone(), &priors);
                self.device_id = disk_dev;
                if let Some(mut w) = self.initial_recovery_words.take() {
                    zeroize::Zeroize::zeroize(&mut w);
                }
            }
        }
        let path = self.data_dir.join("smk_keyring.local.json");
        let (cur, map) = Self::load_local_smks(&path)?;
        let changed = cur != self.current_smk_kid
            || map.len() != self.smks.len()
            || map
                .iter()
                .any(|(k, v)| self.smks.get(k).is_none_or(|old| old.as_ref() != v.as_ref()));
        if changed {
            self.current_smk_kid = cur;
            self.smks = map;
            let _ = self.backfill_unknown_block_keys()?;
        }
        Ok(changed)
    }

    /// Backfill `block_id` and `tier` on any `block_keys` rows that were synced before their SMK
    /// became available locally (stored temporarily with `block_id = Ulid::ZERO`).
    /// Performs ZERO SQLite writes when no placeholder rows exist.
    pub fn backfill_unknown_block_keys(&self) -> Result<usize, CoreError> {
        let zero = Ulid::ZERO.to_string();
        let pending: Vec<(String, i64, Vec<u8>)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT key_id, wrap_gen, key_record FROM block_keys WHERE block_id = ?1 AND key_record IS NOT NULL")
                .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "scan unknown block_keys"))?;
            let rows: Vec<(String, i64, Vec<u8>)> = stmt
                .query_map([&zero], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(|e| {
                    CoreError::new(ErrorCode::IntegrityError, e.to_string(), "map unknown block_keys")
                })?
                .filter_map(Result::ok)
                .collect();
            rows
        };
        if pending.is_empty() {
            return Ok(0);
        }
        let mut updated = 0usize;
        for (kid_s, wrap_gen, mnr1) in pending {
            let Ok(kid) = KeyId::parse(&kid_s) else {
                continue;
            };
            let Some(smk_kid) = peek_envelope_kid(MAGIC_MNR1, &mnr1).ok().map(SmkKid::from_bytes) else {
                continue;
            };
            let Some(smk) = self.smks.get(&smk_kid) else {
                continue;
            };
            if let Ok(kr) = decrypt_mnr1(smk_kid, smk, kid, wrap_gen as u32, &mnr1) {
                self.conn
                    .execute(
                        "UPDATE block_keys SET block_id = ?1, tier = ?2 WHERE key_id = ?3",
                        params![kr.block_id.to_string(), kr.tier as i64, kid_s],
                    )
                    .map_err(|e| {
                        CoreError::new(ErrorCode::IntegrityError, e.to_string(), "backfill block_key")
                    })?;
                updated += 1;
            }
        }
        Ok(updated)
    }

    /// Enforce Bootstrap Gate (`INV-SYNC-3`):
    /// Before `bootstrap_completed == 1`, refuse non-CREATE mutations against remote-existing entities.
    pub(super) fn check_bootstrap_gate(
        &self,
        entity_type: EntityType,
        entity_id: &str,
        op_type: OpType,
    ) -> Result<(), CoreError> {
        if op_type == OpType::Create || self.get_local_meta("bootstrap_completed").as_deref() == Some("1") {
            return Ok(());
        }
        let has_sync_configured = self.get_local_meta("sync_url").is_some();
        let et_s = match entity_type {
            EntityType::Buffer => "buffer",
            EntityType::Block => "block",
        };
        let remote_seq_count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sync_ops WHERE entity_type = ?1 AND entity_id = ?2 AND server_seq IS NOT NULL",
                params![et_s, entity_id],
                |r| r.get(0),
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "bootstrap gate check"))?;
        let foreign_dev_count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sync_ops WHERE entity_type = ?1 AND entity_id = ?2 AND device_id != ?3",
                params![et_s, entity_id, self.device_id.as_str()],
                |r| r.get(0),
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "bootstrap gate check"))?;
        let local_create_count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sync_ops WHERE entity_type = ?1 AND entity_id = ?2 AND op_type = 'CREATE' AND device_id = ?3",
                params![et_s, entity_id, self.device_id.as_str()],
                |r| r.get(0),
            )
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "bootstrap gate check"))?;

        if remote_seq_count > 0 || local_create_count == 0 || (has_sync_configured && foreign_dev_count > 0) {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "Bootstrap Gate blocked {:?} on remote {et_s} '{entity_id}' before initial sync bootstrap completed",
                    op_type
                ),
                "Wait for initial sync bootstrap ('mynote sync pull') before modifying existing remote entities",
            ));
        }
        Ok(())
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn device_id(&self) -> &DeviceId {
        &self.device_id
    }

    pub fn read_device_id_if_initialized(data_dir: &Path) -> Option<DeviceId> {
        let db_path = data_dir.join("mynote.db");
        if !db_path.is_file() {
            return None;
        }
        let conn = Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(1_000));
        let raw: String = conn
            .query_row("SELECT value FROM local_meta WHERE key = 'device_id'", [], |r| {
                r.get(0)
            })
            .optional()
            .ok()??;
        DeviceId::parse(raw).ok()
    }

    /// Read D13 version hints and lightweight CLI metadata strictly read-only when `<data_dir>/mynote.db`
    /// already exists. NEVER creates `<data_dir>` or `mynote.db` on an uninitialized machine.
    pub fn read_version_hints_if_initialized(data_dir: &Path, current_version: &str) -> ReadOnlyVersionHints {
        let default_uninit = ReadOnlyVersionHints {
            db_exists: false,
            remote_min_version: None,
            remote_latest_version: None,
            upgrade_required_min_version: None,
            sync_state: "unconfigured".to_string(),
            pending_ops: 0,
            redacted_locked_count: 0,
        };
        let db_path = data_dir.join("mynote.db");
        if !db_path.is_file() {
            return default_uninit;
        }
        let Ok(conn) = Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) else {
            return default_uninit;
        };
        let _ = conn.busy_timeout(std::time::Duration::from_millis(1_000));
        let meta = |key: &str| -> Option<String> {
            conn.query_row("SELECT value FROM local_meta WHERE key = ?1", [key], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten()
        };
        let remote_min_version = meta("remote_min_version").and_then(|s| mynote_core::normalize_semver(&s));
        let remote_latest_version =
            meta("remote_latest_version").and_then(|s| mynote_core::normalize_semver(&s));
        let upgrade_required_min_version = meta("upgrade_required_min_version")
            .and_then(|s| mynote_core::normalize_semver(&s))
            .filter(|req_min| {
                mynote_core::semver_cmp(req_min, current_version) == Some(std::cmp::Ordering::Greater)
            });

        let pending_ops = conn
            .query_row(
                "SELECT COUNT(*) FROM sync_ops WHERE server_seq IS NULL AND sync_blocked_reason IS NULL",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize;
        let redacted_locked_count = conn
            .query_row(
                "SELECT COUNT(*) FROM blocks WHERE state = 'ACTIVE' AND is_locked = 1",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize;
        let has_conflict = conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM block_leaves l
                    JOIN blocks b ON b.id = l.block_id
                    WHERE b.state = 'ACTIVE' AND l.body_state != 'TOMBSTONE'
                    GROUP BY l.block_id HAVING COUNT(*) > 1
                 )",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            != 0;
        let is_revoked = meta("device_revoked_at_ms")
            .and_then(|s| s.parse::<i64>().ok())
            .is_some();
        let sync_state = if is_revoked {
            "device_revoked"
        } else if upgrade_required_min_version.is_some() {
            "upgrade_required"
        } else if pending_ops > 0 {
            "pending_offline"
        } else if has_conflict {
            "conflict_present"
        } else if meta("sync_url").is_some() {
            "synced"
        } else {
            "unconfigured"
        }
        .to_string();

        ReadOnlyVersionHints {
            db_exists: true,
            remote_min_version,
            remote_latest_version,
            upgrade_required_min_version,
            sync_state,
            pending_ops,
            redacted_locked_count,
        }
    }

    pub fn has_idempotency_key(&self, idem_key: &str) -> Result<bool, CoreError> {
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM idempotency_keys WHERE idem_key = ?1",
                [idem_key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::new(ErrorCode::IntegrityError, e.to_string(), "check idem_key"))?;
        Ok(exists.is_some())
    }

    pub fn current_keyring(&self) -> Result<RecoveryKeyringV1, CoreError> {
        let blob: Vec<u8> = self
            .conn
            .query_row("SELECT blob FROM key_material WHERE kind = 'keyring'", [], |r| {
                r.get(0)
            })
            .map_err(|e| CoreError::new(ErrorCode::KeyMissing, e.to_string(), "Recovery keyring missing"))?;
        rmp_serde::from_slice(&blob).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                e.to_string(),
                "Corrupt recovery keyring",
            )
        })
    }

    pub fn pending_op_count(&self) -> usize {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM sync_ops WHERE server_seq IS NULL AND sync_blocked_reason IS NULL",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize
    }

    pub fn redacted_locked_count(&self) -> usize {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM blocks WHERE state = 'ACTIVE' AND is_locked = 1",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize
    }

    pub fn has_any_conflict(&self) -> bool {
        self.conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM block_leaves l
                    JOIN blocks b ON b.id = l.block_id
                    WHERE b.state = 'ACTIVE' AND l.body_state != 'TOMBSTONE'
                    GROUP BY l.block_id HAVING COUNT(*) > 1
                 )",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            != 0
    }

    pub fn sync_state_label(&self) -> &'static str {
        self.sync_state_label_for(env!("CARGO_PKG_VERSION"))
    }

    pub fn sync_state_label_for(&self, current_version: &str) -> &'static str {
        if self.is_device_revoked() {
            "device_revoked"
        } else if self.is_upgrade_required_for(current_version).is_some() {
            "upgrade_required"
        } else if self.pending_op_count() > 0 {
            "pending_offline"
        } else if self.has_any_conflict() {
            "conflict_present"
        } else {
            let configured: Option<String> = self
                .conn
                .query_row("SELECT value FROM local_meta WHERE key = 'sync_url'", [], |r| {
                    r.get(0)
                })
                .optional()
                .unwrap_or(None);
            if configured.is_some() {
                "synced"
            } else {
                "unconfigured"
            }
        }
    }

    pub fn sync_status(&self) -> Result<SyncStatusDto, CoreError> {
        self.sync_status_for(env!("CARGO_PKG_VERSION"))
    }

    pub fn sync_status_for(&self, current_version: &str) -> Result<SyncStatusDto, CoreError> {
        let meta_str = |k: &str| -> Option<String> {
            self.conn
                .query_row("SELECT value FROM local_meta WHERE key = ?1", [k], |r| r.get(0))
                .optional()
                .unwrap_or(None)
        };
        let meta_i64 = |k: &str| -> Option<i64> { meta_str(k).and_then(|s| s.parse::<i64>().ok()) };

        let pending_ops = self.pending_op_count();
        let blocked_ops: usize = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sync_ops WHERE sync_blocked_reason IS NOT NULL",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize;
        let trash_count: usize = self
            .conn
            .query_row("SELECT COUNT(*) FROM blocks WHERE state = 'TRASHED'", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize;
        let pending_confirm_count = self.collect_pending_confirm_keys()?.0.len();
        let next_shred_ms: Option<i64> = self
            .conn
            .query_row(
                "SELECT MIN(not_before_ms) FROM shred_marks WHERE state = 'scheduled' AND not_before_ms IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or(None)
            .flatten();

        let (check_ok, missing) = self.key_self_check()?;
        let now = now_ms() as i64;
        let upgrade_req = self.is_upgrade_required_for(current_version);
        let latest_client_version = self.remote_latest_version();
        let min_client_version = self.remote_min_version().or_else(|| upgrade_req.clone());
        let upgrade_required = upgrade_req.is_some();
        let update_available = self.is_update_available_for(current_version);

        Ok(SyncStatusDto {
            sync_state: self.sync_state_label_for(current_version).to_string(),
            epoch: meta_str("journal_epoch"),
            last_seq: meta_i64("last_seq").unwrap_or(0),
            pending_ops,
            blocked_ops,
            clock_skew_ms: meta_i64("clock_skew_ms").unwrap_or(0),
            key_self_check: KeySelfCheckDto {
                ok: check_ok,
                last_run_ms: now,
                blocks_missing_key: missing.len(),
            },
            trash: TrashStatusDto {
                count: trash_count,
                pending_confirm_count,
                next_shred_ms,
            },
            recovery_drill_due: meta_str("recovery_drill_due").as_deref() == Some("1"),
            last_recovery_drill_ms: meta_i64("last_recovery_drill_ms"),
            last_local_backup_ms: meta_i64("last_local_backup_ms"),
            latest_client_version,
            min_client_version,
            update_available,
            upgrade_required,
        })
    }

    /// Unseal all SMK generations from synced `RecoveryKeyringV1` using the 24-word recovery bundle
    /// and persist them to local storage (`mynote keyring unlock`).
    pub fn unlock_keyring_with_words(&mut self, words: &str) -> Result<usize, CoreError> {
        let kp = RecoveryKeypair::from_mnemonic_words(words)?;
        let kr = self.current_keyring()?;
        let unsealed = kp.unseal_all_smks(&kr)?;
        if self.get_local_meta("space_owner_pk").is_none() {
            self.set_local_meta("space_owner_pk", &kp.owner_pk_hex())?;
        }
        for (kid, smk) in &unsealed {
            self.smks.insert(*kid, smk.clone());
        }
        self.current_smk_kid = kr.current_smk_kid;
        Self::save_local_smks(
            &self.data_dir.join("smk_keyring.local.json"),
            self.current_smk_kid,
            &self.smks,
        )?;
        self.backfill_unknown_block_keys()?;
        self.set_local_meta("last_seq", "0")?;
        self.rematerialize_all()?;
        Ok(unsealed.len())
    }
}

#[cfg(test)]
mod tests;
