use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::format::format_snippet;
use mynote_core::ids::{BlockId, KeyId, OpId};
use mynote_core::plugin::PluginResult;
use mynote_core::vault::{
    NewOrRekeyEntropy, Tier2SealedOp, UpdateEntropy, VaultHeaderInitEntropy, VaultSession,
};
use zeroize::{Zeroize, Zeroizing};

use crate::protocol::{
    BlockDto, BlockVersionDto, CreateBlockRequest, LockBlockRequest, PatchBlockRequest,
    PutVaultHeaderRequest, ResolveBlockRequest, Tier2RekeyPayload, VaultHeaderDto,
};
use crate::vault_biometric::BiometricPassKeyRecord;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1)
        .max(1)
}

fn fill_random<const N: usize>() -> Result<[u8; N], CoreError> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("OS CSPRNG error: {e}"),
            "Verify system randomness availability",
        )
    })?;
    Ok(buf)
}

fn new_or_rekey_entropy() -> Result<NewOrRekeyEntropy, CoreError> {
    Ok(NewOrRekeyEntropy {
        block_rand: fill_random::<10>()?,
        op_rand: fill_random::<10>()?,
        key_rand: fill_random::<10>()?,
        bdek: fill_random::<32>()?,
        mnw1_nonce: fill_random::<24>()?,
        mnb1_nonce: fill_random::<24>()?,
    })
}

fn update_entropy() -> Result<UpdateEntropy, CoreError> {
    Ok(UpdateEntropy {
        op_rand: fill_random::<10>()?,
        mnb1_nonce: fill_random::<24>()?,
    })
}

/// A dirty unlocked Tier 2 block captured synchronously on the UI thread during step ① of
/// hide-window / lock-vault before keys are zeroized.
pub struct DirtyTier2Snapshot {
    pub block_id: String,
    pub expected_heads: Vec<String>,
    pub lang: String,
    pub public_hint: Option<String>,
    /// Existing `key_id` + `mnw1` for same-key update (`MNB1` only). When `None`, a fresh BDEK
    /// + `MNW1` is minted (new block or explicit rekey).
    pub existing_key: Option<(String, Vec<u8>)>,
    pub plaintext: Zeroizing<String>,
}

/// Sealed ciphertext commit queued synchronously in step ② and flushed asynchronously in step ④.
///
/// Hard invariant: contains ZERO plaintext; safe to retain in memory while Daemon is offline
/// after VKEK has already been zeroized in step ③.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingSealedCommit {
    pub commit_id: u64,
    pub block_id: String,
    pub request: PatchBlockRequest,
}

/// Outcome of the synchronous four-step hide/lock sequence (steps ② and ③).
#[derive(Debug)]
pub struct AtomicLockOutcome {
    pub new_generation: u64,
    pub sealed_commits: Vec<PendingSealedCommit>,
    pub failed_blocks: Vec<(String, String)>,
}

/// Cached declarative output of a Tier 2 WASM plugin bound to a specific `vault_gen`.
#[derive(Clone, Debug)]
pub struct Tier2PluginViewState {
    pub vault_gen: u64,
    pub plugin_id: String,
    pub result: PluginResult,
    pub fuel_consumed: u64,
    pub final_memory_bytes: usize,
}

/// Client-side Tier 2 Vault coordinator wrapping the shared Sans-I/O `mynote_core::vault::VaultSession`.
///
/// Guarantees:
/// - Never writes hand-rolled envelopes; all F-01 `op_id` pre-binding and `MNB1`/`MNW1`/`MNVH`
///   crypto delegates to `mynote_core::vault::VaultSession`.
/// - All decrypted plaintexts are stored in `Zeroizing<String>` and wiped synchronously on lock.
/// - Any delayed async decrypt or Tier 2 plugin result carrying `vault_gen != self.generation()`
///   is unconditionally dropped (zero post-lock backfill).
/// - Unflushed `PendingSealedCommit` ciphertexts survive temporary Daemon outages after VKEK
///   zeroization and gate silent exit until flushed or explicitly discarded.
pub struct VaultRuntime {
    session: VaultSession,
    vault_header: Option<VaultHeaderDto>,
    recovery_pk: Option<[u8; 32]>,
    decrypted_cache: BTreeMap<String, Zeroizing<String>>,
    plugin_outputs: BTreeMap<String, Tier2PluginViewState>,
    sealed_outbox: VecDeque<PendingSealedCommit>,
    next_commit_id: u64,
}

