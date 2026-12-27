//! Sans-I/O E2EE share target configuration sync (`MNSC` v1) & portable setup code (`mynote-share-cfg:v1:`).
//!
//! Security invariants:
//! - Encrypted strictly under the Space Master Key (`SMK`) using XChaCha20-Poly1305 with bijective
//!   256-byte bucket padding (`pad256`/`unpad256`) and AAD binding `"MNSC" || 0x01 || smk_kid || gen`.
//! - Strictly Sans-I/O and deterministic; compiles cleanly on `wasm32-unknown-unknown`
//!   and `--no-default-features`.
//! - Setup codes (`mynote-share-cfg:v1:...`) contain the publish token and must be handled as secrets.

use crate::crypto::{pad256, unpad256, WIRE_VERSION};
use crate::error::{CoreError, ErrorCode};
use crate::ids::SmkKid;
use crate::share::{
    strip_url_fragment, ShareDriverKind, ShareLifecycleStatus, ShareProtectionMode, ShareStorageBackend,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64U;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

pub const MAGIC_MNSC: &[u8; 4] = b"MNSC";
pub const SHARE_SETUP_CODE_PREFIX: &str = "mynote-share-cfg:v1:";

const MNSC_HEADER_LEN: usize = 4 + 1 + 16 + 24; // 45 bytes
const MNSC_TAG_LEN: usize = 16;

fn cfg_integrity_err(msg: impl Into<String>) -> CoreError {
    CoreError::new(
        ErrorCode::IntegrityError,
        msg,
        "Share configuration envelope authentication or validation failed",
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedShareTargetV1 {
    pub profile_id: String,
    pub driver_kind: ShareDriverKind,
    pub label: String,
    pub endpoint: String,
    #[serde(default)]
    pub storage_backend: ShareStorageBackend,
    #[serde(default)]
    pub api_token: Option<String>,
    #[serde(default)]
    pub is_default: bool,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareConfigPlaintextV1 {
    pub v: u8,
    #[serde(default)]
    pub targets: Vec<SyncedShareTargetV1>,
    #[serde(default)]
    pub deleted: BTreeMap<String, i64>,
}

impl Default for ShareConfigPlaintextV1 {
    fn default() -> Self {
        Self {
            v: WIRE_VERSION,
            targets: Vec::new(),
            deleted: BTreeMap::new(),
        }
    }
}

fn default_storage_backend_str() -> String {
    "cf_r2".to_string()
}

fn default_revision_one() -> u32 {
    1
}

fn default_theme_auto() -> String {
    "auto".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedBlockShareV1 {
    pub share_id: String,
    pub block_id: String,
    pub buffer_id: String,
    pub lang: String,
    pub title_preview: String,
    pub protection_mode: ShareProtectionMode,
    pub driver_kind: ShareDriverKind,
    pub profile_id: String,
    pub public_url: String,
    #[serde(default = "default_storage_backend_str")]
    pub storage_backend: String,
    #[serde(default)]
    pub object_key: String,
    #[serde(default = "default_revision_one")]
    pub revision: u32,
    #[serde(default = "default_theme_auto")]
    pub theme: String,
    #[serde(default = "default_true")]
    pub server_enforced_ttl: bool,
    #[serde(default)]
    pub max_views: Option<u32>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    #[serde(default)]
    pub expires_at_ms: Option<i64>,
    #[serde(default)]
    pub revoked_at_ms: Option<i64>,
    pub status: ShareLifecycleStatus,
    #[serde(default)]
    pub revocation_json: String,
    #[serde(default)]
    pub content_sha256: String,
    #[serde(default)]
    pub manage_token: Option<String>,
    #[serde(default)]
    pub master_key_b64u: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareStatePlaintextV1 {
    pub v: u8,
    #[serde(default)]
    pub targets: Vec<SyncedShareTargetV1>,
    #[serde(default)]
    pub deleted: BTreeMap<String, i64>,
    #[serde(default)]
    pub shares: Vec<SyncedBlockShareV1>,
    #[serde(default)]
    pub deleted_shares: BTreeMap<String, i64>,
}

impl Default for ShareStatePlaintextV1 {
    fn default() -> Self {
        Self {
            v: WIRE_VERSION,
            targets: Vec::new(),
            deleted: BTreeMap::new(),
            shares: Vec::new(),
            deleted_shares: BTreeMap::new(),
        }
    }
}

fn clean_opt_secret(opt: Option<String>) -> Option<String> {
    opt.and_then(|s| {
        let t = s.trim();
        (!t.is_empty()).then(|| t.to_string())
    })
}

fn normalize_synced_share(mut s: SyncedBlockShareV1) -> Result<SyncedBlockShareV1, CoreError> {
    if s.share_id.trim().is_empty() {
        return Err(cfg_integrity_err("synced share missing share_id"));
    }
    if s.public_url.contains('#') {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "refusing to sync share URL containing secret #fragment",
            "Strip URL fragments before syncing share metadata",
        ));
    }
    s.revision = s.revision.max(1);
    s.manage_token = clean_opt_secret(s.manage_token);
    s.master_key_b64u = clean_opt_secret(s.master_key_b64u);
    if matches!(
        s.status,
        ShareLifecycleStatus::Revoked | ShareLifecycleStatus::Expired
    ) {
        s.manage_token = None;
        s.master_key_b64u = None;
    } else if s.protection_mode == ShareProtectionMode::Public {
        s.master_key_b64u = None;
    }
    Ok(s)
}

fn normalize_synced_share_lossy(mut s: SyncedBlockShareV1) -> SyncedBlockShareV1 {
    s.public_url = strip_url_fragment(&s.public_url).to_string();
    s.revision = s.revision.max(1);
    s.manage_token = clean_opt_secret(s.manage_token);
    s.master_key_b64u = clean_opt_secret(s.master_key_b64u);
    if matches!(
        s.status,
        ShareLifecycleStatus::Revoked | ShareLifecycleStatus::Expired
    ) {
        s.manage_token = None;
        s.master_key_b64u = None;
    } else if s.protection_mode == ShareProtectionMode::Public {
        s.master_key_b64u = None;
    }
    s
}

fn share_status_rank(status: ShareLifecycleStatus) -> u8 {
    match status {
        ShareLifecycleStatus::Active => 0,
        ShareLifecycleStatus::Revoking => 1,
        ShareLifecycleStatus::Expired => 2,
        ShareLifecycleStatus::Revoked => 3,
    }
}

fn share_lww_key(s: &SyncedBlockShareV1) -> (u8, u32, i64, i64, &str, &str, &str, bool, bool, &str, &str) {
    (
        share_status_rank(s.status),
        s.revision,
        s.updated_at_ms,
        s.revoked_at_ms.unwrap_or(0),
        s.content_sha256.as_str(),
        s.public_url.as_str(),
        s.title_preview.as_str(),
        s.manage_token.is_some(),
        s.master_key_b64u.is_some(),
        s.manage_token.as_deref().unwrap_or(""),
        s.master_key_b64u.as_deref().unwrap_or(""),
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareConfigMaterialV1 {
    pub v: u8,
    pub gen: i64,
    pub smk_kid: SmkKid,
    pub envelope: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareSetupCodeV1 {
    pub v: u8,
    pub profile_id: String,
    pub label: String,
    pub endpoint: String,
    #[serde(default)]
    pub storage_backend: ShareStorageBackend,
    pub api_token: String,
}

/// Canonical `MNSC` AAD: `"MNSC" || 0x01 || smk_kid (16B) || gen (8B BE)`.
pub fn aad_mnsc(smk_kid: SmkKid, gen: i64) -> [u8; 4 + 1 + 16 + 8] {
    let mut aad = [0u8; 29];
    aad[0..4].copy_from_slice(MAGIC_MNSC);
    aad[4] = WIRE_VERSION;
    aad[5..21].copy_from_slice(smk_kid.as_bytes());
    aad[21..29].copy_from_slice(&gen.to_be_bytes());
    aad
}

/// Seal `ShareConfigPlaintextV1` under the given `SMK` into a `ShareConfigMaterialV1` envelope.
pub fn seal_share_config_material(
    smk_kid: SmkKid,
    smk: &[u8; 32],
    gen: i64,
    plaintext: &ShareConfigPlaintextV1,
    nonce: [u8; 24],
) -> Result<ShareConfigMaterialV1, CoreError> {
    if gen < 1 {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("share_config gen must be >= 1 (got {gen})"),
            "Provide a positive monotonic generation number",
        ));
    }
    if plaintext.v != WIRE_VERSION {
        return Err(cfg_integrity_err(format!(
            "unsupported ShareConfigPlaintextV1 version {}",
            plaintext.v
        )));
    }
    let raw = Zeroizing::new(
        rmp_serde::to_vec_named(plaintext)
            .map_err(|e| cfg_integrity_err(format!("failed encoding ShareConfigPlaintextV1: {e}")))?,
    );
    let padded = Zeroizing::new(pad256(&raw));
    let aad = aad_mnsc(smk_kid, gen);
    let cipher = XChaCha20Poly1305::new(smk.into());
    let xnonce = XNonce::from(nonce);
    let ct = cipher
        .encrypt(
            &xnonce,
            Payload {
                msg: padded.as_slice(),
                aad: &aad,
            },
        )
        .map_err(|_| cfg_integrity_err("MNSC XChaCha20-Poly1305 encryption failed"))?;
    let mut envelope = Vec::with_capacity(MNSC_HEADER_LEN + ct.len());
    envelope.extend_from_slice(MAGIC_MNSC);
    envelope.push(WIRE_VERSION);
    envelope.extend_from_slice(smk_kid.as_bytes());
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&ct);
    Ok(ShareConfigMaterialV1 {
        v: WIRE_VERSION,
        gen,
        smk_kid,
        envelope,
    })
}

fn validate_material_header(material: &ShareConfigMaterialV1) -> Result<([u8; 24], &[u8]), CoreError> {
    if material.v != WIRE_VERSION {
        return Err(cfg_integrity_err(format!(
            "unsupported ShareConfigMaterialV1 version {}",
            material.v
        )));
    }
    if material.gen < 1 {
        return Err(cfg_integrity_err(format!(
            "invalid share_config gen {}: must be >= 1",
            material.gen
        )));
    }
    let env = &material.envelope;
    if env.len() < MNSC_HEADER_LEN + 256 + MNSC_TAG_LEN {
        return Err(cfg_integrity_err("MNSC envelope truncated"));
    }
    if &env[0..4] != MAGIC_MNSC {
        return Err(cfg_integrity_err("MNSC magic mismatch"));
    }
    if env[4] != WIRE_VERSION {
        return Err(cfg_integrity_err(format!("unsupported MNSC version {}", env[4])));
    }
    if &env[5..21] != material.smk_kid.as_bytes() {
        return Err(cfg_integrity_err("MNSC header smk_kid mismatch"));
    }
    let mut nonce = [0u8; 24];
    nonce.copy_from_slice(&env[21..45]);
    Ok((nonce, &env[45..]))
}

/// Unseal `ShareConfigMaterialV1` using the matching `SMK`.
pub fn unseal_share_config_material(
    material: &ShareConfigMaterialV1,
    smk: &[u8; 32],
) -> Result<ShareConfigPlaintextV1, CoreError> {
    let (nonce, ct) = validate_material_header(material)?;
    let aad = aad_mnsc(material.smk_kid, material.gen);
    let cipher = XChaCha20Poly1305::new(smk.into());
    let xnonce = XNonce::from(nonce);
    let padded = Zeroizing::new(
        cipher
            .decrypt(&xnonce, Payload { msg: ct, aad: &aad })
            .map_err(|_| cfg_integrity_err("MNSC AEAD tag or AAD verification failed"))?,
    );
    let raw = unpad256(&padded)?;
    let parsed: ShareConfigPlaintextV1 = rmp_serde::from_slice(raw)
        .map_err(|e| cfg_integrity_err(format!("corrupt ShareConfigPlaintextV1 payload: {e}")))?;
    if parsed.v != WIRE_VERSION {
        return Err(cfg_integrity_err(format!(
            "unsupported ShareConfigPlaintextV1 version {}",
            parsed.v
        )));
    }
    Ok(parsed)
}

/// Unseal `ShareConfigMaterialV1` by looking up `material.smk_kid` in the device's SMK keyring.
pub fn unseal_share_config_material_with_keyring(
    material: &ShareConfigMaterialV1,
    smks: &BTreeMap<SmkKid, Zeroizing<[u8; 32]>>,
) -> Result<ShareConfigPlaintextV1, CoreError> {
    let smk = smks.get(&material.smk_kid).ok_or_else(|| {
        CoreError::new(
            ErrorCode::KeyMissing,
            format!(
                "missing SMK generation {} required to unwrap share_config gen {}",
                material.smk_kid, material.gen
            ),
            "Refresh device keys from desktop or unlock keyring with the 24-word recovery bundle",
        )
    })?;
    unseal_share_config_material(material, smk)
}

/// Seal `ShareStatePlaintextV1` (targets + share ledger) into the `MNSC` v1 envelope.
pub fn seal_share_state_material(
    smk_kid: SmkKid,
    smk: &[u8; 32],
    gen: i64,
    plaintext: &ShareStatePlaintextV1,
    nonce: [u8; 24],
) -> Result<ShareConfigMaterialV1, CoreError> {
    if gen < 1 {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("share_config gen must be >= 1 (got {gen})"),
            "Provide a positive monotonic generation number",
        ));
    }
    if plaintext.v != WIRE_VERSION {
        return Err(cfg_integrity_err(format!(
            "unsupported ShareStatePlaintextV1 version {}",
            plaintext.v
        )));
    }
    let mut normalized = plaintext.clone();
    normalized.shares = normalized
        .shares
        .into_iter()
        .map(normalize_synced_share)
        .collect::<Result<Vec<_>, _>>()?;
    normalized.shares.sort_by(|a, b| a.share_id.cmp(&b.share_id));
    let raw = Zeroizing::new(
        rmp_serde::to_vec_named(&normalized)
            .map_err(|e| cfg_integrity_err(format!("failed encoding ShareStatePlaintextV1: {e}")))?,
    );
    let padded = Zeroizing::new(pad256(&raw));
    let aad = aad_mnsc(smk_kid, gen);
    let cipher = XChaCha20Poly1305::new(smk.into());
    let xnonce = XNonce::from(nonce);
    let ct = cipher
        .encrypt(
            &xnonce,
            Payload {
                msg: padded.as_slice(),
                aad: &aad,
            },
        )
        .map_err(|_| cfg_integrity_err("MNSC XChaCha20-Poly1305 encryption failed"))?;
    let mut envelope = Vec::with_capacity(MNSC_HEADER_LEN + ct.len());
    envelope.extend_from_slice(MAGIC_MNSC);
    envelope.push(WIRE_VERSION);
    envelope.extend_from_slice(smk_kid.as_bytes());
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&ct);
    Ok(ShareConfigMaterialV1 {
        v: WIRE_VERSION,
        gen,
        smk_kid,
        envelope,
    })
}

/// Unseal `ShareStatePlaintextV1` (backward-compatible with target-only `ShareConfigPlaintextV1` blobs).
pub fn unseal_share_state_material(
    material: &ShareConfigMaterialV1,
    smk: &[u8; 32],
) -> Result<ShareStatePlaintextV1, CoreError> {
    let (nonce, ct) = validate_material_header(material)?;
    let aad = aad_mnsc(material.smk_kid, material.gen);
    let cipher = XChaCha20Poly1305::new(smk.into());
    let xnonce = XNonce::from(nonce);
    let padded = Zeroizing::new(
        cipher
            .decrypt(&xnonce, Payload { msg: ct, aad: &aad })
            .map_err(|_| cfg_integrity_err("MNSC AEAD tag or AAD verification failed"))?,
    );
    let raw = unpad256(&padded)?;
    let mut parsed: ShareStatePlaintextV1 = rmp_serde::from_slice(raw)
        .map_err(|e| cfg_integrity_err(format!("corrupt ShareStatePlaintextV1 payload: {e}")))?;
    if parsed.v != WIRE_VERSION {
        return Err(cfg_integrity_err(format!(
            "unsupported ShareStatePlaintextV1 version {}",
            parsed.v
        )));
    }
    parsed.shares = parsed
        .shares
        .into_iter()
        .map(normalize_synced_share)
        .collect::<Result<Vec<_>, _>>()?;
    parsed.shares.sort_by(|a, b| a.share_id.cmp(&b.share_id));
    Ok(parsed)
}

/// Unseal `ShareStatePlaintextV1` using the device's SMK keyring.
pub fn unseal_share_state_material_with_keyring(
    material: &ShareConfigMaterialV1,
    smks: &BTreeMap<SmkKid, Zeroizing<[u8; 32]>>,
) -> Result<ShareStatePlaintextV1, CoreError> {
    let smk = smks.get(&material.smk_kid).ok_or_else(|| {
        CoreError::new(
            ErrorCode::KeyMissing,
            format!(
                "missing SMK generation {} required to unwrap share_config gen {}",
                material.smk_kid, material.gen
            ),
            "Refresh device keys from desktop or unlock keyring with the 24-word recovery bundle",
        )
    })?;
    unseal_share_state_material(material, smk)
}

/// Encode `ShareConfigMaterialV1` as named-field MessagePack for `key_material(kind = 'share_config').blob`.
pub fn encode_share_config_material(material: &ShareConfigMaterialV1) -> Result<Vec<u8>, CoreError> {
    let _ = validate_material_header(material)?;
    rmp_serde::to_vec_named(material)
        .map_err(|e| cfg_integrity_err(format!("failed encoding ShareConfigMaterialV1: {e}")))
}

/// Decode and structurally validate a `ShareConfigMaterialV1` MessagePack blob.
pub fn decode_share_config_material(raw: &[u8]) -> Result<ShareConfigMaterialV1, CoreError> {
    let material: ShareConfigMaterialV1 = rmp_serde::from_slice(raw)
        .map_err(|e| cfg_integrity_err(format!("corrupt ShareConfigMaterialV1 payload: {e}")))?;
    let _ = validate_material_header(&material)?;
    Ok(material)
}

fn has_non_empty_token(t: &SyncedShareTargetV1) -> bool {
    t.api_token.as_deref().is_some_and(|s| !s.trim().is_empty())
}

fn target_lww_key(t: &SyncedShareTargetV1) -> (i64, bool, &str) {
    (t.updated_at_ms, has_non_empty_token(t), t.endpoint.as_str())
}

fn pick_winning_target<'a>(
    a: &'a SyncedShareTargetV1,
    b: &'a SyncedShareTargetV1,
) -> &'a SyncedShareTargetV1 {
    if target_lww_key(a) >= target_lww_key(b) {
        a
    } else {
        b
    }
}

