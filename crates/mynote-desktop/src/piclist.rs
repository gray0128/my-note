//! Native GPUI Desktop PicList state, allowlisted URL host matcher, and bounded `<= 32 MiB`
//! RAM-only BGRA `RenderImage` texture LRU cache (`0` local disk backups).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use gpui_kit::RenderImage;
use url::Url;

use crate::protocol::PiclistConfigViewDto;

/// Maximum RAM budget (`32 MiB`) for decoded BGRA PicList Markdown preview textures.
pub const PICLIST_GPU_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
/// Maximum number of decoded textures retained concurrently in RAM.
pub const PICLIST_GPU_CACHE_MAX_ENTRIES: usize = 64;
const PICLIST_MAX_FAILED_ENTRIES: usize = 64;

#[derive(Clone)]
struct CachedPiclistTexture {
    url: String,
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    approx_bytes: usize,
}

#[derive(Default)]
struct PiclistCacheInner {
    entries: VecDeque<CachedPiclistTexture>,
    total_bytes: usize,
    in_flight: HashSet<String>,
    failed: HashMap<String, String>,
    failed_order: VecDeque<String>,
}

impl PiclistCacheInner {
    fn get_ready(&mut self, url: &str) -> Option<(Arc<RenderImage>, u32, u32)> {
        let pos = self.entries.iter().position(|e| e.url == url)?;
        let item = self.entries.remove(pos)?;
        let out = (item.image.clone(), item.width, item.height);
        self.entries.push_back(item);
        Some(out)
    }

    fn insert_ready(&mut self, url: String, image: Arc<RenderImage>, width: u32, height: u32) {
        self.in_flight.remove(&url);
        self.failed.remove(&url);
        self.failed_order.retain(|u| u != &url);

        let approx_bytes = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4)
            .max(4);
        if approx_bytes > PICLIST_GPU_CACHE_MAX_BYTES / 2 {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|e| e.url == url) {
            if let Some(prev) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(prev.approx_bytes);
            }
        }
        while self.entries.len() >= PICLIST_GPU_CACHE_MAX_ENTRIES
            || self.total_bytes.saturating_add(approx_bytes) > PICLIST_GPU_CACHE_MAX_BYTES
        {
            let Some(evicted) = self.entries.pop_front() else {
                self.total_bytes = 0;
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(evicted.approx_bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(approx_bytes);
        self.entries.push_back(CachedPiclistTexture {
            url,
            image,
            width,
            height,
            approx_bytes,
        });
    }

    fn insert_failed(&mut self, url: String, message: String) {
        self.in_flight.remove(&url);
        if !self.failed.contains_key(&url) {
            while self.failed_order.len() >= PICLIST_MAX_FAILED_ENTRIES {
                if let Some(oldest) = self.failed_order.pop_front() {
                    self.failed.remove(&oldest);
                }
            }
            self.failed_order.push_back(url.clone());
        }
        self.failed.insert(url, message);
    }

    fn clear_failures(&mut self) {
        self.failed.clear();
        self.failed_order.clear();
    }

    fn clear_all(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
        self.in_flight.clear();
        self.failed.clear();
        self.failed_order.clear();
    }
}

/// Shared RAM-only LRU texture cache for allowlisted PicList Markdown images.
#[derive(Clone, Default)]
pub struct PiclistTextureCache {
    inner: Arc<Mutex<PiclistCacheInner>>,
}

impl PiclistTextureCache {
    pub fn store_loaded(&self, url: String, image: Arc<RenderImage>, width: u32, height: u32) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.insert_ready(url, image, width, height);
        }
    }

    pub fn store_failed(&self, url: String, message: String) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.insert_failed(url, message);
        }
    }

    pub fn clear_failures(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear_failures();
        }
    }

    pub fn clear_all(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear_all();
        }
    }

    pub fn cached_count(&self) -> usize {
        self.inner.lock().map(|g| g.entries.len()).unwrap_or(0)
    }

    pub fn total_bytes(&self) -> usize {
        self.inner.lock().map(|g| g.total_bytes).unwrap_or(0)
    }
}

/// Lookup status returned to `PiclistImagePlugin` during synchronous GPUI Markdown rendering.
#[derive(Clone)]
pub enum PiclistImageLookup {
    TrustedReady {
        image: Arc<RenderImage>,
        width: u32,
        height: u32,
    },
    TrustedLoading,
    TrustedFailed(String),
    Untrusted,
}

/// Lightweight cloneable resolver passed into `build_safe_markdown_view_with_piclist`
/// strictly for unlocked Tier 1 `markdown` / `md` blocks.
#[derive(Clone)]
pub struct PiclistMarkdownResolver {
    trusted_hosts: Arc<Vec<String>>,
    cache: PiclistTextureCache,
    dispatch_fetch: Arc<dyn Fn(String) + Send + Sync>,
}

