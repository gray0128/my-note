//! Daemon PicList bridge (`/v1/local/piclist/{config,upload,image}`):
//! - Markdown-only (`markdown` / `md`) paste, drag-and-drop, and native OS clipboard image upload
//!   to a user-configured PicList HTTP Server (`http://192.168.31.254:36677/upload` by default)
//!   with zero local SQLite / `clip_cache` / disk image backups.
//! - Hard `SEC-03` / `SEC-10` Tier 2 guard: refuses locked Vault blocks (`423 BLOCK_LOCKED`).
//! - Hard `SEC-06` / `SEC-09` image rendering proxy: serves `GET /v1/local/piclist/image?url=...`
//!   exclusively for allowlisted PicList / CDN hosts (`endpoint` host + `trusted_image_hosts` +
//!   upload-discovered `known_image_hosts`), verifies raster magic bytes (`PNG`/`JPEG`/`WebP`/`GIF`,
//!   banning `SVG`), and caches in a bounded `<= 32 MiB` RAM-only LRU (zero disk writes).

use crate::clipboard::{detect_image_mime_from_bytes_and_path, ClipboardPayload, ReadClipboardResult};
use crate::daemon::{core_err_to_response, ok_json, DaemonState};
use axum::extract::{Query, State};
use axum::http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, LOCATION, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use futures_util::StreamExt;
use mynote_core::error::{CoreError, ErrorCode};
use reqwest::redirect::Policy as RedirectPolicy;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use url::Url;
use zeroize::{Zeroize, Zeroizing};

pub const DEFAULT_PICLIST_ENDPOINT: &str = "http://192.168.31.254:36677/upload";
pub const PICLIST_MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const PICLIST_RAM_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
const PICLIST_RAM_CACHE_MAX_ENTRIES: usize = 96;
const PICLIST_STATE_SCHEMA_V1: u32 = 1;
const PICLIST_MAX_KNOWN_HOSTS: usize = 128;
const PICLIST_MAX_REDIRECTS: usize = 3;

#[derive(Clone, Debug, Serialize)]
pub struct PiclistConfigViewDto {
    pub installed: bool,
    pub endpoint: String,
    pub auto_upload_paste: bool,
    pub trusted_image_hosts: Vec<String>,
    pub picbed: String,
    pub config_name: String,
    pub server_key_configured: bool,
}

#[derive(Clone, Debug)]
struct EffectivePiclistConfig {
    installed: bool,
    upload_url: String,
    endpoint_host_port: String,
    server_key: Zeroizing<String>,
    picbed: String,
    config_name: String,
    auto_upload_paste: bool,
    trusted_image_hosts: Vec<String>,
    timeout_sec: u64,
    data_dir: PathBuf,
}

#[derive(Default, Deserialize)]
pub(crate) struct PiclistUploadBody {
    pub block_id: Option<String>,
    pub lang: Option<String>,
    pub filename: Option<String>,
    pub mime: Option<String>,
    pub data_b64: Option<String>,
    #[serde(default)]
    pub from_system_clipboard: bool,
}

impl Drop for PiclistUploadBody {
    fn drop(&mut self) {
        if let Some(ref mut b64) = self.data_b64 {
            b64.zeroize();
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct PiclistImageQuery {
    pub url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedPiclistState {
    #[serde(default = "default_state_schema")]
    schema_version: u32,
    #[serde(default)]
    known_image_hosts: Vec<String>,
    #[serde(default)]
    total_uploaded: u64,
}

fn default_state_schema() -> u32 {
    PICLIST_STATE_SCHEMA_V1
}

#[derive(Clone)]
struct CachedProxyImage {
    key: (PathBuf, String),
    mime: &'static str,
    bytes: Arc<Vec<u8>>,
}

#[derive(Default)]
struct PiclistRamLruCache {
    entries: VecDeque<CachedProxyImage>,
    total_bytes: usize,
}

impl PiclistRamLruCache {
    fn get(&mut self, data_dir: &Path, url: &str) -> Option<(&'static str, Arc<Vec<u8>>)> {
        let pos = self
            .entries
            .iter()
            .position(|e| e.key.0 == data_dir && e.key.1 == url)?;
        let item = self.entries.remove(pos)?;
        let out = (item.mime, item.bytes.clone());
        self.entries.push_back(item);
        Some(out)
    }

    fn insert(&mut self, data_dir: PathBuf, url: String, mime: &'static str, bytes: Arc<Vec<u8>>) {
        if bytes.is_empty() || bytes.len() > PICLIST_RAM_CACHE_MAX_BYTES / 2 {
            return;
        }
        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.key.0 == data_dir && e.key.1 == url)
        {
            if let Some(removed) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes.len());
            }
        }
        while self.entries.len() >= PICLIST_RAM_CACHE_MAX_ENTRIES
            || self.total_bytes.saturating_add(bytes.len()) > PICLIST_RAM_CACHE_MAX_BYTES
        {
            let Some(evicted) = self.entries.pop_front() else {
                self.total_bytes = 0;
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes.len());
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes.len());
        self.entries.push_back(CachedProxyImage {
            key: (data_dir, url),
            mime,
            bytes,
        });
    }
}

static PICLIST_IMAGE_CACHE: OnceLock<Mutex<PiclistRamLruCache>> = OnceLock::new();

fn image_ram_cache() -> &'static Mutex<PiclistRamLruCache> {
    PICLIST_IMAGE_CACHE.get_or_init(|| Mutex::new(PiclistRamLruCache::default()))
}