/// Deterministic, commutative, idempotent LWW merge for `ShareConfigPlaintextV1`.
pub fn merge_share_config_plaintexts(
    local: &ShareConfigPlaintextV1,
    remote: &ShareConfigPlaintextV1,
) -> ShareConfigPlaintextV1 {
    let mut local_map: BTreeMap<&str, &SyncedShareTargetV1> = BTreeMap::new();
    for t in &local.targets {
        local_map.insert(t.profile_id.as_str(), t);
    }
    let mut remote_map: BTreeMap<&str, &SyncedShareTargetV1> = BTreeMap::new();
    for t in &remote.targets {
        remote_map.insert(t.profile_id.as_str(), t);
    }

    let mut all_ids: BTreeSet<&str> = BTreeSet::new();
    all_ids.extend(local_map.keys().copied());
    all_ids.extend(remote_map.keys().copied());
    all_ids.extend(local.deleted.keys().map(String::as_str));
    all_ids.extend(remote.deleted.keys().map(String::as_str));

    let mut targets = Vec::new();
    let mut deleted = BTreeMap::new();

    for id in all_ids {
        let del_ts = match (local.deleted.get(id), remote.deleted.get(id)) {
            (Some(&a), Some(&b)) => Some(a.max(b)),
            (Some(&a), None) => Some(a),
            (None, Some(&b)) => Some(b),
            (None, None) => None,
        };
        let winner = match (local_map.get(id), remote_map.get(id)) {
            (Some(&a), Some(&b)) => Some(pick_winning_target(a, b)),
            (Some(&a), None) => Some(a),
            (None, Some(&b)) => Some(b),
            (None, None) => None,
        };
        match (winner, del_ts) {
            (Some(live), Some(dt)) if dt >= live.updated_at_ms => {
                deleted.insert(id.to_string(), dt);
            }
            (Some(live), _) => {
                targets.push(live.clone());
            }
            (None, Some(dt)) => {
                deleted.insert(id.to_string(), dt);
            }
            (None, None) => {}
        }
    }

    targets.sort_by(|a, b| a.profile_id.cmp(&b.profile_id));

    // Normalize default invariant: exactly one default when `targets` is non-empty.
    if !targets.is_empty() {
        let mut chosen_idx: Option<usize> = None;
        for (i, t) in targets.iter().enumerate() {
            if t.is_default {
                chosen_idx = match chosen_idx {
                    None => Some(i),
                    Some(prev) => {
                        let a = &targets[prev];
                        let b = t;
                        if (b.updated_at_ms, a.profile_id.as_str()) > (a.updated_at_ms, b.profile_id.as_str())
                        {
                            Some(i)
                        } else {
                            Some(prev)
                        }
                    }
                };
            }
        }
        let default_idx = chosen_idx.unwrap_or_else(|| {
            targets
                .iter()
                .enumerate()
                .max_by_key(|(_, t)| (t.updated_at_ms, std::cmp::Reverse(t.profile_id.as_str())))
                .map(|(i, _)| i)
                .unwrap_or(0)
        });
        for (i, t) in targets.iter_mut().enumerate() {
            t.is_default = i == default_idx;
        }
    }

    ShareConfigPlaintextV1 {
        v: WIRE_VERSION,
        targets,
        deleted,
    }
}

