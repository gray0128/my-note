//! Cloudflare-first 3-plane Block Share HTTP client (`cloud-share` Worker API).
//!
//! Security rules:
//! - Strictly `reqwest::redirect::Policy::none()` (anti-302 / captive-portal guard).
//! - Requires `https://` endpoints (except `http://localhost` / `http://127.0.0.1` for local tests).
//! - `api_token` (Worker `SHARE_PUBLISH_TOKEN`), per-share `manage_token`, and per-share `master_key`
//!   live exclusively in OS credential storage (`mynote-store`).

use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::share::{ShareGatewayUploadBundle, ShareStorageBackend};
use mynote_store::{share_driver_secret_key, LocalStore, ShareDriverProfileRecord};
use reqwest::header::AUTHORIZATION;
use reqwest::redirect::Policy as RedirectPolicy;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;
use zeroize::Zeroizing;

pub const SHARE_HTTP_TIMEOUT_SECS: u64 = 20;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ShareTargetConfig {
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub storage_backend: ShareStorageBackend,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RevocationHandle {
    pub profile_id: String,
    pub endpoint: String,
    pub share_id: String,
    pub storage_backend: String,
    pub object_key: String,
    pub manage_token_secret_key: String,
}

#[derive(Clone, Debug)]
pub struct CloudflarePublishReceipt {
    pub public_url: String,
    pub storage_backend: String,
    pub object_key: String,
    pub revision: u32,
    pub updated_at_ms: i64,
    pub manage_token: Option<Zeroizing<String>>,
    pub revocation_handle: RevocationHandle,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudflareSyncReceipt {
    pub public_url: String,
    pub storage_backend: String,
    pub object_key: String,
    pub revision: u32,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudflareShareInfo {
    pub status: String,
    pub mode: String,
    pub storage_backend: String,
    pub object_key: String,
    pub revision: u32,
    pub views: u64,
    pub max_views: Option<u32>,
    pub expires_at_ms: Option<i64>,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudflareHealthInfo {
    pub ok: bool,
    pub default_backend: String,
    pub available_backends: Vec<String>,
    pub active_shares: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudflareDestroyAllResult {
    pub ok: bool,
    pub destroyed_count: usize,
    pub failed: Vec<serde_json::Value>,
}

pub fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn build_http_client() -> Result<reqwest::Client, CoreError> {
    reqwest::Client::builder()
        .redirect(RedirectPolicy::none())
        .timeout(Duration::from_secs(SHARE_HTTP_TIMEOUT_SECS))
        .build()
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed creating HTTP client: {e}"),
                "Check TLS/network runtime configuration",
            )
        })
}

pub fn validate_share_endpoint(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let url = Url::parse(trimmed).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid Cloudflare Share endpoint '{raw}': {e}"),
            "Provide an https:// URL such as https://share.example.com",
        )
    })?;
    let host = url.host_str().unwrap_or("");
    let is_loopback = host == "localhost" || host == "127.0.0.1";
    if url.scheme() != "https" && !(url.scheme() == "http" && is_loopback) {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "Cloudflare Share endpoint must use https:// (got '{}')",
                url.scheme()
            ),
            "Use an https:// custom domain bound to your cloud-share Worker",
        ));
    }
    if url.fragment().is_some() || url.query().is_some() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "Cloudflare Share endpoint must not contain query strings or URL fragments",
            "Use the bare origin such as https://share.example.com",
        ));
    }
    Ok(trimmed.to_string())
}

pub fn load_target_config(rec: &ShareDriverProfileRecord) -> Result<ShareTargetConfig, CoreError> {
    serde_json::from_str(&rec.config_json).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("invalid share target config JSON: {e}"),
            "Re-save the Cloudflare Share target configuration",
        )
    })
}

pub fn load_target_token(store: &LocalStore, profile_id: &str) -> Option<Zeroizing<String>> {
    store
        .load_share_secret(&share_driver_secret_key(profile_id, "api_token"))
        .ok()
        .flatten()
}