fn is_markdown_lang(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "markdown" | "md")
}

fn scrub_secret(msg: &str, secret: &str) -> String {
    if msg.is_empty() || secret.is_empty() {
        return msg.to_string();
    }
    let mut out = msg.replace(secret, "***");
    let encoded: String = url::form_urlencoded::byte_serialize(secret.as_bytes()).collect();
    if !encoded.is_empty() {
        out = out.replace(&encoded, "***");
    }
    out
}

pub(crate) fn format_url_host_tokens(parsed: &Url) -> Option<(String, String)> {
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host_raw = parsed
        .host_str()?
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host_raw.is_empty() {
        return None;
    }
    let host_only = host_raw.trim_start_matches('[').trim_end_matches(']').to_string();
    let bracketed = if host_only.contains(':') {
        format!("[{host_only}]")
    } else {
        host_only.clone()
    };
    let host_port = match parsed.port() {
        Some(p) => format!("{bracketed}:{p}"),
        None => bracketed,
    };
    Some((host_only, host_port))
}

pub(crate) fn normalize_piclist_upload_endpoint(raw: &str) -> Result<(String, String), CoreError> {
    let trimmed = raw.trim();
    let candidate = if trimmed.is_empty() {
        DEFAULT_PICLIST_ENDPOINT
    } else {
        trimmed
    };
    if candidate.chars().any(|c| c.is_control()) {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "PicList endpoint contains forbidden control characters",
            "Configure a valid http:// or https:// PicList /upload URL",
        ));
    }
    let mut parsed = Url::parse(candidate).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid PicList endpoint URL: {e}"),
            "Configure a valid http:// or https:// PicList /upload URL",
        )
    })?;
    let Some((_host_only, host_port)) = format_url_host_tokens(&parsed) else {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "PicList endpoint must use http:// or https:// without embedded userinfo credentials",
            "Store PicList authentication keys in the 'server_key' secret option instead of the URL",
        ));
    };
    if parsed.path().is_empty() || parsed.path() == "/" {
        parsed.set_path("/upload");
    }
    parsed.set_fragment(None);
    Ok((parsed.to_string(), host_port))
}

pub(crate) fn parse_host_patterns_csv(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in raw.split([',', ';', ' ', '\t', '\r', '\n']) {
        let mut item = token.trim().trim_end_matches('.').to_ascii_lowercase();
        if item.is_empty() {
            continue;
        }
        if item.contains("://") {
            if let Ok(u) = Url::parse(&item) {
                if let Some((_, hp)) = format_url_host_tokens(&u) {
                    item = hp;
                }
            }
        }
        let clean = item.trim_end_matches('/').to_string();
        if !clean.is_empty() && !out.contains(&clean) {
            out.push(clean);
        }
    }
    out
}

pub(crate) fn host_matches_pattern(host_only: &str, host_port: &str, pattern: &str) -> bool {
    let pat = pattern.trim().trim_end_matches(['.', '/']).to_ascii_lowercase();
    if pat.is_empty() {
        return false;
    }
    if let Some(suffix) = pat.strip_prefix("*.") {
        return !suffix.is_empty() && (host_only == suffix || host_only.ends_with(&format!(".{suffix}")));
    }
    if pat.contains(':') && !pat.ends_with(']') {
        return host_port == pat;
    }
    host_only == pat || host_port == pat
}

pub(crate) fn is_url_trusted_by_patterns(parsed: &Url, patterns: &[String]) -> bool {
    let path_lower = parsed.path().to_ascii_lowercase();
    if path_lower.ends_with(".svg") || path_lower.ends_with(".svgz") {
        return false;
    }
    let Some((host_only, host_port)) = format_url_host_tokens(parsed) else {
        return false;
    };
    patterns
        .iter()
        .any(|pat| host_matches_pattern(&host_only, &host_port, pat))
}

fn piclist_state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("plugin_state").join("piclist.json")
}

fn load_known_image_hosts(data_dir: &Path) -> Vec<String> {
    let path = piclist_state_path(data_dir);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Vec::new();
    }
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<PersistedPiclistState>(&raw) else {
        return Vec::new();
    };
    dedup_bounded_hosts(parsed.known_image_hosts)
}

fn dedup_bounded_hosts(raw_hosts: Vec<String>) -> Vec<String> {
    let mut rev = Vec::new();
    for item in raw_hosts.into_iter().rev() {
        let clean = item.trim().trim_end_matches(['.', '/']).to_ascii_lowercase();
        if !clean.is_empty() && clean.len() <= 160 && !rev.contains(&clean) {
            rev.push(clean);
            if rev.len() >= PICLIST_MAX_KNOWN_HOSTS {
                break;
            }
        }
    }
    rev.reverse();
    rev
}

