//! Tier 2 Vault key management (`VaultHeaderV1`, `MNW1` double-wrapping, passphrase & 24-word recovery)
//! and local high-risk credential pattern detection (`#15 [M2-1]`, `#16 [M2-2]`).
//!

use crate::crypto::{
    decrypt_mnb1, decrypt_mnvh, decrypt_mnw1, derive_passphrase_key, encrypt_mnb1, encrypt_mnvh,
    encrypt_mnw1, peek_envelope_kid, seal_mnrs, KdfParamsV1, RecoveryKeypair, RetiredVkekV1, VaultHeaderV1,
    MAGIC_MNW1, MNRS_KIND_VKEK,
};
use crate::error::{CoreError, ErrorCode};
use crate::ids::{BlockId, KeyId, MonotonicUlidGen, OpId, Ulid, VkekKid};
use zeroize::{Zeroize, Zeroizing};

/// Default trash/shred grace period: 7 days.
pub const T_GRACE_DEFAULT_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Server-enforced minimum grace period: 24 hours.
pub const T_GRACE_MIN_MS: i64 = 24 * 60 * 60 * 1000;
/// Rolling 24-hour shred batch threshold before entering `pending_confirm`.
pub const SHRED_BATCH_LIMIT_24H: usize = 20;
/// Snapshot/backup & retired VKEK retention period: 30 days.
pub const T_SNAP_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Unlocked in-memory Tier 2 Vault key material (NEVER persisted; deterministically zeroized on lock/drop).
pub struct UnlockedVaultKeys {
    pub active_kid: VkekKid,
    pub active_vkek: Zeroizing<[u8; 32]>,
    pub retired: Vec<(VkekKid, Zeroizing<[u8; 32]>)>,
}

impl UnlockedVaultKeys {
    /// Look up active or retired VKEK by `VkekKid`.
    pub fn find_vkek(&self, kid: VkekKid) -> Option<&[u8; 32]> {
        if kid == self.active_kid {
            return Some(&self.active_vkek);
        }
        self.retired.iter().find(|(k, _)| *k == kid).map(|(_, v)| &**v)
    }

    /// Wrap a 32-byte Tier 2 BDEK with the active VKEK into an `MNW1` envelope.
    pub fn wrap_bdek(
        &self,
        key_id: KeyId,
        block_id: BlockId,
        bdek: &[u8; 32],
        nonce: [u8; 24],
    ) -> Result<Vec<u8>, CoreError> {
        encrypt_mnw1(self.active_kid, &self.active_vkek, key_id, block_id, bdek, nonce)
    }

    /// Unwrap a Tier 2 `MNW1` envelope using the matching active or retired VKEK.
    pub fn unwrap_bdek(
        &self,
        key_id: KeyId,
        block_id: BlockId,
        mnw1: &[u8],
    ) -> Result<Zeroizing<[u8; 32]>, CoreError> {
        let kid_bytes = peek_envelope_kid(MAGIC_MNW1, mnw1)?;
        let vkek_kid = VkekKid::from_bytes(kid_bytes);
        let vkek = self.find_vkek(vkek_kid).ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                format!("unknown VKEK generation {vkek_kid} in MNW1 envelope"),
                "Sync the latest VaultHeaderV1 or recover with your 24-word recovery bundle",
            )
        })?;
        decrypt_mnw1(vkek_kid, vkek, key_id, block_id, mnw1)
    }

    /// Deterministically overwrite all held VKEK bytes in memory.
    pub fn zeroize_all(&mut self) {
        self.active_vkek.zeroize();
        for (_, k) in &mut self.retired {
            k.zeroize();
        }
        self.retired.clear();
    }
}

impl Drop for UnlockedVaultKeys {
    fn drop(&mut self) {
        self.zeroize_all();
    }
}

/// Caller-supplied CSPRNG material for initializing a new `VaultHeaderV1` (Sans-I/O, `ARCH-02`).
/// All secret key fields are deterministically zeroized on drop.
pub struct VaultHeaderInitEntropy {
    pub vkek_rand: [u8; 10],
    pub vkek: [u8; 32],
    pub kdf_salt: [u8; 16],
    pub mnvh_nonce: [u8; 24],
    pub mnrs_eph_sk: [u8; 32],
    pub mnrs_nonce: [u8; 24],
}

impl Drop for VaultHeaderInitEntropy {
    fn drop(&mut self) {
        self.vkek_rand.zeroize();
        self.vkek.zeroize();
        self.mnrs_eph_sk.zeroize();
    }
}

/// Caller-supplied CSPRNG material for minting a new Tier 2 block or rekeying an existing block.
/// The newly minted `bdek` is deterministically zeroized on drop.
pub struct NewOrRekeyEntropy {
    pub block_rand: [u8; 10],
    pub op_rand: [u8; 10],
    pub key_rand: [u8; 10],
    pub bdek: [u8; 32],
    pub mnw1_nonce: [u8; 24],
    pub mnb1_nonce: [u8; 24],
}

impl Drop for NewOrRekeyEntropy {
    fn drop(&mut self) {
        self.bdek.zeroize();
    }
}

/// Caller-supplied CSPRNG material for updating an existing Tier 2 block under the same `key_id`.
pub struct UpdateEntropy {
    pub op_rand: [u8; 10],
    pub mnb1_nonce: [u8; 24],
}

/// Result of sealing a Tier 2 block payload with F-01 pre-bound `op_id` AAD.
/// Daemon reuses `op_id` and `key_id` verbatim when wrapping outer `MNS1` / `MNR1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tier2SealedOp {
    pub op_id: OpId,
    pub block_id: BlockId,
    pub key_id: KeyId,
    pub mnb1: Vec<u8>,
    pub mnw1: Option<Vec<u8>>,
}

/// Shared Sans-I/O Tier 2 Vault session state machine (`mynote-wasm` & `mynote-desktop`).
///
/// Hard invariants:
/// - Holds `UnlockedVaultKeys` strictly in memory and deterministically zeroizes them on lock/drop.
/// - Mints monotonic `op_id` via `MonotonicUlidGen` BEFORE encrypting `MNB1` so `MNB1` AAD binds
///   the exact `op_id` that Daemon reuses verbatim for outer `MNS1` (F-01).
/// - Monotonically increments `generation` on every unlock and lock transition so stale async
///   decryption or Tier 2 plugin results can never backfill UI state after a lock.
/// - Zero I/O / wall-clock / OS-RNG calls inside `mynote-core` (`ARCH-02`): callers inject `now_ms`
///   and random slices explicitly.
pub struct VaultSession {
    keys: Option<UnlockedVaultKeys>,
    ulid_gen: MonotonicUlidGen,
    generation: u64,
}

impl Default for VaultSession {
    fn default() -> Self {
        Self::locked()
    }
}

impl VaultSession {
    /// Construct a locked session starting at generation 0.
    pub fn locked() -> Self {
        Self {
            keys: None,
            ulid_gen: MonotonicUlidGen::new(),
            generation: 0,
        }
    }