impl PiclistMarkdownResolver {
    pub fn new(
        trusted_hosts: Vec<String>,
        cache: PiclistTextureCache,
        dispatch_fetch: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Self {
        Self {
            trusted_hosts: Arc::new(trusted_hosts),
            cache,
            dispatch_fetch,
        }
    }

    pub fn trusted_hosts(&self) -> &[String] {
        &self.trusted_hosts
    }

    pub fn resolve(&self, raw_url: &str) -> PiclistImageLookup {
        let trimmed = raw_url.trim();
        if !is_url_trusted_by_piclist(trimmed, &self.trusted_hosts) {
            return PiclistImageLookup::Untrusted;
        }
        let mut should_fetch = false;
        let out = if let Ok(mut guard) = self.cache.inner.lock() {
            if let Some((image, width, height)) = guard.get_ready(trimmed) {
                PiclistImageLookup::TrustedReady {
                    image,
                    width,
                    height,
                }
            } else if let Some(msg) = guard.failed.get(trimmed).cloned() {
                PiclistImageLookup::TrustedFailed(msg)
            } else {
                if guard.in_flight.insert(trimmed.to_string()) {
                    should_fetch = true;
                }
                PiclistImageLookup::TrustedLoading
            }
        } else {
            PiclistImageLookup::TrustedLoading
        };
        if should_fetch {
            (self.dispatch_fetch)(trimmed.to_string());
        }
        out
    }
}

/// Desktop workbench state for PicList configuration, upload sequence generation, and RAM cache.
#[derive(Default)]
pub struct PiclistDesktopState {
    config: PiclistConfigViewDto,
    cache: PiclistTextureCache,
    upload_seq: u64,
}

impl PiclistDesktopState {
    pub fn config(&self) -> &PiclistConfigViewDto {
        &self.config
    }

    pub fn cache(&self) -> &PiclistTextureCache {
        &self.cache
    }

    pub fn apply_config(&mut self, next: PiclistConfigViewDto) -> bool {
        if self.config == next {
            return false;
        }
        let hosts_changed = self.config.trusted_image_hosts != next.trusted_image_hosts
            || self.config.endpoint != next.endpoint
            || self.config.installed != next.installed;
        let installed = next.installed;
        self.config = next;
        if !installed {
            self.cache.clear_all();
        } else if hosts_changed {
            self.cache.clear_failures();
        }
        true
    }

    pub fn clear(&mut self) -> bool {
        if !self.config.installed && self.config.trusted_image_hosts.is_empty() {
            return false;
        }
        self.config = PiclistConfigViewDto::default();
        self.cache.clear_all();
        true
    }

    pub fn auto_upload_paste_enabled(&self) -> bool {
        self.config.installed && self.config.auto_upload_paste
    }

    pub fn record_trusted_host(&mut self, host: &str) {
        let clean = host.trim().trim_end_matches(['.', '/']).to_ascii_lowercase();
        if !clean.is_empty() && !self.config.trusted_image_hosts.contains(&clean) {
            self.config.trusted_image_hosts.push(clean);
            self.cache.clear_failures();
        }
    }

    pub fn next_upload_placeholder(&mut self) -> String {
        self.upload_seq = self.upload_seq.wrapping_add(1);
        format!("![Uploading piclist-{}...]()", self.upload_seq)
    }

    pub fn store_loaded_image(
        &self,
        url: String,
        image: Arc<RenderImage>,
        width: u32,
        height: u32,
    ) {
        self.cache.store_loaded(url, image, width, height);
    }

    pub fn store_failed_image(&self, url: String, message: String) {
        self.cache.store_failed(url, message);
    }