/// Deterministic, commutative, associative, idempotent merge for `ShareStatePlaintextV1`.
pub fn merge_share_state_plaintexts(
    local: &ShareStatePlaintextV1,
    remote: &ShareStatePlaintextV1,
) -> ShareStatePlaintextV1 {
    let merged_cfg = merge_share_config_plaintexts(
        &ShareConfigPlaintextV1 {
            v: WIRE_VERSION,
            targets: local.targets.clone(),
            deleted: local.deleted.clone(),
        },
        &ShareConfigPlaintextV1 {
            v: WIRE_VERSION,
            targets: remote.targets.clone(),
            deleted: remote.deleted.clone(),
        },
    );

    let mut local_shares: BTreeMap<String, SyncedBlockShareV1> = BTreeMap::new();
    for s in &local.shares {
        let n = normalize_synced_share_lossy(s.clone());
        local_shares.insert(n.share_id.clone(), n);
    }
    let mut remote_shares: BTreeMap<String, SyncedBlockShareV1> = BTreeMap::new();
    for s in &remote.shares {
        let n = normalize_synced_share_lossy(s.clone());
        remote_shares.insert(n.share_id.clone(), n);
    }

    let mut all_ids: BTreeSet<String> = BTreeSet::new();
    all_ids.extend(local_shares.keys().cloned());
    all_ids.extend(remote_shares.keys().cloned());
    all_ids.extend(local.deleted_shares.keys().cloned());
    all_ids.extend(remote.deleted_shares.keys().cloned());

    let mut shares = Vec::new();
    let mut deleted_shares = BTreeMap::new();

    for id in all_ids {
        let del_ts = match (local.deleted_shares.get(&id), remote.deleted_shares.get(&id)) {
            (Some(&a), Some(&b)) => Some(a.max(b)),
            (Some(&a), None) => Some(a),
            (None, Some(&b)) => Some(b),
            (None, None) => None,
        };
        let winner = match (local_shares.get(&id), remote_shares.get(&id)) {
            (Some(a), Some(b)) => {
                let (mut win, lose) = if share_lww_key(a) >= share_lww_key(b) {
                    (a.clone(), b)
                } else {
                    (b.clone(), a)
                };
                if matches!(
                    win.status,
                    ShareLifecycleStatus::Revoked | ShareLifecycleStatus::Expired
                ) {
                    win.manage_token = None;
                    win.master_key_b64u = None;
                    win.revoked_at_ms = match (win.revoked_at_ms, lose.revoked_at_ms) {
                        (Some(x), Some(y)) => Some(x.min(y)),
                        (Some(x), None) | (None, Some(x)) => Some(x),
                        (None, None) => None,
                    };
                } else {
                    if win.manage_token.is_none() {
                        win.manage_token = lose.manage_token.clone();
                    }
                    if win.protection_mode != ShareProtectionMode::Public && win.master_key_b64u.is_none() {
                        win.master_key_b64u = lose.master_key_b64u.clone();
                    }
                }
                Some(win)
            }
            (Some(a), None) => Some(a.clone()),
            (None, Some(b)) => Some(b.clone()),
            (None, None) => None,
        };
        match (winner, del_ts) {
            (Some(live), Some(dt))
                if live.status != ShareLifecycleStatus::Active || dt >= live.updated_at_ms =>
            {
                deleted_shares.insert(id, dt);
            }
            (Some(live), _) => {
                shares.push(live);
            }
            (None, Some(dt)) => {
                deleted_shares.insert(id, dt);
            }
            (None, None) => {}
        }
    }

    shares.sort_by(|a, b| a.share_id.cmp(&b.share_id));

    ShareStatePlaintextV1 {
        v: WIRE_VERSION,
        targets: merged_cfg.targets,
        deleted: merged_cfg.deleted,
        shares,
        deleted_shares,
    }
}