fn record_uploaded_host(data_dir: &Path, host_port: &str) {
    let clean_host = host_port.trim().trim_end_matches(['.', '/']).to_ascii_lowercase();
    if clean_host.is_empty() {
        return;
    }
    let state_dir = data_dir.join("plugin_state");
    if fs::symlink_metadata(&state_dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return;
    }
    if mynote_store::store::ensure_private_dir(&state_dir).is_err() {
        return;
    }
    let state_path = state_dir.join("piclist.json");
    if fs::symlink_metadata(&state_path).is_ok_and(|m| m.file_type().is_symlink()) {
        return;
    }

    let mut current = fs::read_to_string(&state_path)
        .ok()
        .and_then(|s| serde_json::from_str::<PersistedPiclistState>(&s).ok())
        .unwrap_or(PersistedPiclistState {
            schema_version: PICLIST_STATE_SCHEMA_V1,
            known_image_hosts: Vec::new(),
            total_uploaded: 0,
        });
    current.schema_version = PICLIST_STATE_SCHEMA_V1;
    current.known_image_hosts.push(clean_host);
    current.known_image_hosts = dedup_bounded_hosts(current.known_image_hosts);
    current.total_uploaded = current.total_uploaded.saturating_add(1);

    let Ok(mut payload) = serde_json::to_vec_pretty(&current) else {
        return;
    };
    payload.push(b'\n');

    let mut rnd = [0u8; 8];
    let _ = getrandom::fill(&mut rnd);
    let tmp_name = format!(".piclist-{:016x}.tmp", u64::from_le_bytes(rnd));
    let tmp_path = state_dir.join(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut fh = opts.open(&tmp_path)?;
        fh.write_all(&payload)?;
        fh.sync_all()?;
        drop(fh);
        fs::rename(&tmp_path, &state_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&state_path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
}

fn resolve_effective_piclist_config(state: &DaemonState) -> Result<EffectivePiclistConfig, CoreError> {
    let host = state.plugin_host.clone();
    let data_dir = host
        .data_dir()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| state.store.lock().unwrap().data_dir().to_path_buf());

    let Ok((manifest, _plugin_dir)) = host.find_plugin_manifest("piclist") else {
        return Ok(EffectivePiclistConfig {
            installed: false,
            upload_url: DEFAULT_PICLIST_ENDPOINT.to_string(),
            endpoint_host_port: "192.168.31.254:36677".to_string(),
            server_key: Zeroizing::new(String::new()),
            picbed: String::new(),
            config_name: String::new(),
            auto_upload_paste: false,
            trusted_image_hosts: Vec::new(),
            timeout_sec: 15,
            data_dir,
        });
    };

    let empty_caller = BTreeMap::new();
    let merged = mynote_store::merge_tier1_invocation_args(Some(&data_dir), &manifest, &empty_caller)?;

    let raw_endpoint = merged
        .get("endpoint")
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_PICLIST_ENDPOINT);
    let (upload_url, endpoint_host_port) = normalize_piclist_upload_endpoint(raw_endpoint)?;

    let server_key = Zeroizing::new(
        merged
            .get("server_key")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
    );
    let picbed = merged
        .get("picbed")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let config_name = merged
        .get("config_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let auto_upload_paste = merged
        .get("auto_upload_paste")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let timeout_sec = merged
        .get("download_timeout_sec")
        .and_then(|v| v.as_u64())
        .unwrap_or(15)
        .clamp(2, 25);

    let mut trusted = vec![endpoint_host_port.clone()];
    if let Some(raw_trusted) = merged.get("trusted_image_hosts").and_then(|v| v.as_str()) {
        for pat in parse_host_patterns_csv(raw_trusted) {
            if !trusted.contains(&pat) {
                trusted.push(pat);
            }
        }
    }
    for known in load_known_image_hosts(&data_dir) {
        if !trusted.contains(&known) {
            trusted.push(known);
        }
    }

    Ok(EffectivePiclistConfig {
        installed: true,
        upload_url,
        endpoint_host_port,
        server_key,
        picbed,
        config_name,
        auto_upload_paste,
        trusted_image_hosts: trusted,
        timeout_sec,
        data_dir,
    })
}

/// `GET /v1/local/piclist/config` — return redacted PicList configuration and allowlisted image hosts.
pub(crate) async fn handle_get_piclist_config(State(state): State<Arc<DaemonState>>) -> Response {
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || resolve_effective_piclist_config(&st)).await;
    match res {
        Ok(Ok(cfg)) => ok_json(PiclistConfigViewDto {
            installed: cfg.installed,
            endpoint: cfg.upload_url,
            auto_upload_paste: cfg.auto_upload_paste,
            trusted_image_hosts: cfg.trusted_image_hosts,
            picbed: cfg.picbed,
            config_name: cfg.config_name,
            server_key_configured: !cfg.server_key.is_empty(),
        }),
        Ok(Err(err)) => core_err_to_response(err),
        Err(e) => core_err_to_response(CoreError::new(
            ErrorCode::IntegrityError,
            format!("piclist config worker join error: {e}"),
            "Retry loading PicList configuration",
        )),
    }
}

fn sanitize_multipart_filename(raw: Option<&str>, mime: &str) -> String {
    let ext = match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    };
    let stem: String = raw
        .unwrap_or("")
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .split('.')
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(40)
        .collect();
    if stem.is_empty() {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        format!("mynote-{now_ms}.{ext}")
    } else {
        format!("{stem}.{ext}")
    }
}

pub(crate) fn build_rfc7578_multipart_body(
    field_name: &str,
    filename: &str,
    mime: &str,
    image_bytes: &[u8],
) -> Result<(String, Vec<u8>), CoreError> {
    let mut rnd = [0u8; 16];
    getrandom::fill(&mut rnd).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("CSPRNG failed generating multipart boundary: {e}"),
            "Retry image upload",
        )
    })?;
    let mut hex_boundary = String::from("----MyNotePicList");
    for b in rnd {
        use std::fmt::Write as _;
        let _ = write!(&mut hex_boundary, "{b:02x}");
    }

    let safe_field: String = field_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let safe_name: String = filename
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    let safe_mime: String = mime.chars().filter(|c| !c.is_control()).collect();

    let header = format!(
        "--{hex_boundary}\r\nContent-Disposition: form-data; name=\"{safe_field}\"; filename=\"{safe_name}\"\r\nContent-Type: {safe_mime}\r\n\r\n"
    );
    let footer = format!("\r\n--{hex_boundary}--\r\n");

    let mut body = Vec::with_capacity(header.len() + image_bytes.len() + footer.len());
    body.extend_from_slice(header.as_bytes());
    body.extend_from_slice(image_bytes);
    body.extend_from_slice(footer.as_bytes());
    Ok((format!("multipart/form-data; boundary={hex_boundary}"), body))
}

