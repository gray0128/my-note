//! M6 controlled accountless multi-tenant routing identifiers, public space locators,
//! client-side invite payload parsing, and desktop `ed25519-space-owner-v1` recovery signing
//! (`docs/data-structures.md` §1.4 & §3.5, `docs/interface-contracts.md` §2.3 & §4.2, D11).
//!
//! Strictly Sans-I/O: zero filesystem, network, or wall-clock calls.
//! The `space-owner` Cargo feature gates `ed25519-dalek` so Mobile PWA WASM (`--features pwa`)
//! incurs 0 bytes of binary delta.

use crate::error::{CoreError, ErrorCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64U;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

pub const SPACE_LOCATOR_PREFIX: &str = "mynote-space:v1:";
pub const INVITE_CODE_PREFIX: &str = "mynote-invite:v1:";
pub const RECOVER_DOMAIN_PREFIX: &[u8] = b"mynote-space-recover-v1\0";

const INVITED_SPACE_ID_LEN: usize = 3 + 16 + 1 + 16; // 36 chars: sp_<16b32>-<16hex>
const SELF_ROUTING_TOKEN_LEN: usize = 4 + INVITED_SPACE_ID_LEN + 1 + 64; // 105 chars
const LEGACY_TOKEN_LEN: usize = 4 + 64; // 68 chars
const SELF_ROUTING_PAIR_ID_LEN: usize = 3 + INVITED_SPACE_ID_LEN + 1 + 32; // 72 chars
const LEGACY_PAIR_ID_LEN: usize = 32; // 32 chars

fn is_lower_crockford_b32(b: u8) -> bool {
    matches!(
        b,
        b'0'..=b'9' | b'a'..=b'h' | b'j'..=b'k' | b'm'..=b'n' | b'p'..=b't' | b'v'..=b'z'
    )
}

fn is_lower_hex(b: u8) -> bool {
    b.is_ascii_digit() || matches!(b, b'a'..=b'f')
}

pub fn hex_encode_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Validated 36-char invited space identifier matching `^sp_([0-9a-hjkmnp-tv-z]{16})-([0-9a-f]{16})$`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct InvitedSpaceId(String);

impl InvitedSpaceId {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let bytes = raw.as_bytes();
        if bytes.len() != INVITED_SPACE_ID_LEN
            || &bytes[0..3] != b"sp_"
            || bytes[19] != b'-'
            || !bytes[3..19].iter().copied().all(is_lower_crockford_b32)
            || !bytes[20..36].iter().copied().all(is_lower_hex)
        {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("invalid invited space_id '{raw}'"),
                "Expected 'sp_<16 lowercase Crockford Base32>-<16 lowercase hex>'",
            ));
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for InvitedSpaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for InvitedSpaceId {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl<'de> Deserialize<'de> for InvitedSpaceId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Canonical multi-tenant space identifier (`"primary"` or `sp_<16b32>-<16hex>`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpaceId {
    Primary,
    Invited(InvitedSpaceId),
}

impl SpaceId {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim();
        if trimmed == "primary" {
            return Ok(Self::Primary);
        }
        InvitedSpaceId::parse(trimmed).map(Self::Invited)
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Primary => "primary",
            Self::Invited(s) => s.as_str(),
        }
    }

    pub fn is_primary(&self) -> bool {
        matches!(self, Self::Primary)
    }

    pub fn as_invited(&self) -> Option<&InvitedSpaceId> {
        match self {
            Self::Primary => None,
            Self::Invited(s) => Some(s),
        }
    }
}

impl fmt::Display for SpaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SpaceId {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for SpaceId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SpaceId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Mint a self-routing `device_token` (`mnt_<space_id>_<64hex>` for invited spaces,
/// legacy `mnt_<64hex>` for `"primary"`).
pub fn format_device_token(space_id: &SpaceId, rand_32: &[u8; 32]) -> String {
    let secret_hex = hex_encode_lower(rand_32);
    match space_id {
        SpaceId::Primary => format!("mnt_{secret_hex}"),
        SpaceId::Invited(sid) => format!("mnt_{}_{secret_hex}", sid.as_str()),
    }
}

/// Strictly parse the routing `SpaceId` from a `device_token` without bare `split('_')` (`F-MT-03`).
pub fn parse_device_token_space_id(token: &str) -> Result<SpaceId, CoreError> {
    let bytes = token.as_bytes();
    if bytes.starts_with(b"mnt_sp_") {
        if bytes.len() != SELF_ROUTING_TOKEN_LEN
            || bytes[40] != b'_'
            || !bytes[41..SELF_ROUTING_TOKEN_LEN]
                .iter()
                .copied()
                .all(is_lower_hex)
        {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "malformed self-routing device_token",
                "Expected mnt_<space_id>_<64 lowercase hex>",
            ));
        }
        let sid = InvitedSpaceId::parse(&token[4..40])?;
        return Ok(SpaceId::Invited(sid));
    }
    if bytes.starts_with(b"mnt_")
        && bytes.len() == LEGACY_TOKEN_LEN
        && bytes[4..LEGACY_TOKEN_LEN].iter().copied().all(is_lower_hex)
    {
        return Ok(SpaceId::Primary);
    }
    Err(CoreError::new(
        ErrorCode::InvalidArgument,
        "invalid device_token format",
        "Expected mnt_<64hex> or mnt_<space_id>_<64hex>",
    ))
}

/// Mint a self-routing `pair_id` (`pr_<space_id>_<32hex>` for invited spaces,
/// `<32hex>` for `"primary"`, which rejects `pr_sp_` prefixes per `F-MT-03`).
pub fn format_pair_id(space_id: &SpaceId, rand_16: &[u8; 16]) -> String {
    let rand_hex = hex_encode_lower(rand_16);
    match space_id {
        SpaceId::Primary => rand_hex,
        SpaceId::Invited(sid) => format!("pr_{}_{rand_hex}", sid.as_str()),
    }
}

/// Strictly parse the routing `SpaceId` from a `pair_id` without bare `split('_')` (`F-MT-03`).
pub fn parse_pair_id_space_id(pair_id: &str) -> Result<SpaceId, CoreError> {
    let bytes = pair_id.as_bytes();
    if bytes.starts_with(b"pr_sp_") {
        if bytes.len() != SELF_ROUTING_PAIR_ID_LEN
            || bytes[39] != b'_'
            || !bytes[40..SELF_ROUTING_PAIR_ID_LEN]
                .iter()
                .copied()
                .all(is_lower_hex)
        {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "malformed self-routing pair_id",
                "Expected pr_<space_id>_<32 lowercase hex>",
            ));
        }
        let sid = InvitedSpaceId::parse(&pair_id[3..39])?;
        return Ok(SpaceId::Invited(sid));
    }
    if bytes.len() == LEGACY_PAIR_ID_LEN && bytes.iter().copied().all(is_lower_hex) {
        return Ok(SpaceId::Primary);
    }
    Err(CoreError::new(
        ErrorCode::InvalidArgument,
        "invalid pair_id format",
        "Expected <32hex> or pr_<space_id>_<32hex>",
    ))
}

