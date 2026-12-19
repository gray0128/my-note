use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

pub use mynote_ipc_client::ValidatedTicketUrl;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

pub const SESSION_COOKIE_NAME: &str = "mynote_local_session";

/// Redacted wrapper for the in-memory `mynote_local_session` cookie value.
///
/// Prevents accidental secret leakage in logs, panic payloads, or debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionCookie(String);

impl SessionCookie {
    pub fn new(token: String) -> Self {
        Self(token)
    }

    pub fn header_value(&self) -> String {
        format!("{SESSION_COOKIE_NAME}={}", self.0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SessionCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionCookie([REDACTED])")
    }
}

impl fmt::Display for SessionCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Extract `mynote_local_session=<token>` from HTTP `Set-Cookie` header values.
pub fn extract_session_cookie<'a>(
    set_cookie_values: impl IntoIterator<Item = &'a str>,
) -> Option<SessionCookie> {
    let prefix = format!("{SESSION_COOKIE_NAME}=");
    for raw in set_cookie_values {
        let first_pair = raw.split(';').next()?.trim();
        if let Some(value) = first_pair.strip_prefix(&prefix) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(SessionCookie::new(trimmed.to_string()));
            }
        }
    }
    None
}

// ---------- Wire DTOs aligned with `crates/mynote-cli/src/daemon.rs` & `web/src/types.ts` ----------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockSearchHitDto {
    pub id: String,
    pub buffer_id: String,
    #[serde(default)]
    pub buffer_name: String,
    #[serde(default)]
    pub position: String,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BufferDto {
    pub id: String,
    pub name: String,
    pub position: String,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub block_count: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockVersionDto {
    pub op_id: String,
    #[serde(default)]
    pub hlc: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub is_display: bool,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub key_id: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub mnb1_b64: Option<String>,
    #[serde(default)]
    pub mnw1_b64: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockDto {
    pub id: String,
    pub buffer_id: String,
    #[serde(default)]
    pub buffer_name: Option<String>,
    #[serde(default)]
    pub position: String,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub has_unlocked_concurrent_version: bool,
    #[serde(default)]
    pub public_hint: Option<String>,
    #[serde(default)]
    pub head_op_ids: Vec<String>,
    #[serde(default)]
    pub display_op_id: Option<String>,
    #[serde(default)]
    pub has_conflict: bool,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub versions: Vec<BlockVersionDto>,
    #[serde(default)]
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashSummaryDto {
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub pending_confirm_count: usize,
    #[serde(default)]
    pub next_shred_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatusDto {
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
    pub trash: TrashSummaryDto,
    #[serde(default)]
    pub latest_client_version: Option<String>,
    #[serde(default)]
    pub min_client_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub upgrade_required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultHeaderDto {
    #[serde(rename = "gen")]
    pub header_gen: i64,
    pub blob_b64: String,
    #[serde(default)]
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultHeaderResponse {
    #[serde(default)]
    pub vault_header: Option<VaultHeaderDto>,
    #[serde(default)]
    pub recovery_pk_b64: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedTier2OpDto {
    pub op_id: String,
    pub block_id: String,
    pub buffer_id: String,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub public_hint: Option<String>,
    pub old_key_id: String,
    #[serde(default)]
    pub reason: String,
    pub mnb1_b64: String,
    #[serde(default)]
    pub mnw1_b64: Option<String>,
    #[serde(default)]
    pub head_op_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapResponse {
    pub buffers: Vec<BufferDto>,
    #[serde(default)]
    pub initial_buffer_id: Option<String>,
    pub blocks: Vec<BlockDto>,
    #[serde(default)]
    pub sync_status: SyncStatusDto,
    #[serde(default)]
    pub vault_header: Option<VaultHeaderDto>,
    #[serde(default)]
    pub recovery_pk_b64: Option<String>,
    #[serde(default)]
    pub blocked_tier2_ops: Vec<BlockedTier2OpDto>,
    #[serde(default)]
    pub trash_count: usize,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub daemon_version: Option<String>,
    #[serde(default)]
    pub device_revoked_at_ms: Option<i64>,
    #[serde(default)]
    pub latest_client_version: Option<String>,
    #[serde(default)]
    pub min_client_version: Option<String>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub upgrade_required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub hint: Option<String>,
    #[serde(default)]
    pub retryable: Option<bool>,
    #[serde(default)]
    pub details: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ApiEnvelope<T> {
    pub ok: bool,
    pub data: Option<T>,
    pub error: Option<ApiErrorBody>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CreateBlockRequest {
    pub buffer_id: String,
    pub lang: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnb1_b64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnw1_b64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
}

impl CreateBlockRequest {
    pub fn tier1(buffer_id: String, lang: String, content: String) -> Self {
        Self {
            buffer_id,
            lang,
            content: Some(content),
            after_id: None,
            block_id: None,
            op_id: None,
            key_id: None,
            mnb1_b64: None,
            mnw1_b64: None,
            public_hint: None,
            actor: Some("human".to_string()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PatchBlockRequest {
    pub expected_heads: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnb1_b64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnw1_b64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ResolveBlockRequest {
    pub expected_heads: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_op_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnb1_b64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnw1_b64: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LockBlockRequest {
    pub expected_heads: Vec<String>,
    pub op_id: String,
    pub key_id: String,
    pub mnb1_b64: String,
    pub mnw1_b64: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_hint: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnlockBlockRequest {
    pub expected_heads: Vec<String>,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default)]
    pub shred_old_key: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct PutVaultHeaderRequest {
    #[serde(rename = "gen")]
    pub header_gen: i64,
    pub blob_b64: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tier2RekeyPayload {
    pub op_id: String,
    pub key_id: String,
    pub mnb1_b64: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mnw1_b64: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct TrashTier2BlobDto {
    pub op_id: String,
    pub key_id: String,
    pub mnb1_b64: String,
    pub mnw1_b64: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct TrashActionPrepareRequest {
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grace_ms: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TrashActionPrepareResponse {
    pub confirm_nonce: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub key_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct TrashActionCommitRequest {
    pub confirm_nonce: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_heads: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier2: Option<Tier2RekeyPayload>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginDiagnosticDto {
    #[serde(default)]
    pub plugin_id: Option<String>,
    #[serde(default)]
    pub manifest_path: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub message: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ReactorPluginStatsDto {
    #[serde(default)]
    pub invocations: usize,
    #[serde(default)]
    pub rate_limited: usize,
    #[serde(default)]
    pub last_error_code: Option<String>,
    #[serde(default)]
    pub last_error_message: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginSummaryDto {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    pub runtime: String,
    #[serde(default)]
    pub tier2_capable: bool,
    #[serde(default)]
    pub slots: Vec<mynote_core::plugin::PluginSlot>,
    #[serde(default)]
    pub contributes: mynote_core::plugin::PluginContributes,
    #[serde(default)]
    pub options: Vec<mynote_core::plugin::PluginOptionDef>,
    #[serde(default)]
    pub configured_secrets: Vec<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub plugin_dir: Option<String>,
    #[serde(default)]
    pub wasm_size_bytes: Option<u64>,
    #[serde(default)]
    pub memory_limit_bytes: Option<u32>,
    #[serde(default)]
    pub status: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginDiscoveryReportDto {
    #[serde(default)]
    pub plugins_dir: Option<String>,
    #[serde(default)]
    pub plugins: Vec<PluginSummaryDto>,
    #[serde(default)]
    pub errors: Vec<PluginDiagnosticDto>,
    #[serde(default)]
    pub reactor_stats: std::collections::BTreeMap<String, ReactorPluginStatsDto>,
}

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
            other => Err(format!("invalid clip scope '{other}'; expected local, cloud, or all")),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_input_redacts_debug_and_parses_real_payloads() {
        let secret = PluginConfigSecretInput {
            key: "api_token".to_string(),
            value: "sk-live-canary-999".to_string(),
        };
        let dbg = format!("{secret:?}");
        assert!(!dbg.contains("sk-live-canary-999"));
        assert!(dbg.contains("[REDACTED]"));

        let mut req = PutPluginOptionsRequest::default();
        req.insert_secret(secret);
        assert_eq!(
            req.secrets.get("api_token").map(String::as_str),
            Some("sk-live-canary-999")
        );

        let devices_json = serde_json::json!({
            "current_device_id": "01JDEV",
            "space_id": "01JSPACE",
            "space_locator": "loc-1",
            "has_owner_pk": true,
            "sync_url": "https://sync.example",
            "sync_state": "synced",
            "unclaimed_fresh": false,
            "platform": "macos",
            "latest_client_version": "0.7.2",
            "min_client_version": "0.7.0",
            "update_available": false,
            "upgrade_required": false,
            "devices": [{
                "device_id": "01JDEV",
                "device_name": "MacMini",
                "scope": "read-write",
                "status": "active",
                "online": true,
                "is_current": true,
                "pending_ticket_expires_at_ms": null,
                "last_pulled_seq": 42,
                "last_seen_at_ms": 1700000000000i64,
                "created_at_ms": 1700000000000i64,
                "claimed_at_ms": 1700000000000i64,
                "revoked_at_ms": null
            }],
            "space_quota": {
                "active_devices": 1,
                "max_devices": 5,
                "ops_bytes_used": 1024,
                "ops_bytes_limit": 1048576,
                "clip_bytes_used": 256,
                "clip_bytes_limit": 65536
            }
        });
        let parsed: DevicesListResponse = serde_json::from_value(devices_json).unwrap();
        assert_eq!(parsed.devices.len(), 1);
        assert_eq!(parsed.space_quota.unwrap().active_devices, 1);

        let prune_req = ClipPruneRequest {
            scope: Some(ClipDeleteScope::All),
            before_days: Some(7),
            dry_run: true,
            ..Default::default()
        };
        let prune_val = serde_json::to_value(&prune_req).unwrap();
        assert_eq!(prune_val["scope"], "all");
        assert_eq!(prune_val["before_days"], 7);
        assert_eq!(prune_val["dry_run"], true);
    }
}