pub fn save_target_token(store: &LocalStore, profile_id: &str, token: &str) -> Result<(), CoreError> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    store.save_share_secret(&share_driver_secret_key(profile_id, "api_token"), trimmed)
}

fn require_token(token: Option<&str>) -> Result<&str, CoreError> {
    token.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            "missing Cloudflare Share publish token (SHARE_PUBLISH_TOKEN)",
            "Configure the publish token in OS Keyring via 'mynote share target set --token-stdin'",
        )
    })
}

fn extract_remote_error(status: reqwest::StatusCode, text: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(text) {
        if let Some(msg) = v
            .get("error")
            .and_then(|e| e.get("message").or(Some(e)))
            .and_then(|m| m.as_str())
        {
            return format!("HTTP {}: {msg}", status.as_u16());
        }
    }
    format!("HTTP {}: {}", status.as_u16(), text.trim())
}

pub async fn publish_to_cloudflare(
    profile: &ShareDriverProfileRecord,
    publish_token: Option<&str>,
    bundle: &ShareGatewayUploadBundle,
    requested_storage: Option<ShareStorageBackend>,
    manage_token_secret_key: String,
) -> Result<CloudflarePublishReceipt, CoreError> {
    let cfg = load_target_config(profile)?;
    let endpoint = validate_share_endpoint(&cfg.endpoint)?;
    let tok = require_token(publish_token)?;
    let client = build_http_client()?;

    let mut payload = serde_json::to_value(bundle).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("serialize bundle: {e}"),
            "Retry publish",
        )
    })?;
    let eff_storage = requested_storage.unwrap_or(cfg.storage_backend).api_value();
    if let Some(obj) = payload.as_object_mut() {
        match eff_storage {
            Some(s) => {
                obj.insert(
                    "storage_backend".to_string(),
                    serde_json::Value::String(s.to_string()),
                );
            }
            None => {
                obj.remove("storage_backend");
            }
        }
    }

    let url = format!("{endpoint}/v1/shares");
    let resp = client
        .post(&url)
        .header(AUTHORIZATION, format!("Bearer {tok}"))
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed connecting to Cloudflare Share Worker '{endpoint}': {e}"),
                "Check endpoint URL and network connectivity",
            )
        })?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!(
                "Cloudflare Share publish failed ({})",
                extract_remote_error(status, &text)
            ),
            "Verify SHARE_PUBLISH_TOKEN and Worker storage bindings",
        ));
    }
    let val: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("invalid JSON response from Cloudflare Share Worker: {e}"),
            "Check deployed cloud-share Worker version",
        )
    })?;
    let public_url = val
        .get("public_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::IntegrityError,
                "Cloudflare Share Worker response missing public_url",
                "Check deployed cloud-share Worker version",
            )
        })?
        .to_string();
    let storage_backend = val
        .get("storage_backend")
        .and_then(|v| v.as_str())
        .unwrap_or("cf_r2")
        .to_string();
    let object_key = val
        .get("object_key")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let revision = val.get("revision").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
    let updated_at_ms = val
        .get("updated_at_ms")
        .and_then(|v| v.as_i64())
        .unwrap_or_else(now_epoch_ms);
    let manage_token = val
        .get("manage_token")
        .and_then(|v| v.as_str())
        .map(|s| Zeroizing::new(s.to_string()));

    Ok(CloudflarePublishReceipt {
        public_url,
        storage_backend: storage_backend.clone(),
        object_key: object_key.clone(),
        revision,
        updated_at_ms,
        manage_token,
        revocation_handle: RevocationHandle {
            profile_id: profile.profile_id.clone(),
            endpoint,
            share_id: bundle.share_id.clone(),
            storage_backend,
            object_key,
            manage_token_secret_key,
        },
    })
}