    /// Parse a MessagePack-encoded `VaultHeaderV1`.
    pub fn decode_header_bytes(vault_header_bytes: &[u8]) -> Result<VaultHeaderV1, CoreError> {
        rmp_serde::from_slice(vault_header_bytes).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("corrupt VaultHeaderV1: {e}"),
                "Sync the latest VaultHeaderV1 from the server",
            )
        })
    }

    /// Create an unlocked session from passphrase + MessagePack `VaultHeaderV1` bytes.
    pub fn from_passphrase_header_bytes(
        passphrase: &[u8],
        vault_header_bytes: &[u8],
    ) -> Result<Self, CoreError> {
        let mut sess = Self::locked();
        sess.unlock_with_passphrase_bytes(passphrase, vault_header_bytes)?;
        Ok(sess)
    }

    /// Create an unlocked session from 24-word recovery mnemonic + MessagePack `VaultHeaderV1` bytes.
    pub fn from_recovery_words_header_bytes(
        recovery_words: &str,
        vault_header_bytes: &[u8],
    ) -> Result<Self, CoreError> {
        let mut sess = Self::locked();
        sess.unlock_with_recovery_bytes(recovery_words, vault_header_bytes)?;
        Ok(sess)
    }

    /// Unlock (or re-unlock) this session using the Vault passphrase; increments `generation` on success.
    pub fn unlock_with_passphrase_bytes(
        &mut self,
        passphrase: &[u8],
        vault_header_bytes: &[u8],
    ) -> Result<u64, CoreError> {
        let (gen, _, _) = self.unlock_with_passphrase_and_export_pass_key(passphrase, vault_header_bytes)?;
        Ok(gen)
    }

    /// Unlock this session using the Vault passphrase and return `(generation, pass_key, kdf_salt)`
    /// for biometric Keychain enrollment without storing the raw passphrase.
    #[allow(clippy::type_complexity)]
    pub fn unlock_with_passphrase_and_export_pass_key(
        &mut self,
        passphrase: &[u8],
        vault_header_bytes: &[u8],
    ) -> Result<(u64, Zeroizing<[u8; 32]>, [u8; 16]), CoreError> {
        let header = Self::decode_header_bytes(vault_header_bytes)?;
        if header.v != 1 {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                format!("unsupported VaultHeaderV1 version {}", header.v),
                "Upgrade mynote to read this Vault header",
            ));
        }
        let pass_key = derive_passphrase_key(passphrase, &header.kdf)?;
        let keys = unlock_vault_with_pass_key(&pass_key, &header)?;
        if let Some(mut old) = self.keys.replace(keys) {
            old.zeroize_all();
        }
        self.generation = self.generation.saturating_add(1);
        Ok((self.generation, pass_key, header.kdf.salt))
    }

    /// Verify `passphrase` against `VaultHeaderV1` and return `(pass_key, kdf_salt)` without
    /// altering session state.
    pub fn derive_verified_pass_key_for_header_bytes(
        passphrase: &[u8],
        vault_header_bytes: &[u8],
    ) -> Result<(Zeroizing<[u8; 32]>, [u8; 16]), CoreError> {
        let header = Self::decode_header_bytes(vault_header_bytes)?;
        if header.v != 1 {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                format!("unsupported VaultHeaderV1 version {}", header.v),
                "Upgrade mynote to read this Vault header",
            ));
        }
        let pass_key = derive_passphrase_key(passphrase, &header.kdf)?;
        let mut keys = unlock_vault_with_pass_key(&pass_key, &header)?;
        keys.zeroize_all();
        Ok((pass_key, header.kdf.salt))
    }

    /// Unlock (or re-unlock) this session using a previously derived `pass_key` bound to
    /// `expected_kdf_salt`; increments `generation` on success.
    pub fn unlock_with_pass_key_bytes(
        &mut self,
        pass_key: &[u8; 32],
        expected_kdf_salt: &[u8; 16],
        vault_header_bytes: &[u8],
    ) -> Result<u64, CoreError> {
        let header = Self::decode_header_bytes(vault_header_bytes)?;
        if header.v != 1 {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                format!("unsupported VaultHeaderV1 version {}", header.v),
                "Upgrade mynote to read this Vault header",
            ));
        }
        if header.kdf.salt != *expected_kdf_salt {
            return Err(CoreError::new(
                ErrorCode::AuthRequired,
                "Vault KDF salt changed since biometric enrollment",
                "Unlock with your current Vault passphrase and re-enable Touch ID",
            ));
        }
        let keys = unlock_vault_with_pass_key(pass_key, &header)?;
        if let Some(mut old) = self.keys.replace(keys) {
            old.zeroize_all();
        }
        self.generation = self.generation.saturating_add(1);
        Ok(self.generation)
    }

    /// Unlock (or re-unlock) this session using the 24-word unified recovery bundle; increments `generation` on success.
    pub fn unlock_with_recovery_bytes(
        &mut self,
        recovery_words: &str,
        vault_header_bytes: &[u8],
    ) -> Result<u64, CoreError> {
        let header = Self::decode_header_bytes(vault_header_bytes)?;
        let kp = RecoveryKeypair::from_mnemonic_words(recovery_words)?;
        let keys = unseal_vault_with_recovery(&kp, &header)?;
        if let Some(mut old) = self.keys.replace(keys) {
            old.zeroize_all();
        }
        self.generation = self.generation.saturating_add(1);
        Ok(self.generation)
    }

    pub fn is_locked(&self) -> bool {
        self.keys.is_none()
    }

    /// Current monotonically increasing session generation.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Active VKEK generation ID when unlocked.
    pub fn active_vkek_kid(&self) -> Option<VkekKid> {
        self.keys.as_ref().map(|k| k.active_kid)
    }

    fn require_keys(&self) -> Result<&UnlockedVaultKeys, CoreError> {
        self.keys.as_ref().ok_or_else(|| {
            CoreError::new(
                ErrorCode::BlockLocked,
                "Vault session is locked or zeroized",
                "Unlock the Vault with your passphrase before accessing Tier 2 blocks",
            )
        })
    }

    /// Deterministically zeroize all held VKEK material and increment `generation` so any
    /// in-flight async decryption or plugin results from previous generations are invalidated.
    pub fn lock_and_zeroize(&mut self) -> u64 {
        if let Some(mut k) = self.keys.take() {
            k.zeroize_all();
        }
        self.generation = self.generation.saturating_add(1);
        self.generation
    }

    /// Initialize a new MessagePack-encoded `VaultHeaderV1` and return `(header_bytes, gen)`.
    pub fn create_header_bytes(
        passphrase: &[u8],
        recovery_pk: &[u8; 32],
        now_ms: u64,
        entropy: VaultHeaderInitEntropy,
    ) -> Result<(Vec<u8>, i64), CoreError> {
        let ts = now_ms.max(1);
        let vkek_kid = VkekKid::from_ulid(Ulid::from_parts(ts, entropy.vkek_rand));
        let header = create_vault_header(
            passphrase,
            recovery_pk,
            vkek_kid,
            &entropy.vkek,
            entropy.kdf_salt,
            entropy.mnvh_nonce,
            entropy.mnrs_eph_sk,
            entropy.mnrs_nonce,
            ts as i64,
        )?;
        let gen = header.updated_at_ms;
        let bytes = rmp_serde::to_vec_named(&header).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed encoding VaultHeaderV1: {e}"),
                "Internal serialization error",
            )
        })?;
        Ok((bytes, gen))
    }

    /// Change Vault passphrase without changing VKEK; returns `(updated_header_bytes, gen)`.
    pub fn change_passphrase_bytes(
        &self,
        current_header_bytes: &[u8],
        new_passphrase: &[u8],
        new_salt: [u8; 16],
        active_nonce: [u8; 24],
        retired_nonces: &[[u8; 24]],
        now_ms: u64,
    ) -> Result<(Vec<u8>, i64), CoreError> {
        let (bytes, gen, _, _) = self.change_passphrase_bytes_with_pass_key(
            current_header_bytes,
            new_passphrase,
            new_salt,
            active_nonce,
            retired_nonces,
            now_ms,
        )?;
        Ok((bytes, gen))
    }

    /// Change Vault passphrase without changing VKEK and return
    /// `(updated_header_bytes, gen, new_pass_key, new_salt)` for seamless biometric re-keying.
    #[allow(clippy::type_complexity)]
    pub fn change_passphrase_bytes_with_pass_key(
        &self,
        current_header_bytes: &[u8],
        new_passphrase: &[u8],
        new_salt: [u8; 16],
        active_nonce: [u8; 24],
        retired_nonces: &[[u8; 24]],
        now_ms: u64,
    ) -> Result<(Vec<u8>, i64, Zeroizing<[u8; 32]>, [u8; 16]), CoreError> {
        let keys = self.require_keys()?;
        let cur = Self::decode_header_bytes(current_header_bytes)?;
        let (updated, new_pass_key) = change_vault_passphrase_with_pass_key(
            &cur,
            keys,
            new_passphrase,
            new_salt,
            active_nonce,
            retired_nonces,
            now_ms.max(1) as i64,
        )?;
        let gen = updated.updated_at_ms;
        let bytes = rmp_serde::to_vec_named(&updated).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed encoding updated VaultHeaderV1: {e}"),
                "Internal serialization error",
            )
        })?;
        Ok((bytes, gen, new_pass_key, new_salt))
    }

    /// Encrypt a brand-new Tier 2 block (minting fresh `block_id` if `None`, fresh `op_id`,
    /// fresh `key_id`, fresh `BDEK`, `MNW1`, and F-01 AAD-bound `MNB1`).
    pub fn encrypt_new_block(
        &mut self,
        existing_block_id: Option<BlockId>,
        content: &str,
        now_ms: u64,
        entropy: NewOrRekeyEntropy,
    ) -> Result<Tier2SealedOp, CoreError> {
        let ts = now_ms.max(1);
        let block_id =
            existing_block_id.unwrap_or_else(|| BlockId::from_ulid(Ulid::from_parts(ts, entropy.block_rand)));
        self.seal_with_fresh_bdek(block_id, content, ts, entropy)
    }

    /// Mint a fresh `BDEK` + `MNW1` + F-01 AAD-bound `MNB1` for an existing `block_id`
    /// (used for `/lock`, multi-leaf `/resolve`, trash restore, `/blocked-ops/:op_id/rekey`,
    /// and `purge_history` shred confirmation).
    pub fn rekey_block(
        &mut self,
        block_id: BlockId,
        content: &str,
        now_ms: u64,
        entropy: NewOrRekeyEntropy,
    ) -> Result<Tier2SealedOp, CoreError> {
        self.seal_with_fresh_bdek(block_id, content, now_ms.max(1), entropy)
    }

    fn seal_with_fresh_bdek(
        &mut self,
        block_id: BlockId,
        content: &str,
        ts: u64,
        entropy: NewOrRekeyEntropy,
    ) -> Result<Tier2SealedOp, CoreError> {
        // Validate unlocked before advancing monotonic ULID state so failed calls leave state clean.
        let _ = self.require_keys()?;
        let key_id = KeyId::from_ulid(Ulid::from_parts(ts, entropy.key_rand));
        let op_id = OpId::from_ulid(self.ulid_gen.next(ts, entropy.op_rand));
        let mnw1 = {
            let keys = self.require_keys()?;
            keys.wrap_bdek(key_id, block_id, &entropy.bdek, entropy.mnw1_nonce)?
        };
        let mnb1 = encrypt_mnb1(
            block_id.as_bytes(),
            op_id,
            key_id,
            &entropy.bdek,
            content,
            entropy.mnb1_nonce,
        )?;
        Ok(Tier2SealedOp {
            op_id,
            block_id,
            key_id,
            mnb1,
            mnw1: Some(mnw1),
        })
    }

    /// Encrypt a same-key update to an existing Tier 2 block: unwraps `BDEK` from `mnw1`,
    /// mints monotonic `op_id`, and returns `MNB1` with `mnw1: None`.
    pub fn encrypt_update(
        &mut self,
        block_id: BlockId,
        key_id: KeyId,
        mnw1: &[u8],
        content: &str,
        now_ms: u64,
        entropy: UpdateEntropy,
    ) -> Result<Tier2SealedOp, CoreError> {
        let bdek = {
            let keys = self.require_keys()?;
            keys.unwrap_bdek(key_id, block_id, mnw1)?
        };
        let op_id = OpId::from_ulid(self.ulid_gen.next(now_ms.max(1), entropy.op_rand));
        let mnb1 = encrypt_mnb1(
            block_id.as_bytes(),
            op_id,
            key_id,
            &bdek,
            content,
            entropy.mnb1_nonce,
        )?;
        Ok(Tier2SealedOp {
            op_id,
            block_id,
            key_id,
            mnb1,
            mnw1: None,
        })
    }

    /// Unwrap `MNW1` using active/retired VKEK and decrypt `MNB1` with F-01 AAD verification.
    pub fn decrypt_block(
        &self,
        block_id: BlockId,
        op_id: OpId,
        key_id: KeyId,
        mnb1: &[u8],
        mnw1: &[u8],
    ) -> Result<Zeroizing<String>, CoreError> {
        let keys = self.require_keys()?;
        let bdek = keys.unwrap_bdek(key_id, block_id, mnw1)?;
        let content = decrypt_mnb1(block_id.as_bytes(), op_id, key_id, &bdek, mnb1)?;
        Ok(Zeroizing::new(content))
    }
}