/// Encode a portable `mynote-share-cfg:v1:...` setup code (contains the publish token).
pub fn encode_share_setup_code(code: &ShareSetupCodeV1) -> Result<String, CoreError> {
    if code.v != WIRE_VERSION {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("unsupported ShareSetupCodeV1 version {}", code.v),
            "Use version 1 setup codes",
        ));
    }
    if code.endpoint.trim().is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "share setup code endpoint cannot be empty",
            "Configure a valid https:// cloud-share Worker endpoint first",
        ));
    }
    if code.api_token.trim().is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "share setup code api_token cannot be empty",
            "Save the Cloudflare Share publish token before exporting a setup code",
        ));
    }
    let json = Zeroizing::new(
        serde_json::to_vec(code)
            .map_err(|e| cfg_integrity_err(format!("failed serializing share setup code: {e}")))?,
    );
    Ok(format!(
        "{SHARE_SETUP_CODE_PREFIX}{}",
        B64U.encode(json.as_slice())
    ))
}

/// Decode and validate a portable `mynote-share-cfg:v1:...` setup code.
pub fn decode_share_setup_code(raw: &str) -> Result<ShareSetupCodeV1, CoreError> {
    let trimmed = raw.trim();
    let payload = trimmed.strip_prefix(SHARE_SETUP_CODE_PREFIX).ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            "invalid share setup code prefix",
            "Expected a code starting with 'mynote-share-cfg:v1:'",
        )
    })?;
    let bytes = Zeroizing::new(B64U.decode(payload).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid base64url in share setup code: {e}"),
            "Copy the full 'mynote-share-cfg:v1:...' code without line breaks",
        )
    })?);
    let parsed: ShareSetupCodeV1 = serde_json::from_slice(&bytes).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid share setup code JSON: {e}"),
            "Re-export the setup code from a configured device",
        )
    })?;
    if parsed.v != WIRE_VERSION {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("unsupported share setup code version {}", parsed.v),
            "Upgrade mynote to import newer setup codes",
        ));
    }
    if parsed.profile_id.trim().is_empty()
        || parsed.endpoint.trim().is_empty()
        || parsed.api_token.trim().is_empty()
    {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "share setup code is missing profile_id, endpoint, or api_token",
            "Re-export the setup code from a device with a saved publish token",
        ));
    }
    Ok(parsed)
}