fn build_piclist_upload_url(
    base_upload_url: &str,
    server_key: &str,
    picbed: &str,
    config_name: &str,
    finalization_id: Option<&str>,
) -> Result<Url, CoreError> {
    let mut url = Url::parse(base_upload_url).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid PicList upload URL: {e}"),
            "Inspect 'endpoint' option in piclist plugin settings",
        )
    })?;
    let existing: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .filter(|(k, _)| !matches!(k.as_str(), "key" | "picbed" | "configName" | "finalizationId"))
        .collect();
    {
        let mut qp = url.query_pairs_mut();
        qp.clear();
        for (k, v) in existing {
            qp.append_pair(&k, &v);
        }
        if let Some(fid) = finalization_id.filter(|s| !s.trim().is_empty()) {
            qp.append_pair("finalizationId", fid.trim());
        }
        if !server_key.is_empty() {
            qp.append_pair("key", server_key);
        }
        if !picbed.is_empty() {
            qp.append_pair("picbed", picbed);
        }
        if !config_name.is_empty() {
            qp.append_pair("configName", config_name);
        }
    }
    if url.query() == Some("") {
        url.set_query(None);
    }
    Ok(url)
}

fn extract_piclist_result_url(
    payload: &serde_json::Value,
    secret: &str,
) -> Result<Option<String>, CoreError> {
    if payload.get("success").and_then(|v| v.as_bool()) != Some(true) {
        return Ok(None);
    }
    let candidate = payload
        .get("result")
        .and_then(|r| {
            if let Some(arr) = r.as_array() {
                arr.first().and_then(|v| v.as_str())
            } else {
                r.as_str()
            }
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::PluginExecutionFailed,
                "PicList returned success=true without a result image URL",
                "Inspect PicList server logs and active图床 settings",
            )
        })?;

    let parsed = Url::parse(candidate).map_err(|_| {
        CoreError::new(
            ErrorCode::PluginExecutionFailed,
            format!(
                "PicList returned invalid URL '{}'",
                scrub_secret(candidate, secret)
            ),
            "Ensure PicList returns a valid http:// or https:// image URL",
        )
    })?;
    if format_url_host_tokens(&parsed).is_none() {
        return Err(CoreError::new(
            ErrorCode::PluginExecutionFailed,
            "PicList returned non-HTTP(S) image URL",
            "Ensure PicList returns an http:// or https:// URL without embedded credentials",
        ));
    }
    Ok(Some(candidate.to_string()))
}

async fn upload_raster_to_piclist_server(
    cfg: &EffectivePiclistConfig,
    filename: &str,
    mime: &str,
    image_bytes: &[u8],
) -> Result<(String, String), CoreError> {
    let (content_type, body) = build_rfc7578_multipart_body("file", filename, mime, image_bytes)?;
    let target_url = build_piclist_upload_url(
        &cfg.upload_url,
        cfg.server_key.as_str(),
        &cfg.picbed,
        &cfg.config_name,
        None,
    )?;

    let client = reqwest::Client::builder()
        .redirect(RedirectPolicy::none())
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(cfg.timeout_sec))
        .no_proxy()
        .build()
        .map_err(|e| {
            CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed initializing PicList HTTP client: {e}"),
                "Retry image upload",
            )
        })?;

    let resp = client
        .post(target_url)
        .header(CONTENT_TYPE, content_type)
        .header("Accept", "application/json")
        .header("User-Agent", "mynote-daemon-piclist/0.1.0")
        .body(body)
        .send()
        .await
        .map_err(|e| {
            CoreError::new(
                ErrorCode::PluginExecutionFailed,
                format!(
                    "cannot reach PicList server ({}): {}",
                    cfg.endpoint_host_port,
                    scrub_secret(&e.to_string(), cfg.server_key.as_str())
                ),
                "Verify PicList is running and HTTP Server is enabled on the configured endpoint",
            )
        })?;

    let status = resp.status();
    if status.is_redirection() {
        return Err(CoreError::new(
            ErrorCode::PluginExecutionFailed,
            format!(
                "PicList server returned unexpected redirect HTTP {}",
                status.as_u16()
            ),
            "Configure the direct PicList /upload URL without HTTP redirects",
        ));
    }
    let raw_text = resp.text().await.unwrap_or_default();
    let mut parsed_json: serde_json::Value = serde_json::from_str(&raw_text).map_err(|_| {
        CoreError::new(
            ErrorCode::PluginExecutionFailed,
            format!(
                "PicList server returned HTTP {} with non-JSON body: {}",
                status.as_u16(),
                scrub_secret(
                    &raw_text.chars().take(140).collect::<String>(),
                    cfg.server_key.as_str()
                )
            ),
            "Check PicList HTTP Server port, server_key, and active图床 configuration",
        )
    })?;

    if let Some(url_str) = extract_piclist_result_url(&parsed_json, cfg.server_key.as_str())? {
        let host_port = Url::parse(&url_str)
            .ok()
            .and_then(|u| format_url_host_tokens(&u).map(|(_, hp)| hp))
            .unwrap_or_default();
        return Ok((url_str, host_port));
    }

    // PicList v3+ finalization retry protocol (`?finalizationId=<id>`)
    if parsed_json.get("stage").and_then(|v| v.as_str()) == Some("finalization") {
        if let Some(fin_id) = parsed_json
            .get("finalizationId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let retry_url = build_piclist_upload_url(
                &cfg.upload_url,
                cfg.server_key.as_str(),
                &cfg.picbed,
                &cfg.config_name,
                Some(fin_id),
            )?;
            if let Ok(retry_resp) = client
                .post(retry_url)
                .header(CONTENT_TYPE, "application/json")
                .header("Accept", "application/json")
                .header("User-Agent", "mynote-daemon-piclist/0.1.0")
                .body("{}")
                .send()
                .await
            {
                if let Ok(retry_text) = retry_resp.text().await {
                    if let Ok(retry_val) = serde_json::from_str::<serde_json::Value>(&retry_text) {
                        if let Some(url_str) =
                            extract_piclist_result_url(&retry_val, cfg.server_key.as_str())?
                        {
                            let host_port = Url::parse(&url_str)
                                .ok()
                                .and_then(|u| format_url_host_tokens(&u).map(|(_, hp)| hp))
                                .unwrap_or_default();
                            return Ok((url_str, host_port));
                        }
                        parsed_json = retry_val;
                    }
                }
            }
        }
    }

    let err_detail = parsed_json
        .get("message")
        .or_else(|| parsed_json.get("error"))
        .and_then(|v| v.as_str())
        .unwrap_or("PicList upload failed");
    Err(CoreError::new(
        ErrorCode::PluginExecutionFailed,
        format!(
            "PicList upload failed: {}",
            scrub_secret(err_detail, cfg.server_key.as_str())
        ),
        "Inspect PicList active picbed credentials and server logs",
    ))
}