fn validate_sync_base_url(raw: &str) -> Result<String, CoreError> {
    let clean = raw.trim().trim_end_matches('/');
    let rest = clean
        .strip_prefix("https://")
        .or_else(|| clean.strip_prefix("http://"))
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("invalid sync URL '{raw}': scheme must be http:// or https://"),
                "Provide a valid Worker origin URL such as https://note.example.com",
            )
        })?;
    if rest.is_empty() || rest.contains('/') || rest.chars().any(char::is_whitespace) {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid sync base URL '{raw}': expected origin without path or whitespace"),
            "Provide a clean origin URL such as https://note.example.com",
        ));
    }
    Ok(clean.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceLocatorV1 {
    pub v: u8,
    pub u: String,
    pub space_id: InvitedSpaceId,
}

#[derive(Serialize, Deserialize)]
struct RawSpaceLocator {
    v: u8,
    u: String,
    space_id: String,
}

/// Encode a public non-secret space locator (`mynote-space:v1:<b64u>`, `docs/data-structures.md` §1.4).
pub fn encode_space_locator(sync_url: &str, space_id: &InvitedSpaceId) -> Result<String, CoreError> {
    let clean_url = validate_sync_base_url(sync_url)?;
    let raw = RawSpaceLocator {
        v: 1,
        u: clean_url,
        space_id: space_id.as_str().to_string(),
    };
    let json = serde_json::to_vec(&raw).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("space locator JSON encode failed: {e}"),
            "Retry",
        )
    })?;
    Ok(format!("{SPACE_LOCATOR_PREFIX}{}", B64U.encode(json)))
}