impl Default for VaultRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl VaultRuntime {
    pub fn new() -> Self {
        Self {
            session: VaultSession::locked(),
            vault_header: None,
            recovery_pk: None,
            decrypted_cache: BTreeMap::new(),
            plugin_outputs: BTreeMap::new(),
            sealed_outbox: VecDeque::new(),
            next_commit_id: 1,
        }
    }

    pub fn is_locked(&self) -> bool {
        self.session.is_locked()
    }

    pub fn generation(&self) -> u64 {
        self.session.generation()
    }

    pub fn vault_header(&self) -> Option<&VaultHeaderDto> {
        self.vault_header.as_ref()
    }

    pub fn has_vault_header(&self) -> bool {
        self.vault_header.is_some()
    }

    pub fn recovery_pk(&self) -> Option<&[u8; 32]> {
        self.recovery_pk.as_ref()
    }

    pub fn update_bootstrap_vault_meta(
        &mut self,
        header: Option<VaultHeaderDto>,
        recovery_pk_b64: Option<&str>,
    ) {
        if let Some(h) = header {
            self.vault_header = Some(h);
        }
        if let Some(b64) = recovery_pk_b64 {
            if let Ok(raw) = B64.decode(b64) {
                if raw.len() == 32 {
                    let mut pk = [0u8; 32];
                    pk.copy_from_slice(&raw);
                    self.recovery_pk = Some(pk);
                }
            }
        }
    }

    pub fn update_vault_header(&mut self, header: VaultHeaderDto) {
        self.vault_header = Some(header);
    }

    /// Initialize a brand-new `VaultHeaderV1` locally via `VaultSession::create_header_bytes`
    /// and return a `PutVaultHeaderRequest` for `PUT /v1/local/vault/header`.
    pub fn build_init_vault_header(
        &self,
        passphrase: &str,
        recovery_pk: &[u8; 32],
    ) -> Result<PutVaultHeaderRequest, CoreError> {
        let (bytes, header_gen) = VaultSession::create_header_bytes(
            passphrase.as_bytes(),
            recovery_pk,
            now_ms(),
            VaultHeaderInitEntropy {
                vkek_rand: fill_random::<10>()?,
                vkek: fill_random::<32>()?,
                kdf_salt: fill_random::<16>()?,
                mnvh_nonce: fill_random::<24>()?,
                mnrs_eph_sk: fill_random::<32>()?,
                mnrs_nonce: fill_random::<24>()?,
            },
        )?;
        Ok(PutVaultHeaderRequest {
            header_gen,
            blob_b64: B64.encode(bytes),
        })
    }

    /// Change Vault passphrase without changing VKEK and return a `PutVaultHeaderRequest`.
    pub fn build_change_passphrase_header(
        &self,
        new_passphrase: &str,
    ) -> Result<PutVaultHeaderRequest, CoreError> {
        let (req, _) = self.build_change_passphrase_header_with_pass_key(new_passphrase)?;
        Ok(req)
    }

