use std::collections::BTreeMap;

use mynote_core::share::{
    ShareDriverKind, ShareGatewayUploadBundle, ShareLifecycleStatus, ShareProtectionMode, ShareStorageBackend,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareTargetConfigDto {
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub storage_backend: ShareStorageBackend,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ShareTargetDto {
    pub profile_id: String,
    pub driver_kind: ShareDriverKind,
    pub label: String,
    #[serde(default)]
    pub config: ShareTargetConfigDto,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub has_publish_token: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BlockShareDto {
    pub share_id: String,
    pub block_id: String,
    pub buffer_id: String,
    pub lang: String,
    pub title_preview: String,
    pub protection_mode: ShareProtectionMode,
    pub driver_kind: ShareDriverKind,
    pub profile_id: String,
    pub public_url: String,
    #[serde(default)]
    pub storage_backend: String,
    #[serde(default)]
    pub object_key: String,
    #[serde(default = "default_rev")]
    pub revision: u32,
    #[serde(default)]
    pub theme: String,
    pub server_enforced_ttl: bool,
    pub max_views: Option<u32>,
    pub created_at_ms: i64,
    #[serde(default)]
    pub updated_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub revoked_at_ms: Option<i64>,
    pub status: ShareLifecycleStatus,
    pub content_sha256: String,
    pub last_error: Option<String>,
}

const fn default_rev() -> u32 {
    1
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SharesSnapshotDto {
    #[serde(default)]
    pub shares: Vec<BlockShareDto>,
    #[serde(default)]
    pub targets: Vec<ShareTargetDto>,
    #[serde(default)]
    pub active_counts_by_block: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CreateShareClientRequest {
    pub block_id: String,
    pub buffer_id: String,
    pub lang: String,
    pub title_preview: String,
    pub mode: String,
    pub ttl: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_views: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_backend: Option<String>,
    pub theme: String,
    pub share_id: String,
    pub gateway_bundle: ShareGatewayUploadBundle,
    pub content_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub master_key_b64u: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SyncShareClientRequest {
    pub title_preview: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_backend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    pub gateway_bundle: ShareGatewayUploadBundle,
    pub content_sha256: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ShareCreateReceiptDto {
    pub share: BlockShareDto,
    #[serde(default)]
    pub share_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ShareSyncContextDto {
    pub share: BlockShareDto,
    #[serde(default)]
    pub master_key_b64u: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UpsertShareTargetRequest {
    pub label: String,
    pub config: ShareTargetConfigDto,
    pub is_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_token: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ShareSweepResponseDto {
    #[serde(default)]
    pub swept: usize,
    #[serde(default)]
    pub failed: usize,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DestroyAllSharesResponseDto {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub destroyed_count: usize,
    #[serde(default)]
    pub local_revoked: usize,
}