/// `POST /v1/local/piclist/upload` — upload a pasted, dropped, or clipboard bitmap image directly
/// to PicList for unlocked Tier 1 Markdown blocks (`0` local SQLite / `clip_cache` / disk backups).
pub(crate) async fn handle_post_piclist_upload(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<PiclistUploadBody>,
) -> Response {
    if let Some(ref lang) = body.lang {
        if !is_markdown_lang(lang) {
            return core_err_to_response(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("PicList image upload only supports Markdown blocks (got lang='{lang}')"),
                "Switch block language to 'markdown' before inserting images",
            ));
        }
    }

    if let Some(ref bid) = body.block_id {
        let blk_res = state.store.lock().unwrap().get_block_for_daemon(bid);
        match blk_res {
            Ok(blk) => {
                if blk.is_locked {
                    return core_err_to_response(CoreError::new(
                        ErrorCode::BlockLocked,
                        format!(
                            "SEC-03/SEC-10 guard: block '{bid}' is locked (Tier 2 Vault); external PicList upload is forbidden on Vault blocks"
                        ),
                        "Unlock the block to Tier 1 if you intend to publish images to an external PicList server",
                    ));
                }
                if !is_markdown_lang(&blk.lang) {
                    return core_err_to_response(CoreError::new(
                        ErrorCode::InvalidArgument,
                        format!(
                            "PicList image upload only supports Markdown blocks (block '{bid}' has lang='{}')",
                            blk.lang
                        ),
                        "Switch block language to 'markdown' before inserting images",
                    ));
                }
            }
            Err(err) => return core_err_to_response(err),
        }
    }

    let st_cfg = state.clone();
    let cfg = match tokio::task::spawn_blocking(move || resolve_effective_piclist_config(&st_cfg)).await {
        Ok(Ok(c)) => c,
        Ok(Err(err)) => return core_err_to_response(err),
        Err(e) => {
            return core_err_to_response(CoreError::new(
                ErrorCode::IntegrityError,
                format!("piclist config worker join error: {e}"),
                "Retry image upload",
            ))
        }
    };

    if !cfg.installed {
        return core_err_to_response(CoreError::new(
            ErrorCode::NotFound,
            "plugin 'piclist' is not installed",
            "Install it first via 'mynote ext install ./plugins/piclist'",
        ));
    }

    let (raw_bytes, hinted_filename): (Vec<u8>, Option<String>) = if body.from_system_clipboard {
        let clip = state.clipboard.clone();
        let read_res = tokio::task::spawn_blocking(move || clip.read()).await;
        match read_res {
            Ok(Ok(ReadClipboardResult::Payload(ClipboardPayload::Image { bytes, .. }))) => (bytes, None),
            Ok(Ok(ReadClipboardResult::SkippedSensitive(reason))) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("refusing sensitive clipboard item ({reason})"),
                    "Copy a non-sensitive PNG/JPEG/WebP/GIF image before pasting",
                ))
            }
            Ok(Ok(ReadClipboardResult::Empty | ReadClipboardResult::Payload(ClipboardPayload::Text(_)))) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "system clipboard does not contain a bitmap image",
                    "Copy a PNG, JPEG, WebP, or GIF image to the clipboard first",
                ))
            }
            Ok(Err(err)) => return core_err_to_response(err),
            Err(e) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::IntegrityError,
                    format!("clipboard reader join error: {e}"),
                    "Retry pasting image",
                ))
            }
        }
    } else if let Some(ref b64) = body.data_b64 {
        let trimmed = b64.trim();
        if trimmed.is_empty() {
            return core_err_to_response(CoreError::new(
                ErrorCode::InvalidArgument,
                "image payload 'data_b64' cannot be empty",
                "Provide standard base64-encoded PNG/JPEG/WebP/GIF bytes",
            ));
        }
        let max_b64_len = (PICLIST_MAX_IMAGE_BYTES / 3 + 2) * 4 + 64;
        if trimmed.len() > max_b64_len {
            return core_err_to_response(CoreError::new(
                ErrorCode::InvalidArgument,
                "image payload exceeds 20 MiB maximum size",
                "Resize or compress the image under 20 MiB before uploading",
            ));
        }
        let decoded = match base64::engine::general_purpose::STANDARD.decode(trimmed) {
            Ok(b) => b,
            Err(e) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("invalid base64 in 'data_b64': {e}"),
                    "Provide valid standard base64",
                ))
            }
        };
        (decoded, body.filename.clone())
    } else {
        return core_err_to_response(CoreError::new(
            ErrorCode::InvalidArgument,
            "provide either 'data_b64' or 'from_system_clipboard: true'",
            "Pass base64 image bytes or read from system clipboard",
        ));
    };

    if raw_bytes.is_empty() || raw_bytes.len() > PICLIST_MAX_IMAGE_BYTES {
        return core_err_to_response(CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "image size ({} bytes) must be within 1..={PICLIST_MAX_IMAGE_BYTES} bytes (20 MiB)",
                raw_bytes.len()
            ),
            "Provide a non-empty PNG, JPEG, WebP, or GIF image <= 20 MiB",
        ));
    }

    if let Some(ref declared_mime) = body.mime {
        if declared_mime.to_ascii_lowercase().contains("svg") {
            return core_err_to_response(CoreError::new(
                ErrorCode::InvalidArgument,
                "SEC-09 guard: image/svg+xml cannot be uploaded as a Markdown image",
                "Convert SVG to PNG/WebP or embed diagrams as fenced ```mermaid blocks",
            ));
        }
    }

    let sniffed_mime =
        match detect_image_mime_from_bytes_and_path(&raw_bytes, hinted_filename.as_deref().map(Path::new)) {
            Ok(m) => m,
            Err(err) => return core_err_to_response(err),
        };

    let safe_filename = sanitize_multipart_filename(hinted_filename.as_deref(), sniffed_mime);
    let byte_size = raw_bytes.len();

    let (uploaded_url, host_port) =
        match upload_raster_to_piclist_server(&cfg, &safe_filename, sniffed_mime, &raw_bytes).await {
            Ok(pair) => pair,
            Err(err) => return core_err_to_response(err),
        };

    if !host_port.is_empty() {
        let dir = cfg.data_dir.clone();
        let hp = host_port.clone();
        let _ = tokio::task::spawn_blocking(move || record_uploaded_host(&dir, &hp)).await;
    }

    ok_json(serde_json::json!({
        "url": uploaded_url,
        "mime": sniffed_mime,
        "byte_size": byte_size,
        "host": host_port,
    }))
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        other => other,
    }
}