    /// Change Vault passphrase without changing VKEK and return `(request, new_pass_key_record)`
    /// for seamless biometric re-enrollment.
    pub fn build_change_passphrase_header_with_pass_key(
        &self,
        new_passphrase: &str,
    ) -> Result<(PutVaultHeaderRequest, BiometricPassKeyRecord), CoreError> {
        let cur_hdr = self.vault_header.as_ref().ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                "VaultHeaderV1 is not initialized",
                "Initialize Vault first",
            )
        })?;
        let cur_bytes = B64.decode(&cur_hdr.blob_b64).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("invalid vault_header blob_b64: {e}"),
                "Re-sync VaultHeaderV1",
            )
        })?;
        let parsed = VaultSession::decode_header_bytes(&cur_bytes)?;
        let mut retired_nonces = Vec::with_capacity(parsed.retired.len());
        for _ in 0..parsed.retired.len() {
            retired_nonces.push(fill_random::<24>()?);
        }
        let (bytes, header_gen, new_pass_key, new_salt) =
            self.session.change_passphrase_bytes_with_pass_key(
                &cur_bytes,
                new_passphrase.as_bytes(),
                fill_random::<16>()?,
                fill_random::<24>()?,
                &retired_nonces,
                now_ms(),
            )?;
        Ok((
            PutVaultHeaderRequest {
                header_gen,
                blob_b64: B64.encode(bytes),
            },
            BiometricPassKeyRecord::new(new_salt, new_pass_key),
        ))
    }

    /// Unlock the session with the Vault passphrase; returns new session generation.
    pub fn unlock_with_passphrase(&mut self, passphrase: &str) -> Result<u64, CoreError> {
        let header_bytes = self.decode_current_header_bytes()?;
        self.session
            .unlock_with_passphrase_bytes(passphrase.as_bytes(), &header_bytes)
    }

    /// Unlock the session with the Vault passphrase and export `(generation, pass_key_record)`
    /// for optional macOS Keychain biometric enrollment.
    pub fn unlock_with_passphrase_and_export_pass_key(
        &mut self,
        passphrase: &str,
    ) -> Result<(u64, BiometricPassKeyRecord), CoreError> {
        let header_bytes = self.decode_current_header_bytes()?;
        let (vault_gen, pass_key, salt) = self
            .session
            .unlock_with_passphrase_and_export_pass_key(passphrase.as_bytes(), &header_bytes)?;
        Ok((vault_gen, BiometricPassKeyRecord::new(salt, pass_key)))
    }

    /// Verify `passphrase` against the current `VaultHeaderV1` and derive a `BiometricPassKeyRecord`
    /// without altering the unlocked session state.
    pub fn derive_verified_pass_key(
        &self,
        passphrase: &str,
    ) -> Result<BiometricPassKeyRecord, CoreError> {
        let header_bytes = self.decode_current_header_bytes()?;
        let (pass_key, salt) = VaultSession::derive_verified_pass_key_for_header_bytes(
            passphrase.as_bytes(),
            &header_bytes,
        )?;
        Ok(BiometricPassKeyRecord::new(salt, pass_key))
    }

    /// Unlock the session using a Keychain-stored `BiometricPassKeyRecord` bound to `kdf_salt`.
    pub fn unlock_with_pass_key(
        &mut self,
        record: &BiometricPassKeyRecord,
    ) -> Result<u64, CoreError> {
        let header_bytes = self.decode_current_header_bytes()?;
        self.session.unlock_with_pass_key_bytes(
            &record.pass_key,
            &record.kdf_salt,
            &header_bytes,
        )
    }

    /// Unlock the session offline using the 24-word unified recovery bundle.
    pub fn unlock_with_recovery_words(&mut self, words: &str) -> Result<u64, CoreError> {
        let header_bytes = self.decode_current_header_bytes()?;
        self.session
            .unlock_with_recovery_bytes(words, &header_bytes)
    }

    fn decode_current_header_bytes(&self) -> Result<Vec<u8>, CoreError> {
        let hdr = self.vault_header.as_ref().ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                "VaultHeaderV1 is not present",
                "Initialize or sync VaultHeaderV1 before unlocking",
            )
        })?;
        B64.decode(&hdr.blob_b64).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("corrupt vault_header base64: {e}"),
                "Re-sync VaultHeaderV1",
            )
        })
    }

    /// Decrypt the display (or first locked) leaf of a Tier 2 `BlockDto` and cache it under the
    /// current generation.
    pub fn decrypt_block_dto(&mut self, block: &BlockDto) -> Result<Zeroizing<String>, CoreError> {
        let ver = select_locked_display_version(block).ok_or_else(|| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("locked block {} missing display MNB1/MNW1 payload", block.id),
                "Refresh block metadata from Daemon",
            )
        })?;
        let text = self.decrypt_version(&block.id, ver)?;
        self.decrypted_cache.insert(block.id.clone(), text.clone());
        Ok(text)
    }

    /// Decrypt any specific `BlockVersionDto` (e.g., for multi-leaf Tier 2 conflict inspection).
    pub fn decrypt_version(
        &self,
        block_id: &str,
        ver: &BlockVersionDto,
    ) -> Result<Zeroizing<String>, CoreError> {
        let key_id_str = ver.key_id.as_deref().ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                "locked leaf missing key_id",
                "Refresh block from Daemon",
            )
        })?;
        let mnb1_b64 = ver.mnb1_b64.as_deref().ok_or_else(|| {
            CoreError::new(
                ErrorCode::IntegrityError,
                "locked leaf missing mnb1_b64",
                "Refresh block from Daemon",
            )
        })?;
        let mnw1_b64 = ver.mnw1_b64.as_deref().ok_or_else(|| {
            CoreError::new(
                ErrorCode::KeyMissing,
                "locked leaf missing mnw1_b64",
                "Sync key table before decrypting",
            )
        })?;
        let mnb1 = B64.decode(mnb1_b64).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("bad mnb1_b64: {e}"),
                "Refresh block",
            )
        })?;
        let mnw1 = B64.decode(mnw1_b64).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("bad mnw1_b64: {e}"),
                "Refresh block",
            )
        })?;
        self.session.decrypt_block(
            BlockId::parse(block_id)?,
            OpId::parse(&ver.op_id)?,
            KeyId::parse(key_id_str)?,
            &mnb1,
            &mnw1,
        )
    }

    /// Decrypt raw Tier 2 blob parts (e.g. `GET /v1/local/trash/:id/tier2-blob` or `blocked-ops`).
    pub fn decrypt_raw_b64(
        &self,
        block_id: &str,
        op_id: &str,
        key_id: &str,
        mnb1_b64: &str,
        mnw1_b64: &str,
    ) -> Result<Zeroizing<String>, CoreError> {
        let mnb1 = B64.decode(mnb1_b64).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("bad mnb1_b64: {e}"),
                "Verify ciphertext payload",
            )
        })?;
        let mnw1 = B64.decode(mnw1_b64).map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("bad mnw1_b64: {e}"),
                "Verify wrapped key payload",
            )
        })?;
        self.session.decrypt_block(
            BlockId::parse(block_id)?,
            OpId::parse(op_id)?,
            KeyId::parse(key_id)?,
            &mnb1,
            &mnw1,
        )
    }

    /// Apply a delayed async decryption result ONLY if `vault_gen == self.generation()` and unlocked.
    /// Returns `false` and immediately zeroizes the plaintext when stale.
    pub fn accept_async_decrypt(
        &mut self,
        vault_gen: u64,
        block_id: &str,
        mut plaintext: Zeroizing<String>,
    ) -> bool {
        if self.is_locked() || vault_gen != self.generation() {
            plaintext.zeroize();
            return false;
        }
        self.decrypted_cache.insert(block_id.to_string(), plaintext);
        true
    }

    /// Apply a delayed async Tier 2 plugin result ONLY if `vault_gen == self.generation()` and unlocked.
    pub fn accept_async_plugin_result(
        &mut self,
        vault_gen: u64,
        block_id: &str,
        plugin_id: String,
        result: PluginResult,
        fuel_consumed: u64,
        final_memory_bytes: usize,
    ) -> bool {
        if self.is_locked() || vault_gen != self.generation() {
            return false;
        }
        self.plugin_outputs.insert(
            block_id.to_string(),
            Tier2PluginViewState {
                vault_gen,
                plugin_id,
                result,
                fuel_consumed,
                final_memory_bytes,
            },
        );
        true
    }

    pub fn cached_plaintext(&self, block_id: &str) -> Option<&str> {
        if self.is_locked() {
            return None;
        }
        self.decrypted_cache.get(block_id).map(|s| s.as_str())
    }

    pub fn plugin_output(&self, block_id: &str) -> Option<&Tier2PluginViewState> {
        if self.is_locked() {
            return None;
        }
        self.plugin_outputs
            .get(block_id)
            .filter(|out| out.vault_gen == self.generation())
    }

    pub fn clear_plugin_output(&mut self, block_id: &str) -> bool {
        self.plugin_outputs.remove(block_id).is_some()
    }

    pub fn decrypted_cache_len(&self) -> usize {
        self.decrypted_cache.len()
    }

    pub fn plugin_output_len(&self) -> usize {
        self.plugin_outputs.len()
    }

    /// In-memory Layer 1 formatting for unlocked Tier 2 blocks: NEVER calls Daemon `/v1/local/format`.
    pub fn format_unlocked_tier2(
        &self,
        content: &str,
        lang: &str,
        action: Option<&str>,
    ) -> Result<String, CoreError> {
        if self.is_locked() {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                "Vault is locked; refusing Tier 2 formatting",
                "Unlock Vault first",
            ));
        }
        format_snippet(content, lang, action)
    }

    // ---------- Complete Tier 2 Ciphertext Write Paths (aligned with docs/gpui-desktop.md) ----------

    /// Create a new Tier 2 block: mints fresh BDEK + `MNW1` + F-01 `MNB1`.
    pub fn seal_new_tier2_block(
        &mut self,
        buffer_id: &str,
        content: &str,
        lang: &str,
        public_hint: Option<String>,
        after_id: Option<String>,
        actor: Option<String>,
    ) -> Result<(CreateBlockRequest, Tier2SealedOp), CoreError> {
        let sealed = self
            .session
            .encrypt_new_block(None, content, now_ms(), new_or_rekey_entropy()?)?;
        let mnw1_b64 = B64.encode(sealed.mnw1.as_ref().ok_or_else(|| {
            CoreError::new(
                ErrorCode::IntegrityError,
                "new Tier 2 block missing MNW1",
                "Internal sealing error",
            )
        })?);
        let req = CreateBlockRequest {
            buffer_id: buffer_id.to_string(),
            lang: lang.to_string(),
            content: None,
            after_id,
            block_id: Some(sealed.block_id.to_string()),
            op_id: Some(sealed.op_id.to_string()),
            key_id: Some(sealed.key_id.to_string()),
            mnb1_b64: Some(B64.encode(&sealed.mnb1)),
            mnw1_b64: Some(mnw1_b64),
            public_hint,
            actor: actor.or_else(|| Some("human".to_string())),
        };
        Ok((req, sealed))
    }

    /// Regular same-key Tier 2 update: unwraps BDEK from existing `mnw1` and submits ONLY
    /// `expected_heads`, `op_id`, `key_id`, `mnb1_b64` (`mnw1_b64: None`).
    pub fn seal_same_key_update(
        &mut self,
        block_id: &str,
        expected_heads: Vec<String>,
        key_id: &str,
        mnw1: &[u8],
        content: &str,
        lang: Option<String>,
        public_hint: Option<String>,
        actor: Option<String>,
    ) -> Result<PatchBlockRequest, CoreError> {
        let sealed = self.session.encrypt_update(
            BlockId::parse(block_id)?,
            KeyId::parse(key_id)?,
            mnw1,
            content,
            now_ms(),
            update_entropy()?,
        )?;
        Ok(PatchBlockRequest {
            expected_heads,
            content: None,
            op_id: Some(sealed.op_id.to_string()),
            key_id: Some(sealed.key_id.to_string()),
            mnb1_b64: Some(B64.encode(&sealed.mnb1)),
            mnw1_b64: None,
            public_hint,
            lang,
            actor: actor.or_else(|| Some("human".to_string())),
        })
    }

    /// Lock an existing Tier 1 block into Tier 2 (`/lock`): mints fresh BDEK + `MNW1` + `MNB1`.
    pub fn seal_lock_tier1_block(
        &mut self,
        block_id: &str,
        expected_heads: Vec<String>,
        content: &str,
        public_hint: Option<String>,
    ) -> Result<LockBlockRequest, CoreError> {
        let sealed = self.session.rekey_block(
            BlockId::parse(block_id)?,
            content,
            now_ms(),
            new_or_rekey_entropy()?,
        )?;
        let mnw1_b64 = B64.encode(sealed.mnw1.as_ref().unwrap());
        Ok(LockBlockRequest {
            expected_heads,
            op_id: sealed.op_id.to_string(),
            key_id: sealed.key_id.to_string(),
            mnb1_b64: B64.encode(&sealed.mnb1),
            mnw1_b64,
            public_hint,
        })
    }

    /// Resolve a multi-leaf Tier 2 fork (`/resolve`): mints fresh BDEK + `MNW1` + `MNB1`.
    pub fn seal_resolve_tier2_fork(
        &mut self,
        block_id: &str,
        expected_heads: Vec<String>,
        merged_content: &str,
    ) -> Result<ResolveBlockRequest, CoreError> {
        let sealed = self.session.rekey_block(
            BlockId::parse(block_id)?,
            merged_content,
            now_ms(),
            new_or_rekey_entropy()?,
        )?;
        let mnw1_b64 = B64.encode(sealed.mnw1.as_ref().unwrap());
        Ok(ResolveBlockRequest {
            expected_heads,
            content: None,
            keep_op_id: None,
            op_id: Some(sealed.op_id.to_string()),
            key_id: Some(sealed.key_id.to_string()),
            mnb1_b64: Some(B64.encode(&sealed.mnb1)),
            mnw1_b64: Some(mnw1_b64),
        })
    }

    /// Fresh-BDEK rekey payload used for trash restore, `/blocked-ops/:op_id/rekey`, and
    /// `purge_history` shred confirmation (`actions/commit`).
    pub fn seal_fresh_rekey_payload(
        &mut self,
        block_id: &str,
        content: &str,
    ) -> Result<Tier2RekeyPayload, CoreError> {
        let sealed = self.session.rekey_block(
            BlockId::parse(block_id)?,
            content,
            now_ms(),
            new_or_rekey_entropy()?,
        )?;
        let mnw1_b64 = B64.encode(sealed.mnw1.as_ref().unwrap());
        Ok(Tier2RekeyPayload {
            op_id: sealed.op_id.to_string(),
            key_id: sealed.key_id.to_string(),
            mnb1_b64: B64.encode(&sealed.mnb1),
            mnw1_b64: Some(mnw1_b64),
        })
    }

    // ---------- Four-Step Synchronous Hide/Lock Atomic Sequence ----------

    /// Execute steps ② and ③ of the four-step hide-window / lock-vault atomic sequence
    /// synchronously on the UI thread (step ① IME commit/cancel happens immediately before this call;
    /// step ④ async Daemon submission happens right after this call returns):
    ///
    /// - Step ②: While VKEK is still live, seal every dirty Tier 2 snapshot into `MNB1`
    ///   (plus `MNW1` when rekeying) and enqueue into `sealed_outbox`. Encryption failure on a
    ///   block rejects that block's mutation (preserving previous valid state) without blocking step ③.
    /// - Step ③: Unconditionally zeroize VKEK, increment `generation`, zeroize & clear all
    ///   decrypted plaintexts and Tier 2 plugin views.
    pub fn atomic_seal_and_lock(
        &mut self,
        mut dirty_snapshots: Vec<DirtyTier2Snapshot>,
    ) -> AtomicLockOutcome {
        let mut newly_sealed = Vec::new();
        let mut failed_blocks = Vec::new();

        if !self.is_locked() {
            for snap in dirty_snapshots.drain(..) {
                let seal_res = match &snap.existing_key {
                    Some((kid, mnw1)) => self.seal_same_key_update(
                        &snap.block_id,
                        snap.expected_heads.clone(),
                        kid,
                        mnw1,
                        snap.plaintext.as_str(),
                        Some(snap.lang.clone()),
                        snap.public_hint.clone(),
                        Some("human".to_string()),
                    ),
                    None => self
                        .seal_fresh_rekey_payload(&snap.block_id, snap.plaintext.as_str())
                        .map(|rekey| PatchBlockRequest {
                            expected_heads: snap.expected_heads.clone(),
                            content: None,
                            op_id: Some(rekey.op_id),
                            key_id: Some(rekey.key_id),
                            mnb1_b64: Some(rekey.mnb1_b64),
                            mnw1_b64: rekey.mnw1_b64,
                            public_hint: snap.public_hint.clone(),
                            lang: Some(snap.lang.clone()),
                            actor: Some("human".to_string()),
                        }),
                };
                // Drop plaintext snapshot immediately after sealing attempt.
                drop(snap.plaintext);

                match seal_res {
                    Ok(request) => {
                        let commit = PendingSealedCommit {
                            commit_id: self.next_commit_id,
                            block_id: snap.block_id,
                            request,
                        };
                        self.next_commit_id += 1;
                        self.sealed_outbox.push_back(commit.clone());
                        newly_sealed.push(commit);
                    }
                    Err(err) => {
                        failed_blocks.push((snap.block_id, err.message().to_string()));
                    }
                }
            }
        } else {
            for snap in dirty_snapshots.drain(..) {
                failed_blocks.push((
                    snap.block_id,
                    "Vault is locked; refused to seal draft".to_string(),
                ));
            }
        }

        // Step ③: Unconditional VKEK zeroize + generation bump + plaintext/plugin scrub.
        let new_generation = self.lock_and_scrub_plaintext();

        AtomicLockOutcome {
            new_generation,
            sealed_commits: newly_sealed,
            failed_blocks,
        }
    }

    /// Zeroize VKEK, increment `generation`, and wipe all in-memory decrypted plaintexts & plugin views.
    pub fn lock_and_scrub_plaintext(&mut self) -> u64 {
        let new_gen = self.session.lock_and_zeroize();
        for (_, mut pt) in std::mem::take(&mut self.decrypted_cache) {
            pt.zeroize();
        }
        self.plugin_outputs.clear();
        new_gen
    }

    pub fn pending_sealed_commits(&self) -> &VecDeque<PendingSealedCommit> {
        &self.sealed_outbox
    }

    pub fn has_pending_sealed_commits(&self) -> bool {
        !self.sealed_outbox.is_empty()
    }

    pub fn ack_sealed_commit(&mut self, commit_id: u64) -> bool {
        if let Some(pos) = self
            .sealed_outbox
            .iter()
            .position(|c| c.commit_id == commit_id)
        {
            self.sealed_outbox.remove(pos);
            true
        } else {
            false
        }
    }

    pub fn discard_all_pending_sealed_commits(&mut self) {
        self.sealed_outbox.clear();
    }

    /// Audit helper: check whether a canary string appears anywhere inside reachable runtime state
    /// (decrypted cache, plugin outputs, sealed outbox, vault header).
    pub fn contains_canary_in_reachable_state(&self, canary: &str) -> bool {
        if self.decrypted_cache.values().any(|v| v.contains(canary)) {
            return true;
        }
        if self.plugin_outputs.values().any(|v| {
            serde_json::to_string(&v.result)
                .map(|s| s.contains(canary))
                .unwrap_or(false)
        }) {
            return true;
        }
        if self.sealed_outbox.iter().any(|c| {
            serde_json::to_string(&c.request)
                .map(|s| s.contains(canary))
                .unwrap_or(false)
        }) {
            return true;
        }
        if let Some(hdr) = &self.vault_header {
            if hdr.blob_b64.contains(canary) {
                return true;
            }
        }
        false
    }
}