impl Drop for VaultSession {
    fn drop(&mut self) {
        self.lock_and_zeroize();
    }
}

/// Initialize a new `VaultHeaderV1` wrapping `vkek` with both:
/// 1. Passphrase-derived Argon2id `(32768, 2, 1)` key (`MNVH`), and
/// 2. Device-stored X25519 `recovery_pk` (`MNRS`, NO second 24-word bundle!).
#[allow(clippy::too_many_arguments)]
pub fn create_vault_header(
    passphrase: &[u8],
    recovery_pk: &[u8; 32],
    vkek_kid: VkekKid,
    vkek: &[u8; 32],
    kdf_salt: [u8; 16],
    mnvh_nonce: [u8; 24],
    mnrs_eph_sk: [u8; 32],
    mnrs_nonce: [u8; 24],
    updated_at_ms: i64,
) -> Result<VaultHeaderV1, CoreError> {
    if passphrase.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "Vault passphrase cannot be empty",
            "Provide a non-empty passphrase",
        ));
    }
    let kdf = KdfParamsV1::argon2id_default(kdf_salt);
    let pass_key = derive_passphrase_key(passphrase, &kdf)?;
    let wrapped_vkek = encrypt_mnvh(vkek_kid, &pass_key, &kdf, vkek, mnvh_nonce)?;
    let sealed_vkek = seal_mnrs(
        recovery_pk,
        MNRS_KIND_VKEK,
        vkek_kid.as_bytes(),
        vkek,
        mnrs_eph_sk,
        mnrs_nonce,
    )?;
    Ok(VaultHeaderV1 {
        v: 1,
        vkek_kid,
        kdf,
        wrapped_vkek,
        sealed_vkek,
        retired: Vec::new(),
        updated_at_ms,
    })
}

