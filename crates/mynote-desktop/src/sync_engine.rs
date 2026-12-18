use std::collections::BTreeMap;

use zeroize::{Zeroize, Zeroizing};

use crate::protocol::{
    BlockDto, BlockVersionDto, BootstrapResponse, BufferDto, LocalWsFrame, SyncStatusDto,
    VaultHeaderDto,
};
use crate::vault_runtime::{DirtyTier2Snapshot, extract_existing_key_material};

/// Monotonically increasing connection generation to discard stale responses across reconnects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnectionGen(pub u64);

/// Conflict state when a concurrent edit or remote deletion collides with local unsaved edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictState {
    /// Single remote leaf moved ahead of `expected_heads`. User can confirm overwriting
    /// on top of `remote_heads`, or discard local draft.
    SingleLeafStale {
        remote_heads: Vec<String>,
        remote_content: String,
    },
    /// Multi-leaf causal fork (`has_conflict == true` or `head_op_ids.len() > 1`).
    /// MUST be resolved explicitly via `/v1/local/blocks/:id/resolve`; auto-picking a leaf is forbidden.
    MultiLeafFork {
        remote_heads: Vec<String>,
        versions: Vec<BlockVersionDto>,
    },
    /// Remote deleted the block while local edits were unsaved; allow saving draft as a new block.
    RemoteDeleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InFlightSave {
    pub request_id: u64,
    pub sent_edit_seq: u64,
    pub sent_text: String,
    pub expected_heads: Vec<String>,
    /// Set when a WS `blocks_changed` frame arrives ahead of the HTTP response and appears
    /// to reflect our own in-flight write, preventing false conflict classification.
    pub ws_observed_before_http: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveDispatch {
    pub generation: ConnectionGen,
    pub request_id: u64,
    pub block_id: String,
    pub sent_edit_seq: u64,
    pub content: String,
    pub expected_heads: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncEffect {
    /// Clean block updated in-place from WS delta; if an `EditorState` is resident,
    /// replace its text and reset its undo stack.
    UpdateCleanEditor { block_id: String, content: String },
    /// Locked block updated remotely while Vault is unlocked; caller must decrypt and sync UI.
    LockedBlockUpdated { block_id: String },
    /// Vault header updated remotely over WS.
    VaultHeaderUpdated { header: VaultHeaderDto },
    /// Conflict surfaced for a block; show side-by-side comparison and pause auto-save.
    ConflictDetected { block_id: String },
    /// Timeout or unknown outcome requires re-reading the block snapshot before retrying.
    FetchBlockSnapshot { block_id: String },
    /// Reconnected to Daemon; perform one full snapshot reconciliation before resuming saves.
    RefreshActiveBuffer { buffer_id: String },
    /// Block is ready to dispatch a follow-up save (e.g. B typed while A was in-flight).
    ReadyToSave { block_id: String },
    /// Client upgrade required (`426 CLIENT_UPGRADE_REQUIRED`), device revoked (`401 DEVICE_REVOKED`),
    /// or daemon-emitted WS alert (`CLIP_SECRET_BLOCKED`, `CLOCK_SKEW`, etc.).
    AlertBanner {
        code: String,
        message: String,
        details: Option<serde_json::Value>,
    },
}

/// Client upgrade gate state synchronized from `/v1/local/bootstrap`, WS `sync_status`,
/// WS `CLIENT_UPGRADE_REQUIRED` alerts, and HTTP 426 responses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpgradeGateState {
    pub upgrade_required: bool,
    pub min_client_version: Option<String>,
    pub latest_client_version: Option<String>,
    pub update_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitGuard {
    Clean,
    PendingInFlight { count: usize },
    PendingSealedCommits { count: usize },
    UnsavedDrafts { block_ids: Vec<String> },
}

static NEXT_DRAFT_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[inline]
fn next_draft_rev() -> u64 {
    NEXT_DRAFT_REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Per-block concurrency & save state aligned with `docs/gpui-desktop.md` and `web/src/app.ts`.
#[derive(Debug, Clone)]
pub struct BlockSyncEntry {
    pub confirmed: BlockDto,
    pub draft_text: String,
    pub draft_rev: u64,
    pub local_edit_seq: u64,
    pub confirmed_edit_seq: u64,
    pub in_flight: Option<InFlightSave>,
    pub conflict: Option<ConflictState>,
    pub unknown_outcome: bool,
    pub pending_ws_verify: bool,
}

impl BlockSyncEntry {
    pub fn from_dto(dto: BlockDto) -> Self {
        let text = dto.content.clone().unwrap_or_default();
        let conflict = if dto.has_conflict || dto.head_op_ids.len() > 1 {
            Some(ConflictState::MultiLeafFork {
                remote_heads: dto.head_op_ids.clone(),
                versions: dto.versions.clone(),
            })
        } else {
            None
        };
        Self {
            confirmed: dto,
            draft_text: text,
            draft_rev: next_draft_rev(),
            local_edit_seq: 0,
            confirmed_edit_seq: 0,
            in_flight: None,
            conflict,
            unknown_outcome: false,
            pending_ws_verify: false,
        }
    }

    #[inline]
    pub(crate) fn bump_draft_rev(&mut self) {
        self.draft_rev = next_draft_rev();
    }

    pub fn is_dirty(&self) -> bool {
        self.local_edit_seq > self.confirmed_edit_seq
    }

    pub fn is_locked(&self) -> bool {
        self.confirmed.is_locked
    }

    pub fn can_auto_save(&self) -> bool {
        !self.is_locked()
            && self.is_dirty()
            && self.in_flight.is_none()
            && self.conflict.is_none()
            && !self.unknown_outcome
    }

    pub fn can_auto_save_with_vault(&self, vault_unlocked: bool) -> bool {
        (!self.is_locked() || vault_unlocked)
            && self.is_dirty()
            && self.in_flight.is_none()
            && self.conflict.is_none()
            && !self.unknown_outcome
    }
}

/// Sans-I/O workbench sync and concurrent-save state machine for Stage B/C.
pub struct SyncEngine {
    generation: ConnectionGen,
    daemon_connected: bool,
    vault_unlocked: bool,
    active_buffer_id: Option<String>,
    active_buffer_req_seq: u64,
    next_request_id: u64,
    buffers: Vec<BufferDto>,
    blocks: BTreeMap<String, BlockSyncEntry>,
    block_order: Vec<String>,
    sync_status: SyncStatusDto,
    trash_count: usize,
    trash_pending_confirm: usize,
    device_revoked: bool,
    upgrade_required: bool,
    upgrade_gate: UpgradeGateState,
    full_refetch_count: u64,
    ws_delta_merges: u64,
}

impl Default for SyncEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SyncEngine {
    pub fn new() -> Self {
        Self {
            generation: ConnectionGen(1),
            daemon_connected: false,
            vault_unlocked: false,
            active_buffer_id: None,
            active_buffer_req_seq: 0,
            next_request_id: 1,
            buffers: Vec::new(),
            blocks: BTreeMap::new(),
            block_order: Vec::new(),
            sync_status: SyncStatusDto::default(),
            trash_count: 0,
            trash_pending_confirm: 0,
            device_revoked: false,
            upgrade_required: false,
            upgrade_gate: UpgradeGateState::default(),
            full_refetch_count: 0,
            ws_delta_merges: 0,
        }
    }

    pub fn generation(&self) -> ConnectionGen {
        self.generation
    }

    pub fn daemon_connected(&self) -> bool {
        self.daemon_connected
    }

    pub fn vault_unlocked(&self) -> bool {
        self.vault_unlocked
    }

    pub fn set_vault_unlocked(&mut self, unlocked: bool) {
        self.vault_unlocked = unlocked;
    }

    /// Populate transient decrypted plaintext for a clean locked Tier 2 block after unlock.
    pub fn set_unlocked_tier2_plaintext(&mut self, block_id: &str, plaintext: String) -> bool {
        if !self.vault_unlocked {
            return false;
        }
        let Some(entry) = self.blocks.get_mut(block_id) else {
            return false;
        };
        if !entry.is_locked() || entry.is_dirty() || entry.in_flight.is_some() {
            return false;
        }
        if entry.draft_text != plaintext {
            entry.draft_text = plaintext;
            entry.bump_draft_rev();
        }
        true
    }

    /// Collect all dirty unlocked Tier 2 blocks synchronously for step ② of hide/lock atomic sealing.
    pub fn collect_dirty_tier2_snapshots(&self) -> Vec<DirtyTier2Snapshot> {
        if !self.vault_unlocked {
            return Vec::new();
        }
        let mut out = Vec::new();
        for id in &self.block_order {
            if let Some(entry) = self.blocks.get(id) {
                if entry.is_locked() && entry.is_dirty() {
                    out.push(DirtyTier2Snapshot {
                        block_id: entry.confirmed.id.clone(),
                        expected_heads: entry.confirmed.head_op_ids.clone(),
                        lang: entry.confirmed.lang.clone(),
                        public_hint: entry.confirmed.public_hint.clone(),
                        existing_key: extract_existing_key_material(&entry.confirmed),
                        plaintext: Zeroizing::new(entry.draft_text.clone()),
                    });
                }
            }
        }
        out
    }

    /// Step ③ scrub: zeroize and wipe every locked block's in-memory plaintext draft and in-flight
    /// plaintext snapshot immediately on Vault lock.
    pub fn scrub_all_locked_blocks_plaintext(&mut self) -> Vec<String> {
        self.vault_unlocked = false;
        let mut locked_ids = Vec::new();
        for (id, entry) in &mut self.blocks {
            if entry.is_locked() {
                locked_ids.push(id.clone());
                entry.draft_text.zeroize();
                entry.draft_text.clear();
                entry.bump_draft_rev();
                if let Some(mut inf) = entry.in_flight.take() {
                    inf.sent_text.zeroize();
                }
                entry.confirmed_edit_seq = entry.local_edit_seq;
                entry.unknown_outcome = false;
                entry.pending_ws_verify = false;
            }
        }
        locked_ids
    }

    /// Audit helper: check whether `canary` appears anywhere in reachable `SyncEngine` state.
    pub fn contains_canary_in_reachable_state(&self, canary: &str) -> bool {
        for entry in self.blocks.values() {
            if entry.draft_text.contains(canary) {
                return true;
            }
            if let Some(inf) = &entry.in_flight {
                if inf.sent_text.contains(canary) {
                    return true;
                }
            }
            if entry
                .confirmed
                .content
                .as_deref()
                .is_some_and(|c| c.contains(canary))
            {
                return true;
            }
            if entry.confirmed.versions.iter().any(|v| {
                v.content
                    .as_deref()
                    .is_some_and(|c| c.contains(canary))
            }) {
                return true;
            }
            if let Some(ConflictState::SingleLeafStale { remote_content, .. }) = &entry.conflict {
                if remote_content.contains(canary) {
                    return true;
                }
            }
        }
        false
    }

    pub fn active_buffer_id(&self) -> Option<&str> {
        self.active_buffer_id.as_deref()
    }

    pub fn buffers(&self) -> &[BufferDto] {
        &self.buffers
    }

    pub fn sync_status(&self) -> &SyncStatusDto {
        &self.sync_status
    }

    pub fn trash_count(&self) -> usize {
        self.trash_count
    }

    pub fn trash_pending_confirm(&self) -> usize {
        self.trash_pending_confirm
    }

    pub fn device_revoked(&self) -> bool {
        self.device_revoked
    }

    pub fn upgrade_required(&self) -> bool {
        self.upgrade_required
    }

    pub fn upgrade_gate(&self) -> &UpgradeGateState {
        &self.upgrade_gate
    }

    /// Explicitly latch the D13 client-upgrade gate (e.g. upon receiving HTTP 426 `CLIENT_UPGRADE_REQUIRED`).
    pub fn mark_upgrade_required(&mut self, min_version: Option<String>) {
        self.upgrade_required = true;
        self.upgrade_gate.upgrade_required = true;
        self.sync_status.upgrade_required = true;
        if let Some(min_v) = min_version.filter(|s| !s.trim().is_empty()) {
            self.upgrade_gate.min_client_version = Some(min_v.clone());
            self.sync_status.min_client_version = Some(min_v);
        }
    }

    pub fn full_refetch_count(&self) -> u64 {
        self.full_refetch_count
    }

    pub fn ws_delta_merges(&self) -> u64 {
        self.ws_delta_merges
    }

    pub fn ordered_blocks(&self) -> Vec<&BlockSyncEntry> {
        self.block_order
            .iter()
            .filter_map(|id| self.blocks.get(id))
            .collect()
    }

    pub fn block(&self, block_id: &str) -> Option<&BlockSyncEntry> {
        self.blocks.get(block_id)
    }

    /// Issue a new request sequence number when switching buffers or re-fetching a buffer.
    pub fn begin_buffer_load(&mut self, buffer_id: String) -> (ConnectionGen, u64) {
        self.active_buffer_id = Some(buffer_id);
        self.active_buffer_req_seq += 1;
        (self.generation, self.active_buffer_req_seq)
    }

    /// Apply `/v1/local/bootstrap` for the current connection generation.
    pub fn apply_bootstrap(
        &mut self,
        conn_gen: ConnectionGen,
        resp: BootstrapResponse,
    ) -> Result<Vec<SyncEffect>, ()> {
        if conn_gen != self.generation {
            return Err(());
        }
        self.daemon_connected = true;
        self.buffers = resp.buffers;
        self.active_buffer_id = resp
            .initial_buffer_id
            .or_else(|| self.buffers.first().map(|b| b.id.clone()));
        self.active_buffer_req_seq += 1;
        self.sync_status = resp.sync_status;
        if resp.latest_client_version.is_some() {
            self.sync_status.latest_client_version = resp.latest_client_version.clone();
        }
        if resp.min_client_version.is_some() {
            self.sync_status.min_client_version = resp.min_client_version.clone();
        }
        if resp.update_available {
            self.sync_status.update_available = true;
        }
        if resp.upgrade_required {
            self.sync_status.upgrade_required = true;
        }
        self.trash_count = resp.trash_count;
        self.trash_pending_confirm = self.sync_status.trash.pending_confirm_count;
        self.upgrade_required = resp.upgrade_required || self.sync_status.upgrade_required;
        self.upgrade_gate = UpgradeGateState {
            upgrade_required: self.upgrade_required,
            min_client_version: resp
                .min_client_version
                .or_else(|| self.sync_status.min_client_version.clone()),
            latest_client_version: resp
                .latest_client_version
                .or_else(|| self.sync_status.latest_client_version.clone()),
            update_available: resp.update_available || self.sync_status.update_available,
        };
        self.device_revoked =
            resp.device_revoked_at_ms.is_some() || self.sync_status.sync_state == "device_revoked";
        self.full_refetch_count += 1;

        let effects = self.reconcile_buffer_snapshot(resp.blocks);
        Ok(effects)
    }

    /// Apply a full `/v1/local/blocks?buffer_id=...` response, discarding stale generations,
    /// wrong buffer IDs, or older request sequences.
    pub fn apply_buffer_blocks(
        &mut self,
        conn_gen: ConnectionGen,
        buffer_id: &str,
        req_seq: u64,
        blocks: Vec<BlockDto>,
    ) -> Result<Vec<SyncEffect>, ()> {
        if conn_gen != self.generation
            || self.active_buffer_id.as_deref() != Some(buffer_id)
            || req_seq != self.active_buffer_req_seq
        {
            return Err(());
        }
        self.full_refetch_count += 1;
        Ok(self.reconcile_buffer_snapshot(blocks))
    }

    fn reconcile_buffer_snapshot(&mut self, remote_blocks: Vec<BlockDto>) -> Vec<SyncEffect> {
        let mut effects = Vec::new();
        let mut incoming_ids = Vec::with_capacity(remote_blocks.len());
        let mut remote_map: BTreeMap<String, BlockDto> = BTreeMap::new();
        for dto in remote_blocks {
            incoming_ids.push(dto.id.clone());
            remote_map.insert(dto.id.clone(), dto);
        }

        // Preserve any dirty blocks whose remote entry disappeared (mark RemoteDeleted).
        let existing_ids: Vec<String> = self.blocks.keys().cloned().collect();
        for id in existing_ids {
            if !remote_map.contains_key(&id) {
                let keep_as_deleted = self
                    .blocks
                    .get(&id)
                    .map(|e| e.is_dirty() || e.in_flight.is_some())
                    .unwrap_or(false);
                if keep_as_deleted {
                    if let Some(entry) = self.blocks.get_mut(&id) {
                        entry.in_flight = None;
                        entry.unknown_outcome = false;
                        entry.conflict = Some(ConflictState::RemoteDeleted);
                    }
                    effects.push(SyncEffect::ConflictDetected { block_id: id });
                } else {
                    self.blocks.remove(&id);
                }
            }
        }

        for (id, dto) in remote_map {
            if let Some(entry) = self.blocks.get_mut(&id) {
                if !entry.is_dirty() && entry.in_flight.is_none() {
                    let next_text = dto.content.clone().unwrap_or_default();
                    let changed = entry.draft_text != next_text;
                    entry.confirmed = dto.clone();
                    entry.draft_text = next_text.clone();
                    if changed {
                        entry.bump_draft_rev();
                    }
                    entry.unknown_outcome = false;
                    entry.conflict = if dto.has_conflict || dto.head_op_ids.len() > 1 {
                        Some(ConflictState::MultiLeafFork {
                            remote_heads: dto.head_op_ids.clone(),
                            versions: dto.versions.clone(),
                        })
                    } else {
                        None
                    };
                    if changed {
                        effects.push(SyncEffect::UpdateCleanEditor {
                            block_id: id,
                            content: next_text,
                        });
                    }
                } else {
                    // Dirty or unknown-outcome block: reconcile against fresh snapshot.
                    let remote_text = dto.content.clone().unwrap_or_default();
                    if entry.unknown_outcome && remote_text == entry.draft_text && !dto.has_conflict {
                        // Timed-out save actually persisted cleanly!
                        entry.confirmed = dto;
                        entry.confirmed_edit_seq = entry.local_edit_seq;
                        entry.unknown_outcome = false;
                        entry.in_flight = None;
                        entry.conflict = None;
                    } else if dto.head_op_ids == entry.confirmed.head_op_ids && !dto.has_conflict {
                        // Remote did not move; safe to resume saving our local draft.
                        entry.confirmed = dto;
                        entry.unknown_outcome = false;
                        entry.in_flight = None;
                        if entry.can_auto_save() && self.daemon_connected {
                            effects.push(SyncEffect::ReadyToSave { block_id: id });
                        }
                    } else {
                        // Remote diverged while we had local edits -> surface explicit conflict.
                        entry.confirmed = dto.clone();
                        entry.unknown_outcome = false;
                        entry.in_flight = None;
                        entry.conflict = Some(classify_conflict(&dto));
                        effects.push(SyncEffect::ConflictDetected { block_id: id });
                    }
                }
            } else {
                self.blocks.insert(id, BlockSyncEntry::from_dto(dto));
            }
        }

        // Maintain deterministic order by `position` then `id`.
        let mut order: Vec<String> = self.blocks.keys().cloned().collect();
        order.sort_by(|a, b| {
            let ea = &self.blocks[a].confirmed;
            let eb = &self.blocks[b].confirmed;
            ea.position.cmp(&eb.position).then_with(|| ea.id.cmp(&eb.id))
        });
        self.block_order = order;

        if self.upgrade_required {
            effects.push(SyncEffect::AlertBanner {
                code: "CLIENT_UPGRADE_REQUIRED".to_string(),
                message: "Client upgrade required by cloud server; sync paused".to_string(),
                details: None,
            });
        }
        if self.device_revoked {
            effects.push(SyncEffect::AlertBanner {
                code: "DEVICE_REVOKED".to_string(),
                message: "This device has been revoked; pair or recover space".to_string(),
                details: None,
            });
        }
        effects
    }

    /// Record a local edit from the editor without touching any in-flight save snapshot.
    pub fn on_local_edit(&mut self, block_id: &str, new_text: String) -> bool {
        let Some(entry) = self.blocks.get_mut(block_id) else {
            return false;
        };
        if entry.is_locked() && !self.vault_unlocked {
            return false;
        }
        if entry.draft_text == new_text {
            return false;
        }
        entry.draft_text = new_text;
        entry.bump_draft_rev();
        entry.local_edit_seq += 1;
        true
    }

    /// Take at most one in-flight save dispatch for `block_id` when eligible.
    pub fn take_next_save(&mut self, block_id: &str) -> Option<SaveDispatch> {
        if !self.daemon_connected {
            return None;
        }
        let vault_unlocked = self.vault_unlocked;
        let entry = self.blocks.get_mut(block_id)?;
        if !entry.can_auto_save_with_vault(vault_unlocked) {
            return None;
        }
        let req_id = self.next_request_id;
        self.next_request_id += 1;

        let sent_edit_seq = entry.local_edit_seq;
        let sent_text = entry.draft_text.clone();
        let expected_heads = entry.confirmed.head_op_ids.clone();

        entry.in_flight = Some(InFlightSave {
            request_id: req_id,
            sent_edit_seq,
            sent_text: sent_text.clone(),
            expected_heads: expected_heads.clone(),
            ws_observed_before_http: false,
        });

        Some(SaveDispatch {
            generation: self.generation,
            request_id: req_id,
            block_id: block_id.to_string(),
            sent_edit_seq,
            content: sent_text,
            expected_heads,
        })
    }

    /// Handle a successful PATCH response for an in-flight save.
    ///
    /// Crucial invariant: ONLY acknowledges `sent_edit_seq`. Never overwrites `draft_text`
    /// if the user kept typing B while A was in-flight; emits `ReadyToSave` so B is
    /// immediately submitted on top of A's new `head_op_ids`.
    pub fn on_save_ok(
        &mut self,
        conn_gen: ConnectionGen,
        request_id: u64,
        updated: BlockDto,
    ) -> Vec<SyncEffect> {
        if conn_gen != self.generation {
            return Vec::new();
        }
        let block_id = updated.id.clone();
        let Some(entry) = self.blocks.get_mut(&block_id) else {
            return Vec::new();
        };
        let Some(in_flight) = entry.in_flight.as_ref() else {
            return Vec::new();
        };
        if in_flight.request_id != request_id {
            return Vec::new();
        }

        let ack_seq = in_flight.sent_edit_seq;
        entry.in_flight = None;
        entry.pending_ws_verify = false;
        entry.unknown_outcome = false;
        entry.confirmed = updated;
        if ack_seq > entry.confirmed_edit_seq {
            entry.confirmed_edit_seq = ack_seq;
        }

        // If the user typed further edits (B) while A was in-flight, keep draft AB untouched
        // and immediately signal that a follow-up save using A's new `head_op_ids` is ready.
        if entry.can_auto_save_with_vault(self.vault_unlocked) && self.daemon_connected {
            vec![SyncEffect::ReadyToSave { block_id }]
        } else {
            Vec::new()
        }
    }

    /// Handle a `HEAD_MISMATCH` response after fetching the latest block DTO from Daemon.
    pub fn on_save_head_mismatch(
        &mut self,
        conn_gen: ConnectionGen,
        request_id: u64,
        latest: BlockDto,
    ) -> Vec<SyncEffect> {
        if conn_gen != self.generation {
            return Vec::new();
        }
        let block_id = latest.id.clone();
        let Some(entry) = self.blocks.get_mut(&block_id) else {
            return Vec::new();
        };
        if entry
            .in_flight
            .as_ref()
            .is_some_and(|inf| inf.request_id != request_id)
        {
            return Vec::new();
        }
        entry.in_flight = None;
        entry.pending_ws_verify = false;
        entry.confirmed = latest.clone();
        entry.conflict = Some(classify_conflict(&latest));
        // Notice: `entry.draft_text` is NEVER overwritten; both local draft and remote content remain intact.
        vec![SyncEffect::ConflictDetected { block_id }]
    }

    /// Handle request timeout or ambiguous transport failure: never blindly replay.
    pub fn on_save_timeout_or_unknown(
        &mut self,
        conn_gen: ConnectionGen,
        request_id: u64,
        block_id: &str,
    ) -> Vec<SyncEffect> {
        if conn_gen != self.generation {
            return Vec::new();
        }
        let Some(entry) = self.blocks.get_mut(block_id) else {
            return Vec::new();
        };
        if entry
            .in_flight
            .as_ref()
            .is_some_and(|inf| inf.request_id != request_id)
        {
            return Vec::new();
        }
        entry.in_flight = None;
        entry.unknown_outcome = true;
        vec![SyncEffect::FetchBlockSnapshot {
            block_id: block_id.to_string(),
        }]
    }

    /// User confirmed overwriting a `SingleLeafStale` conflict using latest `remote_heads`.
    ///
    /// Refuses `MultiLeafFork` (which MUST go through `/resolve`).
    pub fn confirm_single_leaf_overwrite(&mut self, block_id: &str) -> Result<SaveDispatch, &'static str> {
        let entry = self.blocks.get(block_id).ok_or("Block not found")?;
        match &entry.conflict {
            Some(ConflictState::SingleLeafStale { .. }) => {}
            Some(ConflictState::MultiLeafFork { .. }) => {
                return Err("Multi-leaf fork cannot be overwritten automatically; resolve explicitly");
            }
            Some(ConflictState::RemoteDeleted) => {
                return Err("Deleted remotely; save as a new block");
            }
            None => return Err("Block has no pending conflict"),
        }
        if let Some(entry) = self.blocks.get_mut(block_id) {
            entry.conflict = None;
            entry.unknown_outcome = false;
        }
        self.take_next_save(block_id)
            .ok_or("Cannot save right now (local service offline or no changes)")
    }

    /// Record completion of an explicit `/v1/local/blocks/:id/resolve` call.
    pub fn on_resolve_ok(
        &mut self,
        conn_gen: ConnectionGen,
        resolved: BlockDto,
    ) -> Vec<SyncEffect> {
        self.on_resolve_ok_with_plaintext(conn_gen, resolved, None)
    }

    /// Record completion of `/v1/local/blocks/:id/resolve` with optional client-decrypted
    /// plaintext for locked Tier 2 blocks (since Daemon never returns Tier 2 `content`).
    pub fn on_resolve_ok_with_plaintext(
        &mut self,
        conn_gen: ConnectionGen,
        resolved: BlockDto,
        decrypted_plaintext: Option<String>,
    ) -> Vec<SyncEffect> {
        if conn_gen != self.generation {
            return Vec::new();
        }
        let block_id = resolved.id.clone();
        if resolved.is_locked {
            let next_text = decrypted_plaintext.or_else(|| resolved.content.clone());
            if let Some(entry) = self.blocks.get_mut(&block_id) {
                entry.confirmed = resolved;
                if self.vault_unlocked {
                    if let Some(ref pt) = next_text {
                        if entry.draft_text != *pt {
                            entry.draft_text = pt.clone();
                            entry.bump_draft_rev();
                        }
                    }
                }
                // Crucial Tier 2 invariant: Daemon omits `content` on locked blocks;
                // never wipe resolved `draft_text` to `""`.
                entry.confirmed_edit_seq = entry.local_edit_seq;
                entry.in_flight = None;
                entry.conflict = None;
                entry.unknown_outcome = false;
                entry.pending_ws_verify = false;
            } else {
                let mut entry = BlockSyncEntry::from_dto(resolved);
                if self.vault_unlocked {
                    if let Some(ref pt) = next_text {
                        entry.draft_text = pt.clone();
                        entry.bump_draft_rev();
                    }
                }
                self.blocks.insert(block_id.clone(), entry);
                self.resort_block_order();
            }
            if !self.vault_unlocked {
                return Vec::new();
            }
            return match next_text {
                Some(content) => vec![SyncEffect::UpdateCleanEditor { block_id, content }],
                None => vec![SyncEffect::LockedBlockUpdated { block_id }],
            };
        }

        let next_text = resolved.content.clone().unwrap_or_default();
        if let Some(entry) = self.blocks.get_mut(&block_id) {
            let changed = entry.draft_text != next_text;
            entry.confirmed = resolved;
            entry.draft_text = next_text.clone();
            if changed {
                entry.bump_draft_rev();
            }
            entry.confirmed_edit_seq = entry.local_edit_seq;
            entry.in_flight = None;
            entry.conflict = None;
            entry.unknown_outcome = false;
            entry.pending_ws_verify = false;
        } else {
            self.blocks
                .insert(block_id.clone(), BlockSyncEntry::from_dto(resolved));
            self.resort_block_order();
        }
        vec![SyncEffect::UpdateCleanEditor {
            block_id,
            content: next_text,
        }]
    }

    /// Apply a live `/v1/local/ws` incremental frame in-place (zero full-list refetch storm).
    pub fn on_ws_frame(&mut self, conn_gen: ConnectionGen, frame: LocalWsFrame) -> Vec<SyncEffect> {
        if conn_gen != self.generation {
            return Vec::new();
        }
        let mut effects = Vec::new();
        match frame {
            LocalWsFrame::BlocksChanged {
                upserted,
                deleted_ids,
            } => {
                self.ws_delta_merges += 1;
                for dto in upserted {
                    if let Some(active_buf) = self.active_buffer_id.as_deref() {
                        if dto.buffer_id != active_buf {
                            continue;
                        }
                    }
                    let id = dto.id.clone();
                    if let Some(entry) = self.blocks.get_mut(&id) {
                        // Case 1: An in-flight save exists on this block.
                        if let Some(in_flight) = entry.in_flight.as_mut() {
                            let remote_text = dto.content.as_deref().unwrap_or("");
                            let looks_like_self_write =
                                !dto.has_conflict && remote_text == in_flight.sent_text;
                            if looks_like_self_write {
                                // WS arrived ahead of our own HTTP save response:
                                // record verification flag and NEVER misclassify as conflict!
                                in_flight.ws_observed_before_http = true;
                                entry.pending_ws_verify = true;
                                entry.confirmed = dto;
                            } else {
                                // Genuine concurrent remote write while our save is in-flight:
                                // defer final conflict decision to HTTP response / verification
                                // without overwriting `draft_text`.
                                entry.pending_ws_verify = true;
                                entry.confirmed = dto.clone();
                                if dto.has_conflict || dto.head_op_ids.len() > 1 {
                                    entry.conflict = Some(classify_conflict(&dto));
                                    effects.push(SyncEffect::ConflictDetected { block_id: id });
                                }
                            }
                            continue;
                        }

                        // Case 2: No in-flight save, block is clean -> update snapshot in-place.
                        if !entry.is_dirty() {
                            if dto.is_locked {
                                entry.confirmed = dto.clone();
                                entry.conflict = if dto.has_conflict || dto.head_op_ids.len() > 1 {
                                    Some(classify_conflict(&dto))
                                } else {
                                    None
                                };
                                if self.vault_unlocked {
                                    effects.push(SyncEffect::LockedBlockUpdated { block_id: id });
                                }
                            } else {
                                let next_text = dto.content.clone().unwrap_or_default();
                                let changed = entry.draft_text != next_text;
                                entry.confirmed = dto.clone();
                                entry.draft_text = next_text.clone();
                                if changed {
                                    entry.bump_draft_rev();
                                }
                                entry.conflict = if dto.has_conflict || dto.head_op_ids.len() > 1 {
                                    Some(classify_conflict(&dto))
                                } else {
                                    None
                                };
                                if changed {
                                    effects.push(SyncEffect::UpdateCleanEditor {
                                        block_id: id,
                                        content: next_text,
                                    });
                                }
                            }
                        } else {
                            // Case 3: Block has unsaved local draft and remote changed.
                            if dto.head_op_ids != entry.confirmed.head_op_ids || dto.has_conflict {
                                entry.confirmed = dto.clone();
                                entry.conflict = Some(classify_conflict(&dto));
                                effects.push(SyncEffect::ConflictDetected { block_id: id });
                            }
                        }
                    } else {
                        let is_locked = dto.is_locked;
                        self.blocks.insert(id.clone(), BlockSyncEntry::from_dto(dto));
                        self.resort_block_order();
                        if is_locked && self.vault_unlocked {
                            effects.push(SyncEffect::LockedBlockUpdated { block_id: id });
                        }
                    }
                }

                for del_id in deleted_ids {
                    if let Some(entry) = self.blocks.get_mut(&del_id) {
                        if entry.is_dirty() || entry.in_flight.is_some() {
                            entry.in_flight = None;
                            entry.conflict = Some(ConflictState::RemoteDeleted);
                            effects.push(SyncEffect::ConflictDetected { block_id: del_id });
                        } else {
                            self.blocks.remove(&del_id);
                            self.block_order.retain(|id| id != &del_id);
                        }
                    }
                }
            }
            LocalWsFrame::BuffersChanged {
                upserted,
                deleted_ids,
            } => {
                self.ws_delta_merges += 1;
                let mut map: BTreeMap<String, BufferDto> = self
                    .buffers
                    .drain(..)
                    .map(|b| (b.id.clone(), b))
                    .collect();
                for del in deleted_ids {
                    map.remove(&del);
                }
                for buf in upserted {
                    map.insert(buf.id.clone(), buf);
                }
                let mut list: Vec<BufferDto> = map.into_values().collect();
                list.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));
                self.buffers = list;
            }
            LocalWsFrame::TrashChanged {
                count,
                pending_confirm_count,
                next_shred_ms,
            } => {
                self.trash_count = count;
                self.trash_pending_confirm = pending_confirm_count;
                self.sync_status.trash.count = count;
                self.sync_status.trash.pending_confirm_count = pending_confirm_count;
                self.sync_status.trash.next_shred_ms = next_shred_ms;
            }
            LocalWsFrame::VaultHeaderChanged { vault_header } => {
                effects.push(SyncEffect::VaultHeaderUpdated {
                    header: vault_header,
                });
            }
            LocalWsFrame::ClipChanged { .. } => {}
            LocalWsFrame::SyncStatus {
                state,
                last_seq,
                pending_ops,
                latest_client_version,
                min_client_version,
                update_available,
                upgrade_required,
            } => {
                self.sync_status.sync_state = state.clone();
                self.sync_status.last_seq = last_seq;
                if let Some(p) = pending_ops {
                    self.sync_status.pending_ops = p;
                }
                if latest_client_version.is_some() {
                    self.sync_status.latest_client_version = latest_client_version.clone();
                    self.upgrade_gate.latest_client_version = latest_client_version;
                }
                if min_client_version.is_some() {
                    self.sync_status.min_client_version = min_client_version.clone();
                    self.upgrade_gate.min_client_version = min_client_version;
                }
                if let Some(ua) = update_available {
                    self.sync_status.update_available = ua;
                    self.upgrade_gate.update_available = ua;
                }
                if let Some(ur) = upgrade_required {
                    self.sync_status.upgrade_required = ur;
                    self.upgrade_required = ur;
                    self.upgrade_gate.upgrade_required = ur;
                }
                if state == "upgrade_required" {
                    self.upgrade_required = true;
                    self.upgrade_gate.upgrade_required = true;
                    self.sync_status.upgrade_required = true;
                    effects.push(SyncEffect::AlertBanner {
                        code: "CLIENT_UPGRADE_REQUIRED".to_string(),
                        message: "Minimum client version not met (426); sync paused".to_string(),
                        details: None,
                    });
                } else if state == "device_revoked" {
                    self.device_revoked = true;
                    effects.push(SyncEffect::AlertBanner {
                        code: "DEVICE_REVOKED".to_string(),
                        message: "Device revoked (401 DEVICE_REVOKED)".to_string(),
                        details: None,
                    });
                }
            }
            LocalWsFrame::Alert {
                code,
                message,
                details,
            } => {
                if code == "CLIENT_UPGRADE_REQUIRED" {
                    let min_v = details.as_ref().and_then(|det| {
                        det.get("min_client_version")
                            .or_else(|| det.get("min_version"))
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string)
                    });
                    self.mark_upgrade_required(min_v);
                    if let Some(det) = details.as_ref() {
                        if let Some(lat_v) = det
                            .get("latest_client_version")
                            .or_else(|| det.get("latest_version"))
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                        {
                            self.upgrade_gate.latest_client_version = Some(lat_v.to_string());
                            self.sync_status.latest_client_version = Some(lat_v.to_string());
                        }
                        if let Some(ua) = det.get("update_available").and_then(|v| v.as_bool()) {
                            self.upgrade_gate.update_available = ua;
                            self.sync_status.update_available = ua;
                        }
                    }
                } else if code == "DEVICE_REVOKED" {
                    self.device_revoked = true;
                } else if code == "SHRED_PENDING_CONFIRM" {
                    if let Some(cnt) = details
                        .as_ref()
                        .and_then(|d| d.get("pending_confirm_count"))
                        .and_then(|v| v.as_u64())
                    {
                        let count = cnt as usize;
                        self.trash_pending_confirm = count;
                        self.sync_status.trash.pending_confirm_count = count;
                    }
                }
                let effective_message = message
                    .or_else(|| {
                        details.as_ref().and_then(|d| {
                            d.get("message")
                                .and_then(|v| v.as_str())
                                .map(ToString::to_string)
                        })
                    })
                    .unwrap_or_default();
                effects.push(SyncEffect::AlertBanner {
                    code,
                    message: effective_message,
                    details,
                });
            }
            LocalWsFrame::Other => {}
        }
        effects
    }

    /// Daemon disconnected locally: keep every in-memory draft intact, mark any in-flight
    /// saves as unknown outcome so reconnection verifies snapshots before resuming.
    pub fn on_daemon_disconnected(&mut self) {
        self.daemon_connected = false;
        for entry in self.blocks.values_mut() {
            if entry.in_flight.take().is_some() {
                entry.unknown_outcome = true;
            }
        }
    }

    /// Reconnected to Daemon: bump connection generation and request one buffer snapshot reconciliation.
    pub fn on_daemon_reconnected(&mut self) -> (ConnectionGen, Vec<SyncEffect>) {
        self.generation = ConnectionGen(self.generation.0 + 1);
        self.daemon_connected = true;
        let mut effects = Vec::new();
        if let Some(buf_id) = self.active_buffer_id.clone() {
            self.active_buffer_req_seq += 1;
            effects.push(SyncEffect::RefreshActiveBuffer { buffer_id: buf_id });
        }
        (self.generation, effects)
    }

    /// Evaluate whether the application can exit cleanly without silent data loss.
    pub fn exit_guard(&self) -> ExitGuard {
        self.exit_guard_with_sealed(0)
    }

    /// Evaluate exit safety combining regular drafts/in-flight saves and un-flushed Tier 2
    /// sealed ciphertext commits retained across Daemon outages.
    pub fn exit_guard_with_sealed(&self, pending_sealed_commits: usize) -> ExitGuard {
        let in_flight_count = self
            .blocks
            .values()
            .filter(|e| e.in_flight.is_some())
            .count();
        if in_flight_count > 0 {
            return ExitGuard::PendingInFlight {
                count: in_flight_count,
            };
        }
        if pending_sealed_commits > 0 {
            return ExitGuard::PendingSealedCommits {
                count: pending_sealed_commits,
            };
        }
        let unsaved: Vec<String> = self
            .block_order
            .iter()
            .filter(|id| {
                self.blocks
                    .get(*id)
                    .map(|e| e.is_dirty() || e.unknown_outcome || e.conflict.is_some())
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
        if !unsaved.is_empty() {
            ExitGuard::UnsavedDrafts { block_ids: unsaved }
        } else {
            ExitGuard::Clean
        }
    }

    fn resort_block_order(&mut self) {
        let mut order: Vec<String> = self.blocks.keys().cloned().collect();
        order.sort_by(|a, b| {
            let ea = &self.blocks[a].confirmed;
            let eb = &self.blocks[b].confirmed;
            ea.position.cmp(&eb.position).then_with(|| ea.id.cmp(&eb.id))
        });
        self.block_order = order;
    }
}

fn classify_conflict(dto: &BlockDto) -> ConflictState {
    if dto.has_conflict || dto.head_op_ids.len() > 1 {
        ConflictState::MultiLeafFork {
            remote_heads: dto.head_op_ids.clone(),
            versions: dto.versions.clone(),
        }
    } else {
        ConflictState::SingleLeafStale {
            remote_heads: dto.head_op_ids.clone(),
            remote_content: dto.content.clone().unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locked_dto(id: &str, heads: &[&str]) -> BlockDto {
        BlockDto {
            id: id.to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: None,
            position: "a0".to_string(),
            lang: "markdown".to_string(),
            is_locked: true,
            has_unlocked_concurrent_version: false,
            public_hint: Some("hint".to_string()),
            head_op_ids: heads.iter().map(|s| (*s).to_string()).collect(),
            display_op_id: heads.first().map(|s| (*s).to_string()),
            has_conflict: heads.len() > 1,
            content: None,
            versions: Vec::new(),
            updated_at_ms: 100,
        }
    }

    #[test]
    fn on_resolve_ok_preserves_locked_tier2_plaintext_instead_of_wiping_to_empty() {
        let mut engine = SyncEngine::new();
        let conn_gen = engine.generation();
        engine.set_vault_unlocked(true);
        let boot = BootstrapResponse {
            buffers: vec![BufferDto {
                id: "buf-1".to_string(),
                name: "Inbox".to_string(),
                position: "a0".to_string(),
                updated_at_ms: 100,
                block_count: Some(1),
            }],
            initial_buffer_id: Some("buf-1".to_string()),
            blocks: vec![locked_dto("blk-t2", &["op-a", "op-b"])],
            sync_status: SyncStatusDto::default(),
            vault_header: None,
            recovery_pk_b64: None,
            blocked_tier2_ops: Vec::new(),
            trash_count: 0,
            device_id: "dev1".to_string(),
            daemon_version: None,
            device_revoked_at_ms: None,
            latest_client_version: None,
            min_client_version: None,
            update_available: false,
            upgrade_required: false,
        };
        engine.apply_bootstrap(conn_gen, boot).unwrap();
        assert!(engine.on_local_edit("blk-t2", "merged secret text".to_string()));

        // Daemon returns resolved locked DTO with content == None.
        let resolved = locked_dto("blk-t2", &["op-resolved"]);
        let fx = engine.on_resolve_ok(conn_gen, resolved);
        assert_eq!(
            engine.block("blk-t2").unwrap().draft_text,
            "merged secret text",
            "locked Tier 2 plaintext must NOT be wiped to empty string"
        );
        assert!(engine.block("blk-t2").unwrap().conflict.is_none());
        assert!(!engine.block("blk-t2").unwrap().is_dirty());
        assert_eq!(
            fx,
            vec![SyncEffect::LockedBlockUpdated {
                block_id: "blk-t2".to_string()
            }]
        );

        // Explicit decrypted plaintext variant updates draft and editor cleanly.
        let resolved2 = locked_dto("blk-t2", &["op-resolved-2"]);
        let fx2 = engine.on_resolve_ok_with_plaintext(
            conn_gen,
            resolved2,
            Some("fresh decrypted text".to_string()),
        );
        assert_eq!(
            engine.block("blk-t2").unwrap().draft_text,
            "fresh decrypted text"
        );
        assert_eq!(
            fx2,
            vec![SyncEffect::UpdateCleanEditor {
                block_id: "blk-t2".to_string(),
                content: "fresh decrypted text".to_string(),
            }]
        );
    }

    #[test]
    fn upgrade_gate_state_tracks_bootstrap_ws_sync_status_alert_and_explicit_mark() {
        let mut engine = SyncEngine::new();
        let conn_gen = engine.generation();
        let boot = BootstrapResponse {
            buffers: Vec::new(),
            initial_buffer_id: None,
            blocks: Vec::new(),
            sync_status: SyncStatusDto::default(),
            vault_header: None,
            recovery_pk_b64: None,
            blocked_tier2_ops: Vec::new(),
            trash_count: 0,
            device_id: "dev1".to_string(),
            daemon_version: None,
            device_revoked_at_ms: None,
            latest_client_version: Some("0.8.0".to_string()),
            min_client_version: Some("0.7.0".to_string()),
            update_available: true,
            upgrade_required: false,
        };
        engine.apply_bootstrap(conn_gen, boot).unwrap();
        assert_eq!(
            engine.upgrade_gate(),
            &UpgradeGateState {
                upgrade_required: false,
                min_client_version: Some("0.7.0".to_string()),
                latest_client_version: Some("0.8.0".to_string()),
                update_available: true,
            }
        );

        let alert_fx = engine.on_ws_frame(
            conn_gen,
            LocalWsFrame::Alert {
                code: "CLIENT_UPGRADE_REQUIRED".to_string(),
                message: Some("请升级".to_string()),
                details: Some(serde_json::json!({
                    "min_client_version": "0.8.1",
                    "latest_client_version": "0.8.2",
                    "update_available": true,
                })),
            },
        );
        assert!(alert_fx.iter().any(|e| matches!(
            e,
            SyncEffect::AlertBanner { code, .. } if code == "CLIENT_UPGRADE_REQUIRED"
        )));
        assert!(engine.upgrade_required());
        assert_eq!(
            engine.upgrade_gate(),
            &UpgradeGateState {
                upgrade_required: true,
                min_client_version: Some("0.8.1".to_string()),
                latest_client_version: Some("0.8.2".to_string()),
                update_available: true,
            }
        );

        engine.mark_upgrade_required(Some("0.9.0".to_string()));
        assert_eq!(
            engine.upgrade_gate().min_client_version.as_deref(),
            Some("0.9.0")
        );
    }
}