fn is_public_fqdn(host: &str) -> bool {
    let clean = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if clean.is_empty() || clean == "localhost" || !clean.contains('.') {
        return false;
    }
    if clean.parse::<IpAddr>().is_ok() {
        return false;
    }
    const LOCAL_SUFFIXES: [&str; 5] = [".local", ".localhost", ".lan", ".home.arpa", ".internal"];
    !LOCAL_SUFFIXES.iter().any(|sfx| clean.ends_with(sfx))
}

fn is_fake_ipv4(ip: IpAddr) -> bool {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => v4.octets()[0] == 198 && (v4.octets()[1] & 0xfe) == 18,
        IpAddr::V6(_) => false,
    }
}

fn is_fake_ipv6(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V6(v6) if v6.to_ipv4_mapped().is_none() => {
            let segs = v6.segments();
            (segs[0] == 0xfc00 && (segs[1] & 0xc000) == 0)
                || (segs[0] == 0xfdfe && segs[1] == 0xdcba && segs[2] == 0x9876)
        }
        _ => false,
    }
}

fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 0b0100_0000)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn check_redirect_ips_allowed(host_only: &str, ips: &[IpAddr]) -> Result<(), IpAddr> {
    let public_fqdn = is_public_fqdn(host_only);
    let has_fake_v4 = public_fqdn && ips.iter().copied().any(is_fake_ipv4);
    for &ip in ips {
        if public_fqdn && is_fake_ipv4(ip) {
            continue;
        }
        if has_fake_v4 && is_fake_ipv6(ip) {
            continue;
        }
        if is_fake_ipv4(ip) || is_private_or_loopback_ip(ip) {
            return Err(ip);
        }
    }
    Ok(())
}