pub async fn resync_on_cloudflare(
    handle: &RevocationHandle,
    publish_token: Option<&str>,
    manage_token: Option<&str>,
    bundle: &ShareGatewayUploadBundle,
    requested_storage: Option<ShareStorageBackend>,
) -> Result<CloudflareSyncReceipt, CoreError> {
    let endpoint = validate_share_endpoint(&handle.endpoint)?;
    let client = build_http_client()?;
    let url = format!("{endpoint}/v1/shares/{}", handle.share_id);

    let mut payload = serde_json::to_value(bundle).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("serialize sync bundle: {e}"),
            "Retry sync",
        )
    })?;
    if let Some(obj) = payload.as_object_mut() {
        match requested_storage.and_then(|s| s.api_value()) {
            Some(s) => {
                obj.insert(
                    "storage_backend".to_string(),
                    serde_json::Value::String(s.to_string()),
                );
            }
            None => {
                obj.remove("storage_backend");
            }
        }
    }

    let mut req = client.put(&url).json(&payload);
    if let Some(mtok) = manage_token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.header("x-share-manage-token", mtok);
    } else if let Some(ptok) = publish_token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.header(AUTHORIZATION, format!("Bearer {ptok}"));
    } else {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "missing manage token and publish token for share sync",
            "Reconfigure Cloudflare Share publish token",
        ));
    }

    let resp = req.send().await.map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed syncing share '{}' to Cloudflare: {e}", handle.share_id),
            "Check network connectivity and endpoint",
        )
    })?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!(
                "Cloudflare Share sync failed ({})",
                extract_remote_error(status, &text)
            ),
            "Verify the share has not expired or been revoked",
        ));
    }
    let val: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("invalid sync JSON: {e}"),
            "Retry sync",
        )
    })?;
    Ok(CloudflareSyncReceipt {
        public_url: val
            .get("public_url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        storage_backend: val
            .get("storage_backend")
            .and_then(|v| v.as_str())
            .unwrap_or(&handle.storage_backend)
            .to_string(),
        object_key: val
            .get("object_key")
            .and_then(|v| v.as_str())
            .unwrap_or(&handle.object_key)
            .to_string(),
        revision: val
            .get("revision")
            .and_then(|v| v.as_u64())
            .unwrap_or(bundle.revision as u64) as u32,
        updated_at_ms: val
            .get("updated_at_ms")
            .and_then(|v| v.as_i64())
            .unwrap_or_else(now_epoch_ms),
    })
}

pub async fn revoke_on_cloudflare(
    handle: &RevocationHandle,
    publish_token: Option<&str>,
    manage_token: Option<&str>,
) -> Result<(), CoreError> {
    let endpoint = validate_share_endpoint(&handle.endpoint)?;
    let client = build_http_client()?;
    let url = format!("{endpoint}/v1/shares/{}", handle.share_id);

    let mut req = client.delete(&url);
    if let Some(mtok) = manage_token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.header("x-share-manage-token", mtok);
    } else if let Some(ptok) = publish_token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.header(AUTHORIZATION, format!("Bearer {ptok}"));
    } else {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "missing manage token and publish token for share revocation",
            "Reconfigure Cloudflare Share publish token to revoke remote objects",
        ));
    }

    let resp = req.send().await.map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed revoking share '{}' on Cloudflare: {e}", handle.share_id),
            "Record remains in revoking state for retry",
        )
    })?;
    let status = resp.status();
    if status.is_success() || status.as_u16() == 404 || status.as_u16() == 410 {
        return Ok(());
    }
    let text = resp.text().await.unwrap_or_default();
    Err(CoreError::new(
        ErrorCode::IntegrityError,
        format!(
            "Cloudflare Share revoke failed ({})",
            extract_remote_error(status, &text)
        ),
        "Record remains in revoking state for retry",
    ))
}

pub async fn destroy_all_on_cloudflare(
    profile: &ShareDriverProfileRecord,
    publish_token: Option<&str>,
) -> Result<CloudflareDestroyAllResult, CoreError> {
    let cfg = load_target_config(profile)?;
    let endpoint = validate_share_endpoint(&cfg.endpoint)?;
    let tok = require_token(publish_token)?;
    let client = build_http_client()?;
    let resp = client
        .delete(format!("{endpoint}/v1/shares"))
        .header(AUTHORIZATION, format!("Bearer {tok}"))
        .send()
        .await
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed destroying all shares on '{endpoint}': {e}"),
                "Check endpoint connectivity and retry",
            )
        })?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let val: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({}));
    if !status.is_success() && status.as_u16() != 502 {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!(
                "Cloudflare destroy-all failed ({})",
                extract_remote_error(status, &text)
            ),
            "Verify SHARE_PUBLISH_TOKEN and Worker health",
        ));
    }
    Ok(CloudflareDestroyAllResult {
        ok: val
            .get("ok")
            .and_then(|v| v.as_bool())
            .unwrap_or(status.is_success()),
        destroyed_count: val.get("destroyed_count").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
        failed: val
            .get("failed")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default(),
    })
}