/// Unlock `VaultHeaderV1` using a pre-derived 32-byte `pass_key`.
pub fn unlock_vault_with_pass_key(
    pass_key: &[u8; 32],
    header: &VaultHeaderV1,
) -> Result<UnlockedVaultKeys, CoreError> {
    if header.v != 1 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!("unsupported VaultHeaderV1 version {}", header.v),
            "Upgrade mynote to read this Vault header",
        ));
    }
    let active_vkek =
        decrypt_mnvh(header.vkek_kid, pass_key, &header.kdf, &header.wrapped_vkek).map_err(|_| {
            CoreError::new(
                ErrorCode::AuthRequired,
                "incorrect Vault passphrase or corrupted VaultHeaderV1",
                "Verify your Vault passphrase, or recover with your 24-word unified recovery bundle",
            )
        })?;
    let mut retired = Vec::with_capacity(header.retired.len());
    for r in &header.retired {
        let rk = decrypt_mnvh(r.vkek_kid, pass_key, &header.kdf, &r.wrapped_vkek).map_err(|_| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed to decrypt retired VKEK {}", r.vkek_kid),
                "Vault header retired entry may be corrupted",
            )
        })?;
        retired.push((r.vkek_kid, rk));
    }
    Ok(UnlockedVaultKeys {
        active_kid: header.vkek_kid,
        active_vkek,
        retired,
    })
}

/// Unlock `VaultHeaderV1` using the Vault passphrase (Argon2id parameters read from header).
pub fn unlock_vault_with_passphrase(
    passphrase: &[u8],
    header: &VaultHeaderV1,
) -> Result<UnlockedVaultKeys, CoreError> {
    if header.v != 1 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!("unsupported VaultHeaderV1 version {}", header.v),
            "Upgrade mynote to read this Vault header",
        ));
    }
    let pass_key = derive_passphrase_key(passphrase, &header.kdf)?;
    unlock_vault_with_pass_key(&pass_key, header)
}

/// Unseal `VaultHeaderV1` offline using the 24-word unified recovery bundle (`RecoveryKeypair`).
pub fn unseal_vault_with_recovery(
    kp: &RecoveryKeypair,
    header: &VaultHeaderV1,
) -> Result<UnlockedVaultKeys, CoreError> {
    if header.v != 1 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!("unsupported VaultHeaderV1 version {}", header.v),
            "Upgrade mynote to read this Vault header",
        ));
    }
    let (kid_bytes, active_vkek) = kp.unseal_mnrs(MNRS_KIND_VKEK, &header.sealed_vkek)?;
    let unsealed_kid = VkekKid::from_bytes(kid_bytes);
    if unsealed_kid != header.vkek_kid {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            "VaultHeaderV1 sealed_vkek kid does not match header vkek_kid",
            "VaultHeaderV1 is tampered or inconsistent",
        ));
    }
    let mut retired = Vec::with_capacity(header.retired.len());
    for r in &header.retired {
        let (rk_bytes, rk_secret) = kp.unseal_mnrs(MNRS_KIND_VKEK, &r.sealed_vkek)?;
        if VkekKid::from_bytes(rk_bytes) != r.vkek_kid {
            return Err(CoreError::new(
                ErrorCode::IntegrityError,
                "retired VKEK kid mismatch",
                "VaultHeaderV1 retired entry is inconsistent",
            ));
        }
        retired.push((r.vkek_kid, rk_secret));
    }
    Ok(UnlockedVaultKeys {
        active_kid: header.vkek_kid,
        active_vkek,
        retired,
    })
}

/// Change Vault passphrase without changing VKEK or touching `block_keys`.
/// Generates fresh Argon2id salt, re-wraps active + retired VKEKs, and monotonically bumps `updated_at_ms`.
#[allow(clippy::too_many_arguments)]
pub fn change_vault_passphrase(
    header: &VaultHeaderV1,
    keys: &UnlockedVaultKeys,
    new_passphrase: &[u8],
    new_salt: [u8; 16],
    active_nonce: [u8; 24],
    retired_nonces: &[[u8; 24]],
    now_ms: i64,
) -> Result<VaultHeaderV1, CoreError> {
    let (updated, _) = change_vault_passphrase_with_pass_key(
        header,
        keys,
        new_passphrase,
        new_salt,
        active_nonce,
        retired_nonces,
        now_ms,
    )?;
    Ok(updated)
}

#[allow(clippy::too_many_arguments)]
fn change_vault_passphrase_with_pass_key(
    header: &VaultHeaderV1,
    keys: &UnlockedVaultKeys,
    new_passphrase: &[u8],
    new_salt: [u8; 16],
    active_nonce: [u8; 24],
    retired_nonces: &[[u8; 24]],
    now_ms: i64,
) -> Result<(VaultHeaderV1, Zeroizing<[u8; 32]>), CoreError> {
    if header.v != 1 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!("unsupported VaultHeaderV1 version {}", header.v),
            "Upgrade mynote to read this Vault header",
        ));
    }
    if keys.active_kid != header.vkek_kid {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!(
                "unlocked active_kid {} does not match VaultHeaderV1 vkek_kid {}",
                keys.active_kid, header.vkek_kid
            ),
            "Re-unlock against the latest VaultHeaderV1 before changing passphrase",
        ));
    }
    if new_passphrase.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "new Vault passphrase cannot be empty",
            "Provide a non-empty passphrase",
        ));
    }
    if retired_nonces.len() < header.retired.len() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "insufficient nonces for retired VKEK entries",
            "Provide one 24-byte nonce per retired VKEK",
        ));
    }
    let kdf = KdfParamsV1::argon2id_default(new_salt);
    let pass_key = derive_passphrase_key(new_passphrase, &kdf)?;
    let wrapped_vkek = encrypt_mnvh(keys.active_kid, &pass_key, &kdf, &keys.active_vkek, active_nonce)?;
    let mut new_retired = Vec::with_capacity(header.retired.len());
    for (idx, r) in header.retired.iter().enumerate() {
        let rk = keys.find_vkek(r.vkek_kid).ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                format!("missing retired VKEK {}", r.vkek_kid),
                "Unlock all retired VKEK generations before changing passphrase",
            )
        })?;
        let wrapped = encrypt_mnvh(r.vkek_kid, &pass_key, &kdf, rk, retired_nonces[idx])?;
        new_retired.push(RetiredVkekV1 {
            vkek_kid: r.vkek_kid,
            wrapped_vkek: wrapped,
            sealed_vkek: r.sealed_vkek.clone(),
            retired_at_ms: r.retired_at_ms,
        });
    }
    Ok((
        VaultHeaderV1 {
            v: 1,
            vkek_kid: header.vkek_kid,
            kdf,
            wrapped_vkek,
            sealed_vkek: header.sealed_vkek.clone(),
            retired: new_retired,
            updated_at_ms: now_ms.max(header.updated_at_ms.saturating_add(1)),
        },
        pass_key,
    ))
}