    pub(crate) fn markdown_resolver(
        &self,
        cmd_tx: tokio::sync::mpsc::UnboundedSender<crate::daemon_bridge::BgCommand>,
    ) -> Option<PiclistMarkdownResolver> {
        if !self.config.installed || self.config.trusted_image_hosts.is_empty() {
            return None;
        }
        Some(PiclistMarkdownResolver::new(
            self.config.trusted_image_hosts.clone(),
            self.cache.clone(),
            Arc::new(move |url| {
                let _ = cmd_tx.send(crate::daemon_bridge::BgCommand::FetchPiclistImage { url });
            }),
        ))
    }
}

/// Extract `(host_only, host_port)` for `http://` or `https://` URLs without credentials.
pub fn format_url_host_tokens(parsed: &Url) -> Option<(String, String)> {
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
    let host_only = host_raw
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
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

/// Match a URL's `(host_only, host_port)` against an allowlist pattern:
/// - `*.example.com` matches `example.com` and any subdomain `a.b.example.com`.
/// - `host:port` matches strictly that exact `host:port` (never other ports on the same IP/host).
/// - `host` matches `host` on any port.
pub fn host_matches_pattern(host_only: &str, host_port: &str, pattern: &str) -> bool {
    let pat = pattern
        .trim()
        .trim_end_matches(['.', '/'])
        .to_ascii_lowercase();
    if pat.is_empty() {
        return false;
    }
    if let Some(suffix) = pat.strip_prefix("*.") {
        return !suffix.is_empty()
            && (host_only == suffix || host_only.ends_with(&format!(".{suffix}")));
    }
    if pat.contains(':') && !pat.ends_with(']') {
        return host_port == pat;
    }
    host_only == pat || host_port == pat
}

/// Read-only native pasteboard image UTI probe result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PasteboardImageProbe {
    #[default]
    None,
    RasterExplicit,
    TiffOnly,
    SvgOnly,
}

/// Sniff raster bitmap MIME type (`PNG`, `JPEG`, `WebP`, `GIF`) from raw image bytes and
/// optional filename/extension, rejecting SVG (`SEC-09`) and unrecognized payloads.
pub fn sniff_piclist_raster_mime(bytes: &[u8], filename: Option<&str>) -> Result<&'static str, String> {
    if let Some(name) = filename {
        let lower = name.trim().to_ascii_lowercase();
        if lower.ends_with(".svg") || lower.ends_with(".svgz") {
            return Err("SVG images cannot be uploaded to PicList".to_string());
        }
    }
    if bytes.is_empty() {
        return Err("Image payload is empty".to_string());
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok("image/png");
    }
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return Ok("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Ok("image/gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Ok("image/webp");
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    let trimmed = head.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && trimmed.contains("<svg")) {
        return Err("SVG images cannot be uploaded to PicList".to_string());
    }
    Err("Unsupported image format; only PNG, JPEG, WebP, and GIF are allowed".to_string())
}

/// Return `true` iff `raw_url` is a credential-free `http(s)://` non-SVG URL matching `patterns`.
pub fn is_url_trusted_by_piclist(raw_url: &str, patterns: &[String]) -> bool {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || patterns.is_empty() {
        return false;
    }
    let Ok(parsed) = Url::parse(trimmed) else {
        return false;
    };
    let path_lower = parsed.path().to_ascii_lowercase();
    if path_lower.ends_with(".svg") || path_lower.ends_with(".svgz") {
        return false;
    }
    let Some((host_only, host_port)) = format_url_host_tokens(&parsed) else {
        return false;
    };
    patterns
        .iter()
        .any(|pat| host_matches_pattern(&host_only, &host_port, pat))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Frame, RgbaImage};

    #[test]
    fn piclist_host_matching_enforces_port_scoping_wildcards_and_svg_ban() {
        let patterns = vec![
            "192.168.31.254:36677".to_string(),
            "*.img.example.com".to_string(),
        ];
        assert!(is_url_trusted_by_piclist(
            "http://192.168.31.254:36677/2026/12/a.png",
            &patterns
        ));
        // Port-scoped entry must NOT trust arbitrary other ports on the same LAN IP.
        assert!(!is_url_trusted_by_piclist(
            "http://192.168.31.254:8080/other.png",
            &patterns
        ));
        assert!(is_url_trusted_by_piclist(
            "https://cdn.img.example.com/shot.webp",
            &patterns
        ));
        // SEC-09: SVG paths are never trusted for inline image rendering.
        assert!(!is_url_trusted_by_piclist(
            "https://cdn.img.example.com/xss.svg",
            &patterns
        ));
        assert!(!is_url_trusted_by_piclist(
            "https://user:pass@cdn.img.example.com/a.png",
            &patterns
        ));
    }

    #[test]
    fn piclist_ram_texture_cache_enforces_lru_eviction() {
        let cache = PiclistTextureCache::default();
        let buf = RgbaImage::from_raw(2, 2, vec![0u8; 16]).expect("2x2 image");
        let img = Arc::new(RenderImage::new(vec![Frame::new(buf)]));

        for idx in 0..(PICLIST_GPU_CACHE_MAX_ENTRIES + 3) {
            cache.store_loaded(
                format!("https://img.example.com/{idx}.png"),
                img.clone(),
                2,
                2,
            );
        }
        assert_eq!(cache.cached_count(), PICLIST_GPU_CACHE_MAX_ENTRIES);
        assert!(cache.total_bytes() <= PICLIST_GPU_CACHE_MAX_BYTES);
    }
}