pub async fn fetch_cloudflare_share_info(
    handle: &RevocationHandle,
    publish_token: Option<&str>,
    manage_token: Option<&str>,
) -> Result<Option<CloudflareShareInfo>, CoreError> {
    let endpoint = validate_share_endpoint(&handle.endpoint)?;
    let client = build_http_client()?;
    let mut req = client.get(format!("{endpoint}/v1/shares/{}/info", handle.share_id));
    if let Some(mtok) = manage_token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.header("x-share-manage-token", mtok);
    } else if let Some(ptok) = publish_token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.header(AUTHORIZATION, format!("Bearer {ptok}"));
    } else {
        return Ok(None);
    }
    let resp = req.send().await.map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed fetching share info: {e}"),
            "Retry",
        )
    })?;
    if resp.status().as_u16() == 404 || resp.status().as_u16() == 410 {
        return Ok(None);
    }
    if !resp.status().is_success() {
        return Ok(None);
    }
    let val: serde_json::Value = resp.json().await.map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("invalid share info JSON: {e}"),
            "Retry",
        )
    })?;
    Ok(Some(CloudflareShareInfo {
        status: val
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("active")
            .to_string(),
        mode: val
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("secret_link")
            .to_string(),
        storage_backend: val
            .get("storage_backend")
            .and_then(|v| v.as_str())
            .unwrap_or(&handle.storage_backend)
            .to_string(),
        object_key: val
            .get("object_key")
            .and_then(|v| v.as_str())
            .unwrap_or(&handle.object_key)
            .to_string(),
        revision: val.get("revision").and_then(|v| v.as_u64()).unwrap_or(1) as u32,
        views: val.get("views").and_then(|v| v.as_u64()).unwrap_or(0),
        max_views: val.get("max_views").and_then(|v| v.as_u64()).map(|n| n as u32),
        expires_at_ms: val.get("expires_at_ms").and_then(|v| v.as_i64()),
        updated_at_ms: val.get("updated_at_ms").and_then(|v| v.as_i64()).unwrap_or(0),
    }))
}

pub async fn probe_cloudflare_share_health(
    profile: &ShareDriverProfileRecord,
    publish_token: Option<&str>,
) -> Result<CloudflareHealthInfo, CoreError> {
    let cfg = load_target_config(profile)?;
    let endpoint = validate_share_endpoint(&cfg.endpoint)?;
    let tok = require_token(publish_token)?;
    let client = build_http_client()?;
    let resp = client
        .get(format!("{endpoint}/v1/shares/health"))
        .header(AUTHORIZATION, format!("Bearer {tok}"))
        .send()
        .await
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed reaching Cloudflare Share Worker '{endpoint}': {e}"),
                "Check endpoint URL and network connectivity",
            )
        })?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!("health check failed ({})", extract_remote_error(status, &text)),
            "Verify SHARE_PUBLISH_TOKEN matches the deployed cloud-share Worker",
        ));
    }
    let val: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("invalid health JSON: {e}"),
            "Retry",
        )
    })?;
    Ok(CloudflareHealthInfo {
        ok: val.get("ok").and_then(|v| v.as_bool()).unwrap_or(true),
        default_backend: val
            .get("default_backend")
            .and_then(|v| v.as_str())
            .unwrap_or("cf_r2")
            .to_string(),
        available_backends: val
            .get("available_backends")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        active_shares: val.get("active_shares").and_then(|v| v.as_u64()).unwrap_or(0),
    })
}