/// Rotate VKEK to a new generation, retiring the previous VKEK and pruning retired entries older than `T_SNAP_MS`.
#[allow(clippy::too_many_arguments)]
pub fn rotate_vault_vkek(
    header: &VaultHeaderV1,
    old_keys: &UnlockedVaultKeys,
    passphrase: &[u8],
    recovery_pk: &[u8; 32],
    new_vkek_kid: VkekKid,
    new_vkek: &[u8; 32],
    new_salt: [u8; 16],
    active_nonce: [u8; 24],
    old_active_nonce: [u8; 24],
    retired_nonces: &[[u8; 24]],
    mnrs_eph_sk: [u8; 32],
    mnrs_nonce: [u8; 24],
    now_ms: i64,
) -> Result<VaultHeaderV1, CoreError> {
    if header.v != 1 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!("unsupported VaultHeaderV1 version {}", header.v),
            "Upgrade mynote to read this Vault header",
        ));
    }
    if old_keys.active_kid != header.vkek_kid {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!(
                "unlocked active_kid {} does not match VaultHeaderV1 vkek_kid {}",
                old_keys.active_kid, header.vkek_kid
            ),
            "Re-unlock against the latest VaultHeaderV1 before rotating VKEK",
        ));
    }
    if passphrase.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "Vault passphrase cannot be empty",
            "Provide a non-empty passphrase",
        ));
    }
    let cutoff = now_ms.saturating_sub(T_SNAP_MS);
    let surviving_retired: Vec<&RetiredVkekV1> = header
        .retired
        .iter()
        .filter(|r| r.retired_at_ms >= cutoff)
        .collect();
    if retired_nonces.len() < surviving_retired.len() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "insufficient nonces for surviving retired VKEK entries",
            "Provide one 24-byte nonce per non-expired retired VKEK",
        ));
    }

    let kdf = KdfParamsV1::argon2id_default(new_salt);
    let pass_key = derive_passphrase_key(passphrase, &kdf)?;
    let wrapped_vkek = encrypt_mnvh(new_vkek_kid, &pass_key, &kdf, new_vkek, active_nonce)?;
    let sealed_vkek = seal_mnrs(
        recovery_pk,
        MNRS_KIND_VKEK,
        new_vkek_kid.as_bytes(),
        new_vkek,
        mnrs_eph_sk,
        mnrs_nonce,
    )?;

    let mut retired = Vec::with_capacity(1 + surviving_retired.len());
    let prev_wrapped = encrypt_mnvh(
        old_keys.active_kid,
        &pass_key,
        &kdf,
        &old_keys.active_vkek,
        old_active_nonce,
    )?;
    retired.push(RetiredVkekV1 {
        vkek_kid: old_keys.active_kid,
        wrapped_vkek: prev_wrapped,
        sealed_vkek: header.sealed_vkek.clone(),
        retired_at_ms: now_ms,
    });

    for (r, nonce) in surviving_retired.iter().zip(retired_nonces.iter()) {
        let rk = old_keys.find_vkek(r.vkek_kid).ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                format!("missing retired VKEK {}", r.vkek_kid),
                "Unlock all non-expired retired VKEK generations before rotating VKEK",
            )
        })?;
        let wrapped = encrypt_mnvh(r.vkek_kid, &pass_key, &kdf, rk, *nonce)?;
        retired.push(RetiredVkekV1 {
            vkek_kid: r.vkek_kid,
            wrapped_vkek: wrapped,
            sealed_vkek: r.sealed_vkek.clone(),
            retired_at_ms: r.retired_at_ms,
        });
    }

    Ok(VaultHeaderV1 {
        v: 1,
        vkek_kid: new_vkek_kid,
        kdf,
        wrapped_vkek,
        sealed_vkek,
        retired,
        updated_at_ms: now_ms.max(header.updated_at_ms.saturating_add(1)),
    })
}

/// Fast, zero-regex credential pattern scanner for paste-time lock nudge (`docs/threat-model.md`,
/// `docs/interface-contracts.md`).
///
/// Detects:
/// - PEM private keys (`pem_private_key`)
/// - AWS access keys `AKIA...` / `ASIA...` (`aws_access_key`)
/// - GitHub PATs `ghp_...` / `github_pat_...` / `gho_...` / `ghs_...` (`github_token`)
/// - Slack tokens `xox[baprs]-...` (`slack_token`)
/// - API keys `sk-...` (`api_key`)
/// - High-entropy JWT tokens `eyJ....eyJ....<sig>` (`jwt_token`)
pub fn detect_secret_pattern(text: &str) -> Option<&'static str> {
    // 1. PEM Private Key block
    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") {
        return Some("pem_private_key");
    }

    let bytes = text.as_bytes();
    let is_token_char = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.';
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && !is_token_char(bytes[i]) {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && is_token_char(bytes[i]) {
            i += 1;
        }
        if start == i {
            break;
        }
        let tok = text[start..i].trim_matches('.');
        if tok.is_empty() {
            continue;
        }
        if let Some(kind) = classify_secret_token(tok) {
            return Some(kind);
        }
    }
    None
}