/// Decode and validate a public space locator (`mynote-space:v1:<b64u>`).
pub fn decode_space_locator(locator: &str) -> Result<SpaceLocatorV1, CoreError> {
    let trimmed = locator.trim();
    let b64 = trimmed.strip_prefix(SPACE_LOCATOR_PREFIX).ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            "space locator must start with 'mynote-space:v1:'",
            "Paste the 'mynote-space:v1:...' locator string saved when creating the space",
        )
    })?;
    let bytes = B64U.decode(b64).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid base64url in space locator: {e}"),
            "Verify the full 'mynote-space:v1:...' string was copied without truncation",
        )
    })?;
    let raw: RawSpaceLocator = serde_json::from_slice(&bytes).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("malformed space locator JSON: {e}"),
            "Verify the space locator string",
        )
    })?;
    if raw.v != 1 {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("unsupported space locator version {}", raw.v),
            "Upgrade mynote to support this space locator version",
        ));
    }
    let clean_url = validate_sync_base_url(&raw.u)?;
    if raw.space_id.trim() == "primary" {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "primary space uses 'mynote device bootstrap' rather than 'mynote space recover'",
            "Run 'mynote device bootstrap --url <https://...>' with BOOTSTRAP_TOKEN for the primary space",
        ));
    }
    let sid = InvitedSpaceId::parse(raw.space_id.trim())?;
    Ok(SpaceLocatorV1 {
        v: 1,
        u: clean_url,
        space_id: sid,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvitePayloadV1 {
    pub v: u8,
    pub u: String,
    pub space_id: InvitedSpaceId,
    pub exp_ms: u64,
    pub max_devices: usize,
    pub ops_quota_bytes: u64,
    pub clip_quota_bytes: u64,
    pub clip_max_items: usize,
    pub clip_ttl_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Deserialize)]
struct RawInvitePayload {
    v: u8,
    u: String,
    space_id: String,
    exp_ms: u64,
    max_devices: usize,
    ops_quota_bytes: u64,
    clip_quota_bytes: u64,
    clip_max_items: usize,
    clip_ttl_ms: u64,
    #[serde(default)]
    label: Option<String>,
}

/// Client-side parser for `mynote-invite:v1:<payload_b64u>.<mac_b64u>` (`docs/data-structures.md` §1.4).
/// Validates structure, 32-byte HMAC tag presence, `v == 1`, origin URL, `sp_...` syntax, positive
/// quotas, and `exp_ms > now_ms` before transmitting to the Worker edge (which verifies `K_invite` + `K_route`).
pub fn parse_invite_code_client(
    raw_code: &str,
    now_ms: Option<u64>,
) -> Result<(String, InvitePayloadV1), CoreError> {
    let trimmed = raw_code.trim();
    let body = trimmed.strip_prefix(INVITE_CODE_PREFIX).ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            "invite code must start with 'mynote-invite:v1:'",
            "Paste the complete one-time invite code issued by the operator",
        )
    })?;
    let Some(dot_idx) = body.find('.') else {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "malformed invite code: missing signature separator '.'",
            "Paste the complete 'mynote-invite:v1:<payload>.<mac>' code",
        ));
    };
    if dot_idx == 0 || body[dot_idx + 1..].contains('.') {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "malformed invite code segments",
            "Paste the complete 'mynote-invite:v1:<payload>.<mac>' code",
        ));
    }
    let payload_b64u = &body[..dot_idx];
    let mac_b64u = &body[dot_idx + 1..];
    let payload_bytes = B64U.decode(payload_b64u).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid invite payload base64url: {e}"),
            "Re-copy the invite code without spaces or line breaks",
        )
    })?;
    let mac_bytes = B64U.decode(mac_b64u).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid invite signature base64url: {e}"),
            "Re-copy the invite code without truncation",
        )
    })?;
    if mac_bytes.len() != 32 {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "invalid invite MAC length {} (expected 32 bytes)",
                mac_bytes.len()
            ),
            "Re-copy the complete invite code",
        ));
    }
    let raw: RawInvitePayload = serde_json::from_slice(&payload_bytes).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid invite payload JSON: {e}"),
            "Verify the invite code was not corrupted",
        )
    })?;
    if raw.v != 1 {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("unsupported invite version {} (expected 1)", raw.v),
            "Upgrade mynote or ask the operator for a v1 invite code",
        ));
    }
    let clean_url = validate_sync_base_url(&raw.u)?;
    let sid = InvitedSpaceId::parse(&raw.space_id)?;
    if raw.exp_ms == 0
        || raw.max_devices == 0
        || raw.ops_quota_bytes == 0
        || raw.clip_quota_bytes == 0
        || raw.clip_max_items == 0
        || raw.clip_ttl_ms == 0
    {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "invite quota fields must all be positive integers",
            "Ask the operator to re-issue a valid invite code",
        ));
    }
    if let Some(now) = now_ms {
        if raw.exp_ms <= now {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("invite code expired (exp_ms={} <= now_ms={now})", raw.exp_ms),
                "Ask the operator to issue a fresh invite code",
            ));
        }
    }
    Ok((
        trimmed.to_string(),
        InvitePayloadV1 {
            v: 1,
            u: clean_url,
            space_id: sid,
            exp_ms: raw.exp_ms,
            max_devices: raw.max_devices,
            ops_quota_bytes: raw.ops_quota_bytes,
            clip_quota_bytes: raw.clip_quota_bytes,
            clip_max_items: raw.clip_max_items,
            clip_ttl_ms: raw.clip_ttl_ms,
            label: raw.label,
        },
    ))
}

