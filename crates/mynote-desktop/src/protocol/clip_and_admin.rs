use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipItemDto {
    pub clip_id: String,
    #[serde(default)]
    pub clip_kid: String,
    #[serde(default)]
    pub device_id: String,
    pub kind: String,
    pub mime: String,
    #[serde(default)]
    pub source_mode: String,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub expires_at_ms: i64,
    #[serde(default)]
    pub text_preview: Option<String>,
    #[serde(default)]
    pub has_blob: bool,
    #[serde(default)]
    pub blob_bytes: Option<i64>,
    #[serde(default)]
    pub blob_sha256: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub thumb_mime: Option<String>,
    #[serde(default)]
    pub thumb_data_url: Option<String>,
    #[serde(default)]
    pub cached_locally: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipWatchConfigDto {
    #[serde(default)]
    pub watch_enabled: bool,
    #[serde(default)]
    pub watch_paused: bool,
    #[serde(default)]
    pub auto_apply_mirror: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudClipQuotaDto {
    #[serde(default)]
    pub used_bytes: u64,
    #[serde(default)]
    pub limit_bytes: u64,
    #[serde(default)]
    pub item_count: usize,
    #[serde(default)]
    pub item_limit: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ClipListResponse {
    #[serde(default)]
    pub items: Vec<ClipItemDto>,
    #[serde(default)]
    pub has_more: bool,
    #[serde(default)]
    pub total_count: usize,
    #[serde(default)]
    pub local_blob_bytes: u64,
    #[serde(default)]
    pub local_blob_files: usize,
    #[serde(default)]
    pub uncached_blob_items: usize,
    #[serde(default)]
    pub cloud_quota: Option<CloudClipQuotaDto>,
    #[serde(default)]
    pub has_undo: bool,
    #[serde(default)]
    pub watch_enabled: bool,
    #[serde(default)]
    pub watch_paused: bool,
    #[serde(default)]
    pub auto_apply_mirror: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PostClipRequest {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default)]
    pub ephemeral: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_b64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PatchClipWatchRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_apply_mirror: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PromoteClipRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buffer_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PromoteClipResponse {
    pub block: BlockDto,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ApplyClipResponse {
    pub applied: bool,
    pub clip_id: String,
    #[serde(default)]
    pub has_undo: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct UndoClipResponse {
    pub restored: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PiclistConfigViewDto {
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub auto_upload_paste: bool,
    #[serde(default)]
    pub trusted_image_hosts: Vec<String>,
    #[serde(default)]
    pub picbed: String,
    #[serde(default)]
    pub config_name: String,
    #[serde(default)]
    pub server_key_configured: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PiclistUploadRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_b64: Option<String>,
    #[serde(default)]
    pub from_system_clipboard: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct PiclistUploadResponse {
    pub url: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub byte_size: usize,
    #[serde(default)]
    pub host: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntryDto {
    pub op_id: String,
    pub op_type: String,
    #[serde(default)]
    pub hlc: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub content_available: bool,
    #[serde(default)]
    pub has_content: bool,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub shredded: bool,
    #[serde(default)]
    pub key_id: Option<String>,
    #[serde(default)]
    pub created_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockHistoryContentDto {
    pub block_id: String,
    pub op_id: String,
    #[serde(default)]
    pub op_type: String,
    #[serde(default)]
    pub hlc: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub mnb1_b64: Option<String>,
    #[serde(default)]
    pub mnw1_b64: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct RevertBlockRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_op_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_actor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_heads: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnb1_b64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnw1_b64: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashItemDto {
    pub id: String,
    pub buffer_id: String,
    #[serde(default)]
    pub buffer_name: String,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub deleted_at_ms: i64,
    #[serde(default)]
    pub deleted_by_device: String,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub shred_not_before_ms: Option<i64>,
    #[serde(default)]
    pub shred_state: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct DeviceActionPrepareRequest {
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub confirm_self: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DeviceActionPrepareResponse {
    pub confirm_nonce: String,
    #[serde(default)]
    pub expires_in_ms: i64,
    #[serde(default)]
    pub expires_at_ms: i64,
    #[serde(default)]
    pub summary: serde_json::Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceActionCommitRequest {
    pub confirm_nonce: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SpaceCreateRequest {
    pub confirm_nonce: String,
    pub invite_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SpaceClaimRequest {
    pub confirm_nonce: String,
    pub pairing_code: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SpaceRecoverRequest {
    pub confirm_nonce: String,
    pub space_locator: String,
    pub recovery_words: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(default)]
    pub revoke_existing: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PutPluginOptionsRequest {
    #[serde(default)]
    pub values: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub secrets: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub unset: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct InvokeTier1PluginRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<mynote_core::plugin::PluginSlot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(default)]
    pub expected_heads: Vec<String>,
    #[serde(default)]
    pub args: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeleteBlockRequest {
    pub expected_heads: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LocalWsFrame {
    BlocksChanged {
        #[serde(default)]
        upserted: Vec<BlockDto>,
        #[serde(default)]
        deleted_ids: Vec<String>,
    },
    BuffersChanged {
        #[serde(default)]
        upserted: Vec<BufferDto>,
        #[serde(default)]
        deleted_ids: Vec<String>,
    },
    TrashChanged {
        #[serde(default)]
        count: usize,
        #[serde(default)]
        pending_confirm_count: usize,
        #[serde(default)]
        next_shred_ms: Option<i64>,
    },
    ClipChanged {
        #[serde(default)]
        upserted: Vec<ClipItemDto>,
        #[serde(default)]
        deleted_ids: Vec<String>,
        #[serde(default)]
        cleared: bool,
        #[serde(default)]
        watch_enabled: bool,
        #[serde(default)]
        watch_paused: bool,
        #[serde(default)]
        auto_apply_mirror: String,
    },
    VaultHeaderChanged {
        vault_header: VaultHeaderDto,
    },
    SharesChanged,
    SyncStatus {
        #[serde(default)]
        state: String,
        #[serde(default)]
        last_seq: i64,
        #[serde(default)]
        pending_ops: Option<usize>,
        #[serde(default)]
        latest_client_version: Option<String>,
        #[serde(default)]
        min_client_version: Option<String>,
        #[serde(default)]
        update_available: Option<bool>,
        #[serde(default)]
        upgrade_required: Option<bool>,
    },
    UpgradeStatus {
        job: UpgradeJobStatusDto,
    },
    Alert {
        code: String,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        details: Option<serde_json::Value>,
    },
    #[serde(other)]
    Other,
}

// ---------- Buffers CRUD DTOs (`crates/mynote-cli/src/daemon.rs`) ----------

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreateBufferRequest {
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PatchBufferRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_id: Option<String>,
}

pub type DeleteBufferResponse = BufferDto;

// ---------- Clipboard Extended DTOs (`crates/mynote-cli/src/daemon_clip.rs`) ----------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipDeleteScope {
    #[default]
    Local,
    Cloud,
    All,
}

impl ClipDeleteScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Cloud => "cloud",
            Self::All => "all",
        }
    }
}

impl FromStr for ClipDeleteScope {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "local" => Ok(Self::Local),
            "cloud" => Ok(Self::Cloud),
            "all" => Ok(Self::All),
            other => Err(format!(
                "invalid clip scope '{other}'; expected local, cloud, or all"
            )),
        }
    }
}

/// Blob descriptor matching `mynote_core::clip::ClipBlobMetaV1` and `/v1/local/clip/*` metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipBlobMeta {
    pub byte_size: u64,
    #[serde(default)]
    pub sha256_hex: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub thumb_mime: Option<String>,
    #[serde(default)]
    pub thumb_b64: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ClipPruneRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<ClipDeleteScope>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_days: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_latest: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipPruneLocalResultDto {
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub matched_count: usize,
    #[serde(default)]
    pub deleted_count: usize,
    #[serde(default)]
    pub freed_bytes: u64,
    #[serde(default)]
    pub deleted_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipPruneCloudResultDto {
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub matched_count: usize,
    #[serde(default)]
    pub deleted_count: usize,
    #[serde(default)]
    pub freed_bytes: u64,
    #[serde(default)]
    pub quota: Option<CloudClipQuotaDto>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipPruneResponse {
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub matched_count: usize,
    #[serde(default)]
    pub deleted_count: usize,
    #[serde(default)]
    pub freed_bytes: u64,
    #[serde(default)]
    pub local: Option<ClipPruneLocalResultDto>,
    #[serde(default)]
    pub cloud: Option<ClipPruneCloudResultDto>,
    #[serde(default)]
    pub cloud_quota: Option<CloudClipQuotaDto>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipClearResponse {
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub deleted_count: usize,
    #[serde(default)]
    pub local_deleted: usize,
    #[serde(default)]
    pub cloud_deleted: usize,
    #[serde(default)]
    pub freed_bytes: u64,
    #[serde(default)]
    pub cloud_quota: Option<CloudClipQuotaDto>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipDeleteResponse {
    #[serde(default)]
    pub deleted_count: usize,
}

// ---------- Plugins Options & Uninstall DTOs (`crates/mynote-cli/src/daemon_plugins.rs`) ----------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginOptionsResponse {
    pub plugin_id: String,
    #[serde(default)]
    pub schema: Vec<mynote_core::plugin::PluginOptionDef>,
    #[serde(default)]
    pub values: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub effective_values: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub configured_secrets: Vec<String>,
}

/// Redacted secret option input entry matching `PutPluginOptionsBody::secrets` (`BTreeMap<String, String>`).
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginConfigSecretInput {
    pub key: String,
    pub value: String,
}

impl fmt::Debug for PluginConfigSecretInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginConfigSecretInput")
            .field("key", &self.key)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

impl Drop for PluginConfigSecretInput {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

impl PutPluginOptionsRequest {
    pub fn insert_secret(&mut self, secret: PluginConfigSecretInput) {
        self.secrets.insert(secret.key.clone(), secret.value.clone());
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginUninstallResponse {
    pub plugin_id: String,
    #[serde(default)]
    pub removed_dir: String,
    #[serde(default)]
    pub purged_config: bool,
}

// ---------- Devices & Space DTOs (`crates/mynote-cli/src/daemon_devices.rs`) ----------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfoDto {
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub is_current: bool,
    #[serde(default)]
    pub pending_ticket_expires_at_ms: Option<i64>,
    #[serde(default)]
    pub last_pulled_seq: i64,
    #[serde(default)]
    pub last_seen_at_ms: Option<i64>,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub claimed_at_ms: Option<i64>,
    #[serde(default)]
    pub revoked_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceQuotaDto {
    #[serde(default)]
    pub active_devices: usize,
    #[serde(default)]
    pub max_devices: Option<usize>,
    #[serde(default)]
    pub ops_bytes_used: u64,
    #[serde(default)]
    pub ops_bytes_limit: Option<u64>,
    #[serde(default)]
    pub clip_bytes_used: u64,
    #[serde(default)]
    pub clip_bytes_limit: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicesListResponse {
    #[serde(default)]
    pub current_device_id: String,
    #[serde(default)]
    pub space_id: String,
    #[serde(default)]
    pub space_locator: Option<String>,
    #[serde(default)]
    pub has_owner_pk: bool,
    #[serde(default)]
    pub sync_url: Option<String>,
    #[serde(default)]
    pub sync_state: String,
    #[serde(default)]
    pub unclaimed_fresh: bool,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub latest_client_version: Option<String>,
    #[serde(default)]
    pub min_client_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub upgrade_required: bool,
    #[serde(default)]
    pub devices: Vec<DeviceInfoDto>,
    #[serde(default)]
    pub space_quota: Option<SpaceQuotaDto>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceCreateResponse {
    pub space_id: String,
    pub space_locator: String,
    pub device_id: String,
    pub scope: String,
    pub epoch: String,
    pub sync_url: String,
    #[serde(default)]
    pub space_quota: Option<SpaceQuotaDto>,
    #[serde(default)]
    pub recovery_words: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceClaimResponse {
    pub device_id: String,
    pub scope: String,
    pub space_id: String,
    #[serde(default)]
    pub space_locator: Option<String>,
    pub sync_url: String,
    #[serde(default)]
    pub smk_generations: usize,
    #[serde(default)]
    pub backup_file: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceRecoverResponse {
    pub space_id: String,
    pub space_locator: String,
    pub device_id: String,
    pub scope: String,
    pub epoch: String,
    pub sync_url: String,
    #[serde(default)]
    pub unsealed_generations: usize,
    #[serde(default)]
    pub backup_file: Option<String>,
}

// ---------- History Purge, Sync Now & Rekey Blocked Ops (`crates/mynote-cli/src/daemon.rs`) ----------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PurgeHistoryRequest {
    pub confirm_nonce: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_heads: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier2: Option<Tier2RekeyPayload>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteReceiptDto {
    pub block_id: String,
    pub op_id: String,
    #[serde(default)]
    pub head_op_ids: Vec<String>,
    pub buffer_id: String,
    #[serde(default)]
    pub idempotent_replay: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurgeHistoryResponse {
    pub block: BlockDto,
    pub receipt: WriteReceiptDto,
    #[serde(default)]
    pub scheduled_old_key_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySelfCheckDto {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub last_run_ms: i64,
    #[serde(default)]
    pub blocks_missing_key: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncNowResponse {
    #[serde(default)]
    pub sync_state: String,
    #[serde(default)]
    pub epoch: Option<String>,
    #[serde(default)]
    pub last_seq: i64,
    #[serde(default)]
    pub pending_ops: usize,
    #[serde(default)]
    pub blocked_ops: usize,
    #[serde(default)]
    pub clock_skew_ms: i64,
    #[serde(default)]
    pub key_self_check: KeySelfCheckDto,
    #[serde(default)]
    pub trash: TrashSummaryDto,
    #[serde(default)]
    pub recovery_drill_due: bool,
    #[serde(default)]
    pub last_recovery_drill_ms: Option<i64>,
    #[serde(default)]
    pub last_local_backup_ms: Option<i64>,
    #[serde(default)]
    pub latest_client_version: Option<String>,
    #[serde(default)]
    pub min_client_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub upgrade_required: bool,
}

pub type RekeyBlockedOpRequest = Tier2RekeyPayload;

// ---------- Explicit Out-of-Process Upgrade DTOs (`crates/mynote-cli/src/daemon_upgrade.rs`) ----------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeJobStatusDto {
    #[serde(default)]
    pub job_id: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub from_version: String,
    #[serde(default)]
    pub target_version: String,
    #[serde(default)]
    pub started_at_ms: i64,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub finished_at_ms: Option<i64>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub log_path: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

impl UpgradeJobStatusDto {
    pub fn is_active(&self) -> bool {
        matches!(
            self.phase.as_str(),
            "preparing" | "downloading" | "verifying" | "installing" | "restarting"
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeStatusResponse {
    #[serde(default)]
    pub current_version: String,
    #[serde(default)]
    pub latest_client_version: Option<String>,
    #[serde(default)]
    pub min_client_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub upgrade_required: bool,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub arch: String,
    #[serde(default)]
    pub exe_path: String,
    #[serde(default)]
    pub bin_dir: String,
    #[serde(default)]
    pub management: String,
    #[serde(default)]
    pub can_self_upgrade: bool,
    #[serde(default)]
    pub cannot_upgrade_reason: Option<String>,
    #[serde(default)]
    pub recommended_command: String,
    #[serde(default)]
    pub macos_app_present: bool,
    #[serde(default)]
    pub verification_mode: String,
    #[serde(default)]
    pub release_url: String,
    #[serde(default)]
    pub job: Option<UpgradeJobStatusDto>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct UpgradePrepareRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradePrepareResponse {
    pub confirm_nonce: String,
    #[serde(default)]
    pub expires_in_ms: i64,
    #[serde(default)]
    pub expires_at_ms: i64,
    #[serde(default)]
    pub current_version: String,
    #[serde(default)]
    pub target_version: String,
    #[serde(default)]
    pub verification_mode: String,
    #[serde(default)]
    pub bin_dir: String,
    #[serde(default)]
    pub will_restart_daemon: bool,
    #[serde(default)]
    pub will_restart_desktop: bool,
    #[serde(default)]
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UpgradeCommitRequest {
    pub confirm_nonce: String,
}
