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
use crate::share::{ShareDriverKind, ShareStorageBackend};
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