/// Build the domain-separated Ed25519 space recovery challenge message (`docs/data-structures.md` §3.5):
/// `"mynote-space-recover-v1\0" || space_id || "\0" || challenge_id || "\0" || challenge_nonce_hex || "\0" || device_id || "\0" || token_sha256_hex || "\0" || (revoke_existing ? "1" : "0")`
pub fn build_space_recover_message(
    space_id: &str,
    challenge_id: &str,
    challenge_nonce_hex: &str,
    device_id: &str,
    token_sha256_hex: &str,
    revoke_existing: bool,
) -> Vec<u8> {
    let tok_lower = token_sha256_hex.to_ascii_lowercase();
    let mut msg = Vec::with_capacity(
        RECOVER_DOMAIN_PREFIX.len()
            + space_id.len()
            + challenge_id.len()
            + challenge_nonce_hex.len()
            + device_id.len()
            + tok_lower.len()
            + 6,
    );
    msg.extend_from_slice(RECOVER_DOMAIN_PREFIX);
    msg.extend_from_slice(space_id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(challenge_id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(challenge_nonce_hex.as_bytes());
    msg.push(0);
    msg.extend_from_slice(device_id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(tok_lower.as_bytes());
    msg.push(0);
    msg.extend_from_slice(if revoke_existing { b"1" } else { b"0" });
    msg
}

#[cfg(feature = "space-owner")]
mod owner_crypto {
    use super::*;
    use bip39::{Language, Mnemonic};
    use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
    use hkdf::Hkdf;
    use sha2::Sha256;
    use zeroize::Zeroizing;

    pub const ED25519_SPACE_OWNER_INFO: &[u8] = b"ed25519-space-owner-v1";

    /// Derive the 32-byte non-secret `owner_pk` from `root_seed` (`F-MT-02`), zeroizing `owner_seed`
    /// and `SigningKey` immediately before returning.
    pub fn derive_space_owner_pk_from_root_seed(root_seed: &[u8; 32]) -> Result<[u8; 32], CoreError> {
        let hk = Hkdf::<Sha256>::new(None, root_seed);
        let mut owner_seed = Zeroizing::new([0u8; 32]);
        hk.expand(ED25519_SPACE_OWNER_INFO, owner_seed.as_mut())
            .map_err(|_| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    "HKDF ed25519-space-owner-v1 expansion failed",
                    "Internal HKDF error",
                )
            })?;
        let signing_key = SigningKey::from_bytes(&owner_seed);
        Ok(signing_key.verifying_key().to_bytes())
    }

    /// Ephemeral in-memory Ed25519 space owner signer derived from the 24-word recovery bundle.
    /// `SigningKey` zeroizes on drop (`ed25519-dalek` `zeroize` feature); NEVER persisted to disk.
    pub struct SpaceOwnerSigner {
        signing_key: SigningKey,
        pub owner_pk: [u8; 32],
    }

    impl SpaceOwnerSigner {
        pub fn from_entropy(entropy: &[u8; 32]) -> Result<Self, CoreError> {
            let hk1 = Hkdf::<Sha256>::new(Some(b"mynote-recovery-v1"), entropy);
            let mut root_seed = Zeroizing::new([0u8; 32]);
            hk1.expand(b"seed", root_seed.as_mut()).map_err(|_| {
                CoreError::new(
                    ErrorCode::IntegrityError,
                    "HKDF root seed expansion failed",
                    "Internal HKDF error",
                )
            })?;
            let hk_owner = Hkdf::<Sha256>::new(None, root_seed.as_ref());
            let mut owner_seed = Zeroizing::new([0u8; 32]);
            hk_owner
                .expand(ED25519_SPACE_OWNER_INFO, owner_seed.as_mut())
                .map_err(|_| {
                    CoreError::new(
                        ErrorCode::IntegrityError,
                        "HKDF ed25519-space-owner-v1 expansion failed",
                        "Internal HKDF error",
                    )
                })?;
            let signing_key = SigningKey::from_bytes(&owner_seed);
            let owner_pk = signing_key.verifying_key().to_bytes();
            Ok(Self {
                signing_key,
                owner_pk,
            })
        }

        pub fn from_mnemonic_words(words: &str) -> Result<Self, CoreError> {
            let mnemonic = Mnemonic::parse_in_normalized(Language::English, words).map_err(|e| {
                CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("invalid 24-word recovery bundle: {e}"),
                    "Verify all 24 BIP-39 English words and their order",
                )
            })?;
            let entropy_vec = Zeroizing::new(mnemonic.to_entropy());
            if entropy_vec.len() != 32 {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "recovery bundle must have 24 words (256-bit entropy)",
                    "Provide the 24-word unified recovery bundle",
                ));
            }
            let mut entropy = Zeroizing::new([0u8; 32]);
            entropy.copy_from_slice(&entropy_vec);
            Self::from_entropy(&entropy)
        }

        pub fn owner_pk_hex(&self) -> String {
            hex_encode_lower(&self.owner_pk)
        }

        pub fn sign_recover_challenge(
            &self,
            space_id: &str,
            challenge_id: &str,
            challenge_nonce_hex: &str,
            device_id: &str,
            token_sha256_hex: &str,
            revoke_existing: bool,
        ) -> [u8; 64] {
            let msg = build_space_recover_message(
                space_id,
                challenge_id,
                challenge_nonce_hex,
                device_id,
                token_sha256_hex,
                revoke_existing,
            );
            self.signing_key.sign(&msg).to_bytes()
        }
    }

    /// Strict RFC 8032 §5.1.7 canonical Ed25519 signature verification (rejects non-canonical `S >= L`).
    pub fn verify_space_recover_signature(owner_pk: &[u8; 32], msg: &[u8], sig_bytes: &[u8]) -> bool {
        let Ok(vk) = VerifyingKey::from_bytes(owner_pk) else {
            return false;
        };
        let Ok(sig_arr): Result<[u8; 64], _> = sig_bytes.try_into() else {
            return false;
        };
        let sig = Signature::from_bytes(&sig_arr);
        vk.verify_strict(msg, &sig).is_ok()
    }
}