impl Drop for VaultRuntime {
    fn drop(&mut self) {
        let _ = self.lock_and_scrub_plaintext();
    }
}

/// Extract the primary locked `BlockVersionDto` for display / same-key editing.
pub fn select_locked_display_version(block: &BlockDto) -> Option<&BlockVersionDto> {
    if let Some(disp) = block.display_op_id.as_deref() {
        if let Some(v) = block
            .versions
            .iter()
            .find(|v| v.op_id == disp && v.is_locked && v.mnb1_b64.is_some())
        {
            return Some(v);
        }
    }
    block
        .versions
        .iter()
        .find(|v| v.is_display && v.is_locked && v.mnb1_b64.is_some())
        .or_else(|| {
            block
                .versions
                .iter()
                .find(|v| v.is_locked && v.mnb1_b64.is_some())
        })
}

/// Extract `(key_id, decoded_mnw1_bytes)` from the current display version of a locked block.
pub fn extract_existing_key_material(block: &BlockDto) -> Option<(String, Vec<u8>)> {
    let ver = select_locked_display_version(block)?;
    let key_id = ver.key_id.as_ref()?.clone();
    let mnw1_b64 = ver.mnw1_b64.as_ref()?;
    let mnw1 = B64.decode(mnw1_b64).ok()?;
    Some((key_id, mnw1))
}
