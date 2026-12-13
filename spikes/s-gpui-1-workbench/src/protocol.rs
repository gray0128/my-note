use std::fmt;

use serde::{Deserialize, Serialize};
use url::Url;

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

/// Strictly validated one-time ticket exchange URL returned by IPC `OpenTicket`.
///
/// Enforces `SEC-05`: `http` scheme, `localhost` host only (rejects `127.0.0.1` / `[::1]`),
/// explicit port, exact `/v1/local/auth/exchange` path, and non-empty `ticket` parameter.
#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedTicketUrl {
    port: u16,
    ticket: String,
    raw_url: String,
}

impl ValidatedTicketUrl {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let parsed = Url::parse(raw.trim()).map_err(|_| "无效的票据 URL 格式".to_string())?;
        if parsed.scheme() != "http" {
            return Err(format!("票据 URL 仅允许 http 协议，收到 {}", parsed.scheme()));
        }
        // Strict host check: MUST be literal `localhost`, never `127.0.0.1` or `[::1]`.
        if parsed.host_str() != Some("localhost") {
            return Err("票据 URL 主机必须严格为 localhost".to_string());
        }
        let Some(port) = parsed.port() else {
            return Err("票据 URL 缺少显式端口".to_string());
        };
        if parsed.path() != "/v1/local/auth/exchange" {
            return Err(format!(
                "票据 URL 路径非法（仅允许 /v1/local/auth/exchange，收到 {}）",
                parsed.path()
            ));
        }
        if parsed.username() != "" || parsed.password().is_some() {
            return Err("票据 URL 禁止包含 userinfo".to_string());
        }
        let ticket = parsed
            .query_pairs()
            .find_map(|(k, v)| (k == "ticket" && !v.trim().is_empty()).then(|| v.into_owned()))
            .ok_or_else(|| "票据 URL 缺少 ticket 参数".to_string())?;

        Ok(Self {
            port,
            ticket,
            raw_url: format!("http://localhost:{port}/v1/local/auth/exchange?ticket={}", parsed.query_pairs().find(|(k, _)| k == "ticket").unwrap().1),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn host_header(&self) -> String {
        format!("localhost:{}", self.port)
    }

    pub fn origin_header(&self) -> String {
        format!("http://localhost:{}", self.port)
    }

    pub fn exchange_url(&self) -> &str {
        &self.raw_url
    }

    pub fn ticket_len(&self) -> usize {
        self.ticket.len()
    }
}

impl fmt::Debug for ValidatedTicketUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatedTicketUrl")
            .field("port", &self.port)
            .field("ticket", &"[REDACTED]")
            .finish()
    }
}

impl fmt::Display for ValidatedTicketUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "http://localhost:{}/v1/local/auth/exchange?ticket=[REDACTED]",
            self.port
        )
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

#[derive(Clone, Debug, Deserialize)]
pub struct PluginSummaryDto {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    pub runtime: String,
    pub tier2_capable: bool,
    #[serde(default)]
    pub slots: Vec<mynote_core::plugin::PluginSlot>,
    #[serde(default)]
    pub memory_limit_bytes: Option<u32>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PluginDiscoveryReportDto {
    #[serde(default)]
    pub plugins: Vec<PluginSummaryDto>,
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