#[cfg(feature = "space-owner")]
pub use owner_crypto::{
    derive_space_owner_pk_from_root_seed, verify_space_recover_signature, SpaceOwnerSigner,
    ED25519_SPACE_OWNER_INFO,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_routing_tokens_and_pair_ids_never_ambiguate_underscores() {
        let sid = InvitedSpaceId::parse("sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718").unwrap();
        let space = SpaceId::Invited(sid.clone());
        let tok = format_device_token(&space, &[0xab; 32]);
        assert_eq!(tok.len(), 105);
        assert_eq!(parse_device_token_space_id(&tok).unwrap(), space);

        let pid = format_pair_id(&space, &[0xcd; 16]);
        assert_eq!(pid.len(), 72);
        assert_eq!(parse_pair_id_space_id(&pid).unwrap(), space);

        let prim_tok = format_device_token(&SpaceId::Primary, &[0x12; 32]);
        assert_eq!(prim_tok.len(), 68);
        assert_eq!(parse_device_token_space_id(&prim_tok).unwrap(), SpaceId::Primary);

        let prim_pid = format_pair_id(&SpaceId::Primary, &[0x34; 16]);
        assert_eq!(prim_pid.len(), 32);
        assert_eq!(parse_pair_id_space_id(&prim_pid).unwrap(), SpaceId::Primary);

        // Reject uppercase, 'i'/'l'/'o'/'u' in Crockford Base32, wrong length, or primary pr_sp_
        assert!(InvitedSpaceId::parse("sp_i8m2x9p4q7r1w3z5-a1b2c3d4e5f60718").is_err());
        assert!(parse_device_token_space_id("mnt_sp_bad_0123").is_err());
        assert!(parse_pair_id_space_id("pr_primary_0123456789abcdef0123456789abcdef").is_err());
    }

    #[test]
    fn space_locator_and_invite_parser_roundtrip_and_reject_expired() {
        let sid = InvitedSpaceId::parse("sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718").unwrap();
        let loc = encode_space_locator("https://note.example.com/", &sid).unwrap();
        assert!(loc.starts_with("mynote-space:v1:"));
        let decoded = decode_space_locator(&loc).unwrap();
        assert_eq!(decoded.u, "https://note.example.com");
        assert_eq!(decoded.space_id, sid);

        let payload_json = serde_json::json!({
            "v": 1,
            "u": "http://127.0.0.1:8787",
            "space_id": "sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718",
            "exp_ms": 1_800_000_000_000u64,
            "max_devices": 12,
            "ops_quota_bytes": 268_435_456u64,
            "clip_quota_bytes": 536_870_912u64,
            "clip_max_items": 500,
            "clip_ttl_ms": 1_209_600_000u64,
            "label": "family-alice"
        });
        let p_b64 = B64U.encode(serde_json::to_vec(&payload_json).unwrap());
        let mac_b64 = B64U.encode([0x55u8; 32]);
        let code = format!("{INVITE_CODE_PREFIX}{p_b64}.{mac_b64}");

        let (_, parsed) = parse_invite_code_client(&code, Some(1_799_000_000_000)).unwrap();
        assert_eq!(parsed.space_id, sid);
        assert_eq!(parsed.label.as_deref(), Some("family-alice"));

        // Expired invite must fail client-side validation
        assert!(parse_invite_code_client(&code, Some(1_800_000_000_000)).is_err());

        // Unsupported v != 1 must fail
        let bad_v = serde_json::json!({
            "v": 2,
            "u": "http://127.0.0.1:8787",
            "space_id": "sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718",
            "exp_ms": 1_800_000_000_000u64,
            "max_devices": 12,
            "ops_quota_bytes": 268_435_456u64,
            "clip_quota_bytes": 536_870_912u64,
            "clip_max_items": 500,
            "clip_ttl_ms": 1_209_600_000u64
        });
        let bad_payload_b64 = B64U.encode(serde_json::to_vec(&bad_v).unwrap());
        let bad_code = format!("{INVITE_CODE_PREFIX}{bad_payload_b64}.{mac_b64}");
        assert!(parse_invite_code_client(&bad_code, Some(1_700_000_000_000)).is_err());
    }

    #[cfg(feature = "space-owner")]
    #[test]
    fn ed25519_space_owner_matches_s_mt_1_vectors_byte_for_byte_and_rejects_malleability() {
        use crate::crypto::RecoveryKeypair;
        use base64::engine::general_purpose::STANDARD as B64_STD;

        let mut seq_entropy = [0u8; 32];
        for (i, b) in seq_entropy.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(7).wrapping_add(3);
        }

        struct ExpectedVec {
            entropy: [u8; 32],
            words: &'static str,
            x25519_pk_hex: &'static str,
            owner_pk_hex: &'static str,
            space_id: &'static str,
            challenge_id: &'static str,
            nonce_hex: &'static str,
            device_id: &'static str,
            token_sha256_hex: &'static str,
            revoke_existing: bool,
            expected_sig_b64: &'static str,
        }

        let cases = [
            ExpectedVec {
                entropy: [0x11; 32],
                words: "baby mass dust captain baby mass dust captain baby mass dust captain baby mass dust captain baby mass dust captain baby mass dust cake",
                x25519_pk_hex: "b09efe1bd97ffa004283e1f3e02d32134df95cd5392a2acda203e313f775fe27",
                owner_pk_hex: "6e422e30c2a23d7a3c43e97722f1e3948f5edb11e6ba207c425e052e59eb7e0e",
                space_id: "sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718",
                challenge_id: "01JDF9CHALLENGE00000000001",
                nonce_hex: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
                device_id: "dev_01jdf8z9x4k7m2n5",
                token_sha256_hex: "f031a1faaf0fdfc11972281498f9e643ce6b6dd69b5aa03e9b01eb97f07c7a82",
                revoke_existing: true,
                expected_sig_b64: "zI45R/wKOzQddefDw0KMzgB4lKsQUfwERCilV4DF7n8kAukf2M718WvIeRuaMyX5mefNMC1SqfngdSdRh4W8BA==",
            },
            ExpectedVec {
                entropy: seq_entropy,
                words: "adapt explain ecology dinner glare old unfair empty expect road off suggest dash dolphin captain version oval census uncover inform arrest trash first nice",
                x25519_pk_hex: "3fa4a1ef3a1469f0d76692856088358c77026cd71b2bee948e5dc99228ee4542",
                owner_pk_hex: "5e4dd723182ed5d426c42f0995146e13aaaaf600409823ab85aba84c60e182d2",
                space_id: "sp_01jdf8z9x4k7m2n5-9f8e7d6c5b4a3210",
                challenge_id: "01JDF9CHALLENGE00000000002",
                nonce_hex: "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
                device_id: "dev_omarchy_workstation_01",
                token_sha256_hex: "d96dcf0f2ea6fc6f83c8374cdc3c08f84455a7995879595ab523c6973e69bed3",
                revoke_existing: false,
                expected_sig_b64: "l5kOmbU1AYOhw9JieY/L3kdBbj7hdWq5mMDIh3O6tLs17QYMIvWEyIjSd0vZrAPfv0tkY7tsfEtic2lABDDNAQ==",
            },
            ExpectedVec {
                entropy: [0x00; 32],
                words: "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art",
                x25519_pk_hex: "5c16e7cf32af9a3513226d3bdbad06f30aabf4b7d2c82040881d13870175db07",
                owner_pk_hex: "75acf2f3c50d21caa6fb553d6147a2445b84ef32f255e7ddeb8f308613184979",
                space_id: "sp_zzzzzzzzzzzzzzzz-0000000000000000",
                challenge_id: "01JDF9CHALLENGE00000000004",
                nonce_hex: "0000000000000000000000000000000000000000000000000000000000000001",
                device_id: "dev_min0",
                token_sha256_hex: "f707dca4aea9f8192a1b8fc3f4dd0bbfd1c9d26325d37cb069b53d612722ab20",
                revoke_existing: false,
                expected_sig_b64: "AeXzsI0w7glDfC2DJ3XIXiunXtPFiMumzL331AkBkIz/FBQPG5mtrLv/oFwdhEXdxZmbaJ+4vdc0vZY7O3ErBw==",
            },
            ExpectedVec {
                entropy: [0xff; 32],
                words: "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo vote",
                x25519_pk_hex: "a0db8839b7e5b14b8d4edb6021f2a775b07e32546c473f173b3d9abbc1824953",
                owner_pk_hex: "48460ab29d700f2207fcc865c30aacb175d027035189d3d793f6c9451fb2232b",
                space_id: "sp_9999999999999999-ffffffffffffffff",
                challenge_id: "01JDF9CHALLENGE00000000005",
                nonce_hex: "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffe",
                device_id: "dev_macos_studio_max_identifier_len_44_chars_ok1",
                token_sha256_hex: "53f31e05b7e003c620ba7eddff00793d01a40f574bc9ec18f55d73fe0fdc5bfd",
                revoke_existing: true,
                expected_sig_b64: "ZOsJQbcrk3S5T7LlgtogtCvdnoil9ALcEBuYKArfay7Y60sjHOqs92gjioqWvAcDGYhhYfUIzFwtYBnjmp9bCA==",
            },
        ];

        for c in &cases {
            let (kp, words) = RecoveryKeypair::from_entropy(&c.entropy).unwrap();
            assert_eq!(words, c.words);
            assert_eq!(hex_encode_lower(&kp.recovery_pk), c.x25519_pk_hex);
            assert_eq!(kp.owner_pk_hex(), c.owner_pk_hex);

            let signer = SpaceOwnerSigner::from_mnemonic_words(c.words).unwrap();
            assert_eq!(signer.owner_pk, kp.owner_pk);
            let sig = signer.sign_recover_challenge(
                c.space_id,
                c.challenge_id,
                c.nonce_hex,
                c.device_id,
                c.token_sha256_hex,
                c.revoke_existing,
            );
            assert_eq!(B64_STD.encode(sig), c.expected_sig_b64);

            let msg = build_space_recover_message(
                c.space_id,
                c.challenge_id,
                c.nonce_hex,
                c.device_id,
                c.token_sha256_hex,
                c.revoke_existing,
            );
            assert!(verify_space_recover_signature(&kp.owner_pk, &msg, &sig));

            // Tampering any field or non-canonical S + L must fail verify_strict
            let wrong_msg = build_space_recover_message(
                c.space_id,
                c.challenge_id,
                c.nonce_hex,
                c.device_id,
                c.token_sha256_hex,
                !c.revoke_existing,
            );
            assert!(!verify_space_recover_signature(&kp.owner_pk, &wrong_msg, &sig));

            // Non-canonical S + L malleability check (RFC 8032 §5.1.7)
            const ORDER_L_LE: [u8; 32] = [
                0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde,
                0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x10,
            ];
            let mut malleable = sig;
            let mut carry = 0u16;
            for i in 0..32 {
                let sum = (malleable[32 + i] as u16) + (ORDER_L_LE[i] as u16) + carry;
                malleable[32 + i] = (sum & 0xff) as u8;
                carry = sum >> 8;
            }
            assert!(!verify_space_recover_signature(&kp.owner_pk, &msg, &malleable));
        }
    }
}