async fn verify_redirect_target_allowed(
    next_url: &Url,
    trusted_patterns: &[String],
) -> Result<(), CoreError> {
    if is_url_trusted_by_patterns(next_url, trusted_patterns) {
        return Ok(());
    }
    let path_lower = next_url.path().to_ascii_lowercase();
    if path_lower.ends_with(".svg") || path_lower.ends_with(".svgz") {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "SEC-09 guard: image redirect target points to a forbidden .svg resource",
            "Only PNG, JPEG, WebP, and GIF raster images are allowed",
        ));
    }
    let Some((host_only, _)) = format_url_host_tokens(next_url) else {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "image redirect target must use http:// or https:// without credentials",
            "Add trusted CDN domains to 'trusted_image_hosts' if needed",
        ));
    };
    let port = next_url.port_or_known_default().unwrap_or(443);
    let addrs = tokio::net::lookup_host((host_only.as_str(), port))
        .await
        .map_err(|e| {
            CoreError::new(
                ErrorCode::PluginExecutionFailed,
                format!("DNS lookup failed for redirect host '{host_only}': {e}"),
                "Verify network connectivity or add the CDN host to trusted_image_hosts",
            )
        })?;
    let ips: Vec<IpAddr> = addrs.map(|sock| sock.ip()).collect();
    if ips.is_empty() {
        return Err(CoreError::new(
            ErrorCode::PluginExecutionFailed,
            format!("DNS lookup returned no addresses for '{host_only}'"),
            "Verify CDN domain resolution",
        ));
    }
    if let Err(blocked_ip) = check_redirect_ips_allowed(&host_only, &ips) {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "SSRF guard blocked untrusted redirect to private/loopback address '{blocked_ip}'"
            ),
            "Add trusted LAN object-storage host:port explicitly to piclist 'trusted_image_hosts'",
        ));
    }
    Ok(())
}

fn build_safe_image_response(mime: &'static str, bytes: Vec<u8>) -> Response {
    let mut resp = (StatusCode::OK, bytes).into_response();
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(mime));
    resp.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    resp.headers_mut()
        .insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    resp
}