fn classify_secret_token(tok: &str) -> Option<&'static str> {
    let b = tok.as_bytes();

    // AWS Access Key ID: AKIA / ASIA + 16 uppercase alphanumeric chars
    if b.len() == 20
        && (tok.starts_with("AKIA") || tok.starts_with("ASIA"))
        && b[4..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return Some("aws_access_key");
    }

    // GitHub tokens
    if let Some(rest) = tok.strip_prefix("github_pat_") {
        if rest.len() >= 20 && rest.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return Some("github_token");
        }
    }
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        if let Some(rest) = tok.strip_prefix(prefix) {
            if rest.len() >= 20 && rest.bytes().all(|c| c.is_ascii_alphanumeric()) {
                return Some("github_token");
            }
        }
    }

    // Slack tokens: xox[baprs]-...
    if b.len() >= 15
        && tok.starts_with("xox")
        && matches!(b[3], b'b' | b'a' | b'p' | b'r' | b's')
        && b[4] == b'-'
        && b[5..].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
    {
        return Some("slack_token");
    }

    // OpenAI / Anthropic / Stripe style sk-... keys
    if let Some(rest) = tok.strip_prefix("sk-") {
        if rest.len() >= 20
            && rest
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        {
            return Some("api_key");
        }
    }

    // JWT (3 base64url segments: eyJ... . eyJ... . <sig>=16+)
    if tok.starts_with("eyJ") {
        let mut parts = tok.split('.');
        if let (Some(h), Some(p), Some(s), None) = (parts.next(), parts.next(), parts.next(), parts.next()) {
            let is_b64u = |seg: &str| {
                seg.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            };
            if h.len() >= 10
                && p.len() >= 10
                && p.starts_with("eyJ")
                && s.len() >= 16
                && is_b64u(h)
                && is_b64u(p)
                && is_b64u(s)
            {
                return Some("jwt_token");
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::MonotonicUlidGen;

    #[test]
    fn passphrase_and_24_word_recovery_independently_unseal_same_vkek_and_passwd_bumps_gen() {
        let mut g = MonotonicUlidGen::new();
        let entropy = [0x33u8; 32];
        let (kp, words) = RecoveryKeypair::from_entropy(&entropy).unwrap();
        let vkek_kid = VkekKid::from_ulid(g.next(1_795_521_600_000, [1; 10]));
        let vkek = [0xABu8; 32];
        let bdek = [0xCDu8; 32];
        let key_id = KeyId::from_ulid(g.next(1_795_521_600_001, [2; 10]));
        let block_id = BlockId::from_ulid(g.next(1_795_521_600_002, [3; 10]));

        let hdr1 = create_vault_header(
            b"strong-vault-passphrase-2026",
            &kp.recovery_pk,
            vkek_kid,
            &vkek,
            [7u8; 16],
            [8u8; 24],
            [9u8; 32],
            [10u8; 24],
            1_795_521_600_000,
        )
        .unwrap();

        // 1. Passphrase unlocks exact VKEK; wrong passphrase fails with AuthRequired
        let unlocked_pw = unlock_vault_with_passphrase(b"strong-vault-passphrase-2026", &hdr1).unwrap();
        assert_eq!(*unlocked_pw.active_vkek, vkek);
        let wrong_err = unlock_vault_with_passphrase(b"wrong-passphrase", &hdr1)
            .err()
            .unwrap();
        assert_eq!(wrong_err.code(), ErrorCode::AuthRequired);

        // 2. 24-word unified recovery independently unseals the exact same VKEK
        let kp2 = RecoveryKeypair::from_mnemonic_words(&words).unwrap();
        let unlocked_rec = unseal_vault_with_recovery(&kp2, &hdr1).unwrap();
        assert_eq!(*unlocked_rec.active_vkek, vkek);
        assert_eq!(unlocked_rec.active_kid, vkek_kid);

        // 3. Wrap & unwrap MNW1 BDEK
        let mnw1 = unlocked_pw
            .wrap_bdek(key_id, block_id, &bdek, [11u8; 24])
            .unwrap();
        assert_eq!(*unlocked_rec.unwrap_bdek(key_id, block_id, &mnw1).unwrap(), bdek);

        // 4. Changing passphrase bumps updated_at_ms (gen) while keeping VKEK and MNW1 intact!
        let hdr2 = change_vault_passphrase(
            &hdr1,
            &unlocked_pw,
            b"brand-new-passphrase-2027",
            [12u8; 16],
            [13u8; 24],
            &[],
            1_795_521_600_000, // even same timestamp bumps monotonically
        )
        .unwrap();
        assert!(hdr2.updated_at_ms > hdr1.updated_at_ms);
        assert_eq!(hdr2.vkek_kid, hdr1.vkek_kid);
        assert!(unlock_vault_with_passphrase(b"strong-vault-passphrase-2026", &hdr2).is_err());
        let unlocked_new = unlock_vault_with_passphrase(b"brand-new-passphrase-2027", &hdr2).unwrap();
        assert_eq!(*unlocked_new.active_vkek, vkek);
        assert_eq!(*unlocked_new.unwrap_bdek(key_id, block_id, &mnw1).unwrap(), bdek);

        // 24-word recovery still unseals hdr2 identically
        let unlocked_rec2 = unseal_vault_with_recovery(&kp2, &hdr2).unwrap();
        assert_eq!(*unlocked_rec2.active_vkek, vkek);
    }

    #[test]
    fn secret_pattern_detector_identifies_high_risk_credentials_without_false_positives() {
        assert_eq!(
            detect_secret_pattern("export AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE"),
            Some("aws_access_key")
        );
        assert_eq!(
            detect_secret_pattern("token: ghp_1234567890abcdefghijklmnopQRSTUV"),
            Some("github_token")
        );
        assert_eq!(
            detect_secret_pattern("github_pat_11ABCDEFGH0123456789_abcdefghij0123456789"),
            Some("github_token")
        );
        assert_eq!(
            detect_secret_pattern("OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnop"),
            Some("api_key")
        );
        assert_eq!(
            detect_secret_pattern("SLACK=xoxb-123456789012-123456789012-abcdefABCDEF"),
            Some("slack_token")
        );
        assert_eq!(
            detect_secret_pattern(
                "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----"
            ),
            Some("pem_private_key")
        );
        assert_eq!(
            detect_secret_pattern("Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"),
            Some("jwt_token")
        );
        // Trailing sentence punctuation must not defeat secret detection
        assert_eq!(
            detect_secret_pattern("Leaked key AKIAIOSFODNN7EXAMPLE."),
            Some("aws_access_key")
        );
        // Normal developer text must not trigger false positives
        assert_eq!(detect_secret_pattern("SELECT * FROM users WHERE id = 42;"), None);
        assert_eq!(
            detect_secret_pattern("{\"hello\": \"world\", \"sk\": \"short\"}"),
            None
        );
    }

    #[test]
    fn h3_argon2_bounds_and_h4_vkek_rotation_retains_retired_and_checks_active_kid() {
        let mut g = MonotonicUlidGen::new();
        let (kp, _) = RecoveryKeypair::from_entropy(&[0x44u8; 32]).unwrap();
        let kid1 = VkekKid::from_ulid(g.next(1_795_521_600_000, [1; 10]));
        let kid2 = VkekKid::from_ulid(g.next(1_795_521_600_100, [2; 10]));
        let kid3 = VkekKid::from_ulid(g.next(1_795_521_600_200, [3; 10]));
        let vkek1 = [0x11u8; 32];
        let vkek2 = [0x22u8; 32];
        let vkek3 = [0x33u8; 32];

        let mut hdr1 = create_vault_header(
            b"pass-1",
            &kp.recovery_pk,
            kid1,
            &vkek1,
            [1; 16],
            [2; 24],
            [3; 32],
            [4; 24],
            1_795_521_600_000,
        )
        .unwrap();

        // H3: Out-of-bounds Argon2id m_kib / t / p MUST fail closed with IntegrityError!
        let mut bad_hdr = hdr1.clone();
        bad_hdr.kdf.m_kib = 1024 * 1024; // 1 GiB OOM DoS attempt
        assert_eq!(
            unlock_vault_with_passphrase(b"pass-1", &bad_hdr)
                .err()
                .unwrap()
                .code(),
            ErrorCode::IntegrityError
        );
        bad_hdr.kdf.m_kib = 512; // too weak
        assert_eq!(
            unlock_vault_with_passphrase(b"pass-1", &bad_hdr)
                .err()
                .unwrap()
                .code(),
            ErrorCode::IntegrityError
        );
        bad_hdr = hdr1.clone();
        bad_hdr.kdf.t = 99;
        assert_eq!(
            unlock_vault_with_passphrase(b"pass-1", &bad_hdr)
                .err()
                .unwrap()
                .code(),
            ErrorCode::IntegrityError
        );
        bad_hdr = hdr1.clone();
        bad_hdr.kdf.p = 0;
        assert_eq!(
            unlock_vault_with_passphrase(b"pass-1", &bad_hdr)
                .err()
                .unwrap()
                .code(),
            ErrorCode::IntegrityError
        );

        // H4: Rotating VKEK twice retains BOTH kid1 and kid2 in retired and all 3 decrypt!
        let u1 = unlock_vault_with_passphrase(b"pass-1", &hdr1).unwrap();
        let hdr2 = rotate_vault_vkek(
            &hdr1,
            &u1,
            b"pass-1",
            &kp.recovery_pk,
            kid2,
            &vkek2,
            [5; 16],
            [6; 24],
            [9; 24],
            &[],
            [7; 32],
            [8; 24],
            1_795_521_600_100,
        )
        .unwrap();
        assert_eq!(hdr2.retired.len(), 1);
        assert_eq!(hdr2.retired[0].vkek_kid, kid1);

        let u2 = unlock_vault_with_passphrase(b"pass-1", &hdr2).unwrap();
        let hdr3 = rotate_vault_vkek(
            &hdr2,
            &u2,
            b"pass-1",
            &kp.recovery_pk,
            kid3,
            &vkek3,
            [10; 16],
            [11; 24],
            [14; 24],
            &[[15; 24]],
            [12; 32],
            [13; 24],
            1_795_521_600_200,
        )
        .unwrap();
        assert_eq!(hdr3.retired.len(), 2);
        let u3 = unlock_vault_with_passphrase(b"pass-1", &hdr3).unwrap();
        assert_eq!(*u3.active_vkek, vkek3);
        assert!(u3.retired.iter().any(|(k, v)| *k == kid1 && **v == vkek1));
        assert!(u3.retired.iter().any(|(k, v)| *k == kid2 && **v == vkek2));

        // H4: change_vault_passphrase MUST reject mismatched active_kid (u1 against hdr3)
        let mismatch = change_vault_passphrase(
            &hdr3,
            &u1,
            b"new-pass",
            [20; 16],
            [21; 24],
            &[[22; 24], [23; 24]],
            1_795_521_600_300,
        );
        assert_eq!(mismatch.err().unwrap().code(), ErrorCode::IntegrityError);

        // Passing valid u3 succeeds and re-wraps all retired VKEKs under new passphrase
        let hdr4 = change_vault_passphrase(
            &hdr3,
            &u3,
            b"new-pass",
            [20; 16],
            [21; 24],
            &[[22; 24], [23; 24]],
            1_795_521_600_300,
        )
        .unwrap();
        let u4 = unlock_vault_with_passphrase(b"new-pass", &hdr4).unwrap();
        assert!(u4.retired.iter().any(|(k, v)| *k == kid1 && **v == vkek1));
        assert!(u4.retired.iter().any(|(k, v)| *k == kid2 && **v == vkek2));
        hdr1.updated_at_ms = 0; // silence unused mut if needed
    }

    #[test]
    fn vault_session_f01_aad_monotonic_op_id_generations_and_zeroize() {
        let (kp, words) = RecoveryKeypair::from_entropy(&[0x61u8; 32]).unwrap();
        let (hdr1, gen1) = VaultSession::create_header_bytes(
            b"core-session-pass",
            &kp.recovery_pk,
            1_795_522_000_000,
            VaultHeaderInitEntropy {
                vkek_rand: [1; 10],
                vkek: [0xA1; 32],
                kdf_salt: [2; 16],
                mnvh_nonce: [3; 24],
                mnrs_eph_sk: [4; 32],
                mnrs_nonce: [5; 24],
            },
        )
        .unwrap();
        assert_eq!(gen1, 1_795_522_000_000);

        let mut sess = VaultSession::locked();
        assert!(sess.is_locked());
        assert_eq!(sess.generation(), 0);
        assert_eq!(
            sess.encrypt_new_block(
                None,
                "blocked-while-locked",
                1_795_522_000_001,
                NewOrRekeyEntropy {
                    block_rand: [1; 10],
                    op_rand: [2; 10],
                    key_rand: [3; 10],
                    bdek: [0x10; 32],
                    mnw1_nonce: [4; 24],
                    mnb1_nonce: [5; 24],
                },
            )
            .unwrap_err()
            .code(),
            ErrorCode::BlockLocked
        );

        let g_unlock = sess
            .unlock_with_passphrase_bytes(b"core-session-pass", &hdr1)
            .unwrap();
        assert_eq!(g_unlock, 1);
        assert!(!sess.is_locked());

        // Same timestamp two consecutive ops MUST produce strictly increasing OpId (MonotonicUlidGen).
        let op1 = sess
            .encrypt_new_block(
                None,
                "FIRST_SECRET",
                1_795_522_000_100,
                NewOrRekeyEntropy {
                    block_rand: [10; 10],
                    op_rand: [11; 10],
                    key_rand: [12; 10],
                    bdek: [0x22; 32],
                    mnw1_nonce: [13; 24],
                    mnb1_nonce: [14; 24],
                },
            )
            .unwrap();
        let mnw1 = op1.mnw1.as_ref().expect("new block mints MNW1");
        let op2 = sess
            .encrypt_update(
                op1.block_id,
                op1.key_id,
                mnw1,
                "SECOND_SECRET",
                1_795_522_000_100, // exact same ms!
                UpdateEntropy {
                    op_rand: [11; 10],
                    mnb1_nonce: [15; 24],
                },
            )
            .unwrap();
        assert!(op2.op_id > op1.op_id, "MonotonicUlidGen must advance op_id");
        assert!(op2.mnw1.is_none());

        // F-01 AAD pre-binding: decrypting op2's mnb1 with op1's op_id MUST fail with IntegrityError.
        assert_eq!(
            sess.decrypt_block(op2.block_id, op1.op_id, op2.key_id, &op2.mnb1, mnw1)
                .unwrap_err()
                .code(),
            ErrorCode::IntegrityError
        );
        assert_eq!(
            sess.decrypt_block(op2.block_id, op2.op_id, op2.key_id, &op2.mnb1, mnw1)
                .unwrap()
                .as_str(),
            "SECOND_SECRET"
        );

        // Rekey mints fresh key_id + MNW1 and still decrypts cleanly.
        let op3 = sess
            .rekey_block(
                op1.block_id,
                "REKEYED_SECRET",
                1_795_522_000_200,
                NewOrRekeyEntropy {
                    block_rand: [0; 10],
                    op_rand: [21; 10],
                    key_rand: [22; 10],
                    bdek: [0x33; 32],
                    mnw1_nonce: [23; 24],
                    mnb1_nonce: [24; 24],
                },
            )
            .unwrap();
        assert_ne!(op3.key_id, op1.key_id);
        let mnw3 = op3.mnw1.as_ref().expect("rekey mints fresh MNW1");

        // Change passphrase and verify recovery + new passphrase sessions both decrypt op3.
        let (hdr2, gen2) = sess
            .change_passphrase_bytes(
                &hdr1,
                b"core-session-pass-v2",
                [30; 16],
                [31; 24],
                &[],
                1_795_522_000_300,
            )
            .unwrap();
        assert!(gen2 > gen1);

        let rec_sess = VaultSession::from_recovery_words_header_bytes(&words, &hdr2).unwrap();
        assert_eq!(
            rec_sess
                .decrypt_block(op3.block_id, op3.op_id, op3.key_id, &op3.mnb1, mnw3)
                .unwrap()
                .as_str(),
            "REKEYED_SECRET"
        );

        // lock_and_zeroize increments generation and rejects all crypto immediately.
        let g_lock = sess.lock_and_zeroize();
        assert_eq!(g_lock, 2);
        assert!(sess.is_locked());
        assert_eq!(
            sess.decrypt_block(op3.block_id, op3.op_id, op3.key_id, &op3.mnb1, mnw3)
                .unwrap_err()
                .code(),
            ErrorCode::BlockLocked
        );
    }

    #[test]
    fn pass_key_unlock_export_salt_binding_and_rotation_rekey() {
        let (kp, _) = RecoveryKeypair::from_entropy(&[0x71u8; 32]).unwrap();
        let mut g = MonotonicUlidGen::new();
        let kid1 = VkekKid::from_ulid(g.next(1_795_522_100_000, [1; 10]));
        let kid2 = VkekKid::from_ulid(g.next(1_795_522_100_100, [2; 10]));

        let hdr_v1 = create_vault_header(
            b"pass-bio-v1",
            &kp.recovery_pk,
            kid1,
            &[0xA1; 32],
            [0x11; 16],
            [0x12; 24],
            [0x13; 32],
            [0x14; 24],
            1_795_522_100_000,
        )
        .unwrap();
        let u1 = unlock_vault_with_passphrase(b"pass-bio-v1", &hdr_v1).unwrap();
        let hdr_v2 = rotate_vault_vkek(
            &hdr_v1,
            &u1,
            b"pass-bio-v1",
            &kp.recovery_pk,
            kid2,
            &[0xB2; 32],
            [0x21; 16],
            [0x22; 24],
            [0x23; 24],
            &[],
            [0x24; 32],
            [0x25; 24],
            1_795_522_100_100,
        )
        .unwrap();
        let hdr_bytes = rmp_serde::to_vec_named(&hdr_v2).unwrap();

        // Wrong passphrase cannot derive a verified pass_key.
        assert_eq!(
            VaultSession::derive_verified_pass_key_for_header_bytes(b"wrong-pass", &hdr_bytes)
                .err()
                .unwrap()
                .code(),
            ErrorCode::AuthRequired
        );

        let mut sess = VaultSession::locked();
        let (gen_pw, pass_key, salt) = sess
            .unlock_with_passphrase_and_export_pass_key(b"pass-bio-v1", &hdr_bytes)
            .unwrap();
        assert_eq!(gen_pw, 1);
        assert_eq!(salt, [0x21; 16]);

        let (verified_pk, verified_salt) =
            VaultSession::derive_verified_pass_key_for_header_bytes(b"pass-bio-v1", &hdr_bytes).unwrap();
        assert_eq!(*verified_pk, *pass_key);
        assert_eq!(verified_salt, salt);

        // Encrypt blocks under active & retired VKEK, then lock.
        let op_active = sess
            .encrypt_new_block(
                None,
                "active-secret",
                1_795_522_100_200,
                NewOrRekeyEntropy {
                    block_rand: [1; 10],
                    op_rand: [2; 10],
                    key_rand: [3; 10],
                    bdek: [0xC1; 32],
                    mnw1_nonce: [4; 24],
                    mnb1_nonce: [5; 24],
                },
            )
            .unwrap();
        let retired_key_id = KeyId::from_ulid(g.next(1_795_522_100_250, [6; 10]));
        let retired_block_id = BlockId::from_ulid(g.next(1_795_522_100_251, [7; 10]));
        let retired_op_id = OpId::from_ulid(g.next(1_795_522_100_252, [8; 10]));
        let retired_bdek = [0xD2; 32];
        let retired_mnw1 = crate::crypto::encrypt_mnw1(
            kid1,
            &[0xA1; 32],
            retired_key_id,
            retired_block_id,
            &retired_bdek,
            [9; 24],
        )
        .unwrap();
        let retired_mnb1 = crate::crypto::encrypt_mnb1(
            retired_block_id.as_bytes(),
            retired_op_id,
            retired_key_id,
            &retired_bdek,
            "retired-secret",
            [10; 24],
        )
        .unwrap();

        assert_eq!(sess.lock_and_zeroize(), 2);

        // Wrong pass_key fails with AuthRequired.
        let bad_key = [0xFFu8; 32];
        assert_eq!(
            sess.unlock_with_pass_key_bytes(&bad_key, &salt, &hdr_bytes)
                .unwrap_err()
                .code(),
            ErrorCode::AuthRequired
        );
        assert!(sess.is_locked());

        // Valid pass_key + salt unlocks and decrypts both active and retired VKEK blocks.
        let gen_bio = sess
            .unlock_with_pass_key_bytes(&pass_key, &salt, &hdr_bytes)
            .unwrap();
        assert_eq!(gen_bio, 3);
        assert_eq!(
            sess.decrypt_block(
                op_active.block_id,
                op_active.op_id,
                op_active.key_id,
                &op_active.mnb1,
                op_active.mnw1.as_ref().unwrap(),
            )
            .unwrap()
            .as_str(),
            "active-secret"
        );
        assert_eq!(
            sess.decrypt_block(
                retired_block_id,
                retired_op_id,
                retired_key_id,
                &retired_mnb1,
                &retired_mnw1,
            )
            .unwrap()
            .as_str(),
            "retired-secret"
        );

        // Changing passphrase changes kdf.salt; old (pass_key, salt) fails with AuthRequired,
        // and new (new_pass_key, new_salt) succeeds.
        let (hdr_v3_bytes, _, new_pass_key, new_salt) = sess
            .change_passphrase_bytes_with_pass_key(
                &hdr_bytes,
                b"pass-bio-v2",
                [0x99; 16],
                [0x98; 24],
                &[[0x97; 24]],
                1_795_522_100_300,
            )
            .unwrap();
        assert_ne!(new_salt, salt);
        assert_eq!(sess.lock_and_zeroize(), 4);

        assert_eq!(
            sess.unlock_with_pass_key_bytes(&pass_key, &salt, &hdr_v3_bytes)
                .unwrap_err()
                .code(),
            ErrorCode::AuthRequired
        );
        let gen_new = sess
            .unlock_with_pass_key_bytes(&new_pass_key, &new_salt, &hdr_v3_bytes)
            .unwrap();
        assert_eq!(gen_new, 5);
    }
}
