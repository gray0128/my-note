use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

pub use mynote_ipc_client::ValidatedTicketUrl;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

mod clip_and_admin;
pub use clip_and_admin::*;
mod share;
pub use share::*;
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