/// `GET /v1/local/piclist/image?url=...` — `SEC-06` / `SEC-09` allowlisted RAM-only raster image proxy.
pub(crate) async fn handle_get_piclist_image(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<PiclistImageQuery>,
) -> Response {
    let Some(raw_url) = query.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return core_err_to_response(CoreError::new(
            ErrorCode::InvalidArgument,
            "missing 'url' query parameter",
            "Pass ?url=https://...",
        ));
    };

    let Ok(parsed_initial) = Url::parse(raw_url) else {
        return core_err_to_response(CoreError::new(
            ErrorCode::InvalidArgument,
            "invalid 'url' parameter",
            "Pass a valid http:// or https:// image URL",
        ));
    };

    let st_cfg = state.clone();
    let cfg = match tokio::task::spawn_blocking(move || resolve_effective_piclist_config(&st_cfg)).await {
        Ok(Ok(c)) => c,
        Ok(Err(err)) => return core_err_to_response(err),
        Err(e) => {
            return core_err_to_response(CoreError::new(
                ErrorCode::IntegrityError,
                format!("piclist config worker join error: {e}"),
                "Retry loading image",
            ))
        }
    };

    if !cfg.installed {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "ok": false,
                "data": null,
                "error": {
                    "code": "INVALID_ARGUMENT",
                    "message": "piclist plugin is not installed; external image proxy is disabled",
                    "hint": "Install ./plugins/piclist to enable trusted PicList image rendering",
                    "retryable": false,
                    "details": null
                }
            })),
        )
            .into_response();
    }

    if !is_url_trusted_by_patterns(&parsed_initial, &cfg.trusted_image_hosts) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "ok": false,
                "data": null,
                "error": {
                    "code": "INVALID_ARGUMENT",
                    "message": "SEC-06 guard: image host is not in PicList trusted_image_hosts allowlist",
                    "hint": "Localize external article images to PicList or add your CDN domain to trusted_image_hosts",
                    "retryable": false,
                    "details": null
                }
            })),
        )
            .into_response();
    }

    let canonical_key = parsed_initial.to_string();
    if let Some((cached_mime, cached_bytes)) = image_ram_cache()
        .lock()
        .unwrap()
        .get(&cfg.data_dir, &canonical_key)
    {
        return build_safe_image_response(cached_mime, (*cached_bytes).clone());
    }

    let client = match reqwest::Client::builder()
        .redirect(RedirectPolicy::none())
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(cfg.timeout_sec))
        .no_proxy()
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return core_err_to_response(CoreError::new(
                ErrorCode::IntegrityError,
                format!("failed building image proxy HTTP client: {e}"),
                "Retry loading image",
            ))
        }
    };

    let mut current_url = parsed_initial;
    let mut final_resp = None;
    for _hop in 0..=PICLIST_MAX_REDIRECTS {
        let resp = match client
            .get(current_url.clone())
            .header("Accept", "image/webp,image/png,image/jpeg,image/gif,*/*;q=0.5")
            .header("User-Agent", "mynote-piclist-proxy/0.1.0")
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::PluginExecutionFailed,
                    format!("failed fetching PicList image: {e}"),
                    "Verify the PicList /图床 CDN server is reachable",
                ))
            }
        };

        if resp.status().is_redirection() {
            let Some(loc_raw) = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()) else {
                return core_err_to_response(CoreError::new(
                    ErrorCode::PluginExecutionFailed,
                    "image server returned redirect without Location header",
                    "Inspect CDN redirect configuration",
                ));
            };
            let Ok(next_url) = current_url.join(loc_raw.trim()) else {
                return core_err_to_response(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "image server returned malformed redirect Location",
                    "Inspect CDN redirect configuration",
                ));
            };
            if let Err(err) = verify_redirect_target_allowed(&next_url, &cfg.trusted_image_hosts).await {
                return core_err_to_response(err);
            }
            current_url = next_url;
            continue;
        }

        if !resp.status().is_success() {
            return core_err_to_response(CoreError::new(
                ErrorCode::PluginExecutionFailed,
                format!("image server returned HTTP {}", resp.status().as_u16()),
                "Verify the image still exists on your PicList图床",
            ));
        }

        final_resp = Some(resp);
        break;
    }

    let Some(resp) = final_resp else {
        return core_err_to_response(CoreError::new(
            ErrorCode::PluginExecutionFailed,
            format!("exceeded {PICLIST_MAX_REDIRECTS} HTTP redirects fetching image"),
            "Inspect CDN redirect configuration",
        ));
    };

    if let Some(ct) = resp.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
        if ct.to_ascii_lowercase().contains("image/svg") {
            return core_err_to_response(CoreError::new(
                ErrorCode::InvalidArgument,
                "SEC-09 guard: remote server returned forbidden image/svg+xml",
                "Only raster PNG, JPEG, WebP, and GIF images are rendered",
            ));
        }
    }

    let mut buf = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                return core_err_to_response(CoreError::new(
                    ErrorCode::PluginExecutionFailed,
                    format!("error reading image stream: {e}"),
                    "Retry loading image",
                ))
            }
        };
        if buf.len().saturating_add(chunk.len()) > PICLIST_MAX_IMAGE_BYTES {
            return core_err_to_response(CoreError::new(
                ErrorCode::InvalidArgument,
                "remote image exceeds 20 MiB maximum limit",
                "Use images <= 20 MiB",
            ));
        }
        buf.extend_from_slice(&chunk);
    }

    let verified_mime = match detect_image_mime_from_bytes_and_path(&buf, None) {
        Ok(m) => m,
        Err(err) => return core_err_to_response(err),
    };

    let arc_bytes = Arc::new(buf);
    image_ram_cache()
        .lock()
        .unwrap()
        .insert(cfg.data_dir, canonical_key, verified_mime, arc_bytes.clone());

    build_safe_image_response(verified_mime, (*arc_bytes).clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_normalization_and_host_pattern_matching_enforce_port_and_svg_rules() {
        let (ep, hp) = normalize_piclist_upload_endpoint("http://192.168.31.254:36677").unwrap();
        assert_eq!(ep, "http://192.168.31.254:36677/upload");
        assert_eq!(hp, "192.168.31.254:36677");

        // Credentials inside endpoint URL must be rejected
        assert!(normalize_piclist_upload_endpoint("http://user:pass@192.168.31.254:36677/upload").is_err());

        let patterns = vec![
            "192.168.31.254:36677".to_string(),
            "*.cdn.example.com".to_string(),
            "img.direct.org".to_string(),
        ];

        assert!(is_url_trusted_by_patterns(
            &Url::parse("http://192.168.31.254:36677/files/a.png").unwrap(),
            &patterns
        ));
        // Different port on the same LAN IP must NOT automatically match!
        assert!(!is_url_trusted_by_patterns(
            &Url::parse("http://192.168.31.254:9000/files/a.png").unwrap(),
            &patterns
        ));
        assert!(is_url_trusted_by_patterns(
            &Url::parse("https://sub.cdn.example.com/2026/pic.webp").unwrap(),
            &patterns
        ));
        // .svg paths are always blocked even on trusted hosts (SEC-09)
        assert!(!is_url_trusted_by_patterns(
            &Url::parse("https://sub.cdn.example.com/2026/evil.svg").unwrap(),
            &patterns
        ));
        assert!(!is_url_trusted_by_patterns(
            &Url::parse("https://untrusted.evil.example/pixel.png").unwrap(),
            &patterns
        ));
    }

    #[test]
    fn ram_lru_cache_evicts_cleanly_within_budget() {
        let mut cache = PiclistRamLruCache::default();
        let dir = PathBuf::from("/tmp/mn-piclist-lru");
        let chunk = Arc::new(vec![0x89u8; 1024 * 1024]); // 1 MiB
        for idx in 0..40 {
            cache.insert(
                dir.clone(),
                format!("https://cdn.example/{idx}.png"),
                "image/png",
                chunk.clone(),
            );
            assert!(cache.total_bytes <= PICLIST_RAM_CACHE_MAX_BYTES);
        }
        assert!(cache.get(&dir, "https://cdn.example/0.png").is_none());
        assert!(cache.get(&dir, "https://cdn.example/39.png").is_some());
    }

    #[test]
    fn redirect_ssrf_allows_public_fqdn_fake_ip_pair_and_blocks_private_or_raw_ip() {
        let fake_v4: IpAddr = "198.18.0.208".parse().unwrap();
        let fake_v6: IpAddr = "fc00::591".parse().unwrap();
        let lan_v4: IpAddr = "192.168.31.1".parse().unwrap();
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();

        assert!(check_redirect_ips_allowed("cdn.example.com", &[fake_v4, fake_v6]).is_ok());
        assert!(check_redirect_ips_allowed("cdn.example.com", &[fake_v4]).is_ok());
        assert!(check_redirect_ips_allowed("cdn.example.com", &[fake_v6]).is_err());
        assert!(check_redirect_ips_allowed("198.18.0.208", &[fake_v4]).is_err());
        assert!(check_redirect_ips_allowed("nas.local", &[fake_v4]).is_err());
        assert!(check_redirect_ips_allowed("cdn.example.com", &[fake_v4, loopback]).is_err());
        assert!(check_redirect_ips_allowed("cdn.example.com", &[lan_v4]).is_err());
    }
}
