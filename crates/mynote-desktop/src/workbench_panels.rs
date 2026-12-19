//! Full-workbench Stage D drawer & modal state models and interactive GPUI panels:
//! - Physically isolated Clipboard drawer (pagination, search, strict bitmap MIME whitelist,
//!   decoded `RenderImage` thumbnails & lightbox, quota meter, push, apply/copy, undo, promote, watch toggles)
//! - Single-block History timeline with line-preserving monospace word-level diff & Tier 1 / Tier 2 revert
//! - Trash restore & two-phase `prepare` -> `confirm_nonce` -> `commit` shred confirmation (`AlertDialog`)
//! - Space & Devices management (3-tab onboarding, QR/Devices/Two-Phase Revoke, 24-word recovery with `Zeroizing`)
//! - Plugins manager (catalog, typed options, redacted secrets, 3-step interactive scenario 试玩)

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::AlertDialog;
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, RenderImage, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div, img, px, transparent_black,
};
use image::{Frame, RgbaImage};
use mynote_core::plugin::{PluginResult, PluginSlot};
use zeroize::{Zeroize, Zeroizing};

use crate::i18n::{format_count, format_placeholders, t};
use crate::markdown::MarkdownSecurityAudit;
use crate::mermaid::{MermaidTextureCache, rasterize_svg_to_render_image};
use crate::plugin_view::{render_declarative_plugin_result, render_inline_word_diff_lines};
use crate::protocol::{
    ClipDeleteScope, ClipItemDto, ClipListResponse, ClipPruneRequest, ClipWatchConfigDto,
    CloudClipQuotaDto, DeviceActionPrepareResponse, DeviceInfoDto, HistoryEntryDto,
    PluginDiagnosticDto, PluginDiscoveryReportDto, PluginSummaryDto, ReactorPluginStatsDto,
    SpaceQuotaDto, TrashActionPrepareResponse, TrashItemDto,
};
use crate::theme::{EditorialPalette, tnum_features};
use crate::ui::{
    ActionTone, R_INSET, UiButton, shadow_card_focus, shadow_card_rest, ui_close_button, ui_keycap,
    ui_segmented_item, ui_segmented_track, ui_status_dot,
};
use crate::vault_biometric::{BiometricAvailability, BiometricPassKeyRecord};
use crate::word_diff::{InlineWordDiff, compute_inline_word_diff};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveDrawer {
    None,
    Clipboard,
    History,
    Trash,
    DevicesAndSpace,
}

fn format_relative_time_ms(ts_ms: i64, is_zh: bool) -> String {
    if ts_ms <= 0 {
        return if is_zh { "未知时间" } else { "Unknown" }.to_string();
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let diff_secs = ((now_ms - ts_ms) / 1000).max(0);
    if diff_secs < 60 {
        if is_zh { "刚刚".to_string() } else { "just now".to_string() }
    } else if diff_secs < 3600 {
        let mins = diff_secs / 60;
        if is_zh {
            format!("{mins} 分钟前")
        } else {
            format!("{mins}m ago")
        }
    } else if diff_secs < 86_400 {
        let hrs = diff_secs / 3600;
        if is_zh {
            format!("{hrs} 小时前")
        } else {
            format!("{hrs}h ago")
        }
    } else {
        let days = diff_secs / 86_400;
        if is_zh {
            format!("{days} 天前")
        } else {
            format!("{days}d ago")
        }
    }
}

fn format_date_time_ms(ts_ms: i64) -> String {
    if ts_ms <= 0 {
        return "-".to_string();
    }
    // Convert Unix ms to calendar YYYY-MM-DD HH:MM (UTC+8/UTC fallback without extra chrono dep).
    let secs = (ts_ms / 1000).max(0);
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    // Civil date from days since 1970-01-01 (Howard Hinnant algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02} {hh:02}:{mm:02}")
}

fn localize_op_type(op_type: &str, is_zh: bool) -> String {
    match op_type.to_ascii_lowercase().as_str() {
        "create" | "block_create" => if is_zh { "创建" } else { "Created" }.to_string(),
        "patch" | "edit" | "update" | "block_patch" => if is_zh { "编辑" } else { "Edited" }.to_string(),
        "move" | "block_move" => if is_zh { "移动" } else { "Moved" }.to_string(),
        "lang" | "set_lang" => if is_zh { "切换语言" } else { "Language" }.to_string(),
        "lock" | "encrypt" => if is_zh { "移入保险库" } else { "Locked" }.to_string(),
        "unlock" | "decrypt" => if is_zh { "移出保险库" } else { "Unlocked" }.to_string(),
        "restore" => if is_zh { "恢复" } else { "Restored" }.to_string(),
        "revert" => if is_zh { "回退版本" } else { "Reverted" }.to_string(),
        "delete" | "trash" => if is_zh { "移入回收站" } else { "Trashed" }.to_string(),
        other => other.to_string(),
    }
}

fn localize_clip_source(source_mode: &str, is_zh: bool) -> &'static str {
    match source_mode.to_ascii_lowercase().as_str() {
        "auto" | "watch" => if is_zh { "自动" } else { "Auto" },
        "manual" | "push" => if is_zh { "手动" } else { "Manual" },
        "ephemeral" | "handoff" => if is_zh { "瞬时直推" } else { "Ephemeral" },
        _ => if is_zh { "同步" } else { "Synced" },
    }
}

fn is_svg_bytes_prefix(raw_bytes: &[u8]) -> bool {
    let head = &raw_bytes[..raw_bytes.len().min(512)];
    let lower = String::from_utf8_lossy(head).trim_start().to_ascii_lowercase();
    lower.starts_with("<svg") || (lower.starts_with("<?xml") && lower.contains("<svg"))
}

fn decode_bgra_render_image(raw_bytes: &[u8]) -> Option<(Arc<RenderImage>, u32, u32)> {
    if raw_bytes.is_empty() || is_svg_bytes_prefix(raw_bytes) {
        return None;
    }
    let dyn_img = image::load_from_memory(raw_bytes).ok()?;
    let rgba = dyn_img.to_rgba8();
    let width = rgba.width();
    let height = rgba.height();
    if width == 0 || height == 0 {
        return None;
    }
    let mut bgra = rgba.into_raw();
    for chunk in bgra.chunks_exact_mut(4) {
        chunk.swap(0, 2);
    }
    let bgra_img = RgbaImage::from_raw(width, height, bgra)?;
    let render_image = Arc::new(RenderImage::new(vec![Frame::new(bgra_img)]));
    Some((render_image, width, height))
}

/// Decode full-resolution clipboard bitmap bytes (`image/{png,jpeg,webp,gif}`) into a GPUI
/// BGRA `RenderImage`. Rejects SVG and non-whitelisted MIME types.
pub fn decode_safe_clip_image_bytes(
    mime: &str,
    raw_bytes: &[u8],
) -> Option<(Arc<RenderImage>, u32, u32)> {
    let base_mime = mime.split(';').next().unwrap_or("").trim();
    mynote_core::clip::validate_clip_image_mime(base_mime).ok()?;
    decode_bgra_render_image(raw_bytes)
}

/// Decode a strict-bitmap `data:image/{png,jpeg,webp,gif};base64,...` thumbnail into GPUI
/// BGRA `RenderImage`. Rejects SVG and unknown/corrupt payloads.
pub fn decode_safe_clip_thumbnail(data_url: &str) -> Option<(Arc<RenderImage>, u32, u32)> {
    let trimmed = data_url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let prefix_len = if lower.starts_with("data:image/png;base64,") {
        "data:image/png;base64,".len()
    } else if lower.starts_with("data:image/jpeg;base64,") {
        "data:image/jpeg;base64,".len()
    } else if lower.starts_with("data:image/webp;base64,") {
        "data:image/webp;base64,".len()
    } else if lower.starts_with("data:image/gif;base64,") {
        "data:image/gif;base64,".len()
    } else {
        return None;
    };

    let b64_payload = trimmed.get(prefix_len..)?.trim();
    let raw_bytes = B64.decode(b64_payload).ok()?;
    decode_bgra_render_image(&raw_bytes)
}

const MAX_FULL_CLIP_IMAGES_CACHED: usize = 8;

#[derive(Clone, Default)]
pub struct ClipFullImageCache {
    inner: Arc<Mutex<(BTreeMap<String, (Arc<RenderImage>, u32, u32)>, VecDeque<String>)>>,
}

impl fmt::Debug for ClipFullImageCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = self.inner.lock().map(|g| g.0.len()).unwrap_or(0);
        f.debug_struct("ClipFullImageCache")
            .field("entries", &len)
            .finish()
    }
}

impl ClipFullImageCache {
    pub fn get(&self, clip_id: &str) -> Option<(Arc<RenderImage>, u32, u32)> {
        let mut guard = self.inner.lock().ok()?;
        let val = guard.0.get(clip_id).cloned()?;
        guard.1.retain(|id| id != clip_id);
        guard.1.push_back(clip_id.to_string());
        Some(val)
    }

    pub fn insert(&self, clip_id: String, image: Arc<RenderImage>, width: u32, height: u32) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.0.insert(clip_id.clone(), (image, width, height));
            guard.1.retain(|id| id != &clip_id);
            guard.1.push_back(clip_id);
            while guard.1.len() > MAX_FULL_CLIP_IMAGES_CACHED {
                if let Some(evicted) = guard.1.pop_front() {
                    guard.0.remove(&evicted);
                }
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.0.clear();
            guard.1.clear();
        }
    }
}

#[derive(Clone, Default)]
pub struct ClipThumbnailCache {
    inner: Arc<Mutex<BTreeMap<String, Option<(Arc<RenderImage>, u32, u32)>>>>,
}

impl fmt::Debug for ClipThumbnailCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = self.inner.lock().map(|g| g.len()).unwrap_or(0);
        f.debug_struct("ClipThumbnailCache")
            .field("entries", &len)
            .finish()
    }
}

impl ClipThumbnailCache {
    pub fn get_or_decode(
        &self,
        clip_id: &str,
        data_url: Option<&str>,
    ) -> Option<(Arc<RenderImage>, u32, u32)> {
        let url = data_url?;
        if let Ok(guard) = self.inner.lock() {
            if let Some(cached) = guard.get(clip_id) {
                return cached.clone();
            }
        }
        let decoded = decode_safe_clip_thumbnail(url);
        if let Ok(mut guard) = self.inner.lock() {
            if guard.len() > 256 {
                guard.clear();
            }
            guard.insert(clip_id.to_string(), decoded.clone());
        }
        decoded
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipCleanupRule {
    #[default]
    OlderThan30Days,
    OlderThan7Days,
    KeepLatest200,
    ImagesOnly,
    All,
}

impl ClipCleanupRule {
    pub fn build_prune_request(
        self,
        scope: ClipDeleteScope,
        dry_run: bool,
    ) -> Option<ClipPruneRequest> {
        let mut req = ClipPruneRequest {
            scope: Some(scope),
            dry_run,
            ..Default::default()
        };
        match self {
            Self::OlderThan30Days => req.before_days = Some(30),
            Self::OlderThan7Days => req.before_days = Some(7),
            Self::KeepLatest200 => req.keep_latest = Some(200),
            Self::ImagesOnly => req.kind = Some("image".to_string()),
            Self::All => return None,
        }
        Some(req)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ClipboardDrawerState {
    pub locale: crate::prefs::Locale,
    pub items: Vec<ClipItemDto>,
    pub has_more: bool,
    pub total_count: usize,
    pub filter_kind: Option<String>,
    pub search_query: String,
    pub has_undo: bool,
    pub watch: ClipWatchConfigDto,
    pub rejected_svg_count: u64,
    pub local_blob_bytes: u64,
    pub local_blob_files: usize,
    pub uncached_blob_items: usize,
    pub cloud_quota: Option<CloudClipQuotaDto>,
    pub lightbox_clip_id: Option<String>,
    pub lightbox_loading: bool,
    pub lightbox_error: Option<String>,
    pub cleanup_open: bool,
    pub cleanup_scope: ClipDeleteScope,
    pub cleanup_rule: ClipCleanupRule,
    pub cleanup_preview_text: Option<String>,
    pub cleanup_error: Option<String>,
    pub cleanup_busy: bool,
    pub thumb_cache: ClipThumbnailCache,
    pub full_image_cache: ClipFullImageCache,
}

impl ClipboardDrawerState {
    /// Apply a `/v1/local/clip` response while enforcing the strict bitmap MIME whitelist
    /// (silently rejecting any `image/svg+xml` image entries or SVG thumbnail URLs).
    pub fn apply_page(&mut self, page: ClipListResponse, append: bool) {
        let mut safe_items = Vec::with_capacity(page.items.len());
        for mut item in page.items {
            if item.kind == "image" && mynote_core::clip::validate_clip_image_mime(&item.mime).is_err()
            {
                self.rejected_svg_count += 1;
                continue;
            }
            if let Some(ref thumb) = item.thumb_data_url {
                if thumb.to_ascii_lowercase().starts_with("data:image/svg") {
                    item.thumb_data_url = None;
                    self.rejected_svg_count += 1;
                }
            }
            safe_items.push(item);
        }
        if append {
            for item in safe_items {
                if !self.items.iter().any(|x| x.clip_id == item.clip_id) {
                    self.items.push(item);
                }
            }
        } else {
            self.thumb_cache.clear();
            self.items = safe_items;
        }
        self.has_more = page.has_more;
        self.total_count = page.total_count;
        self.has_undo = page.has_undo;
        self.local_blob_bytes = page.local_blob_bytes;
        self.local_blob_files = page.local_blob_files;
        self.uncached_blob_items = page.uncached_blob_items;
        if page.cloud_quota.is_some() {
            self.cloud_quota = page.cloud_quota;
        }
        self.watch = ClipWatchConfigDto {
            watch_enabled: page.watch_enabled,
            watch_paused: page.watch_paused,
            auto_apply_mirror: page.auto_apply_mirror,
        };
    }

    pub fn next_cursor(&self) -> Option<&str> {
        if self.has_more {
            self.items.last().map(|i| i.clip_id.as_str())
        } else {
            None
        }
    }
}

#[derive(Clone, Default)]
pub struct ClipboardPanelActions {
    pub on_search_change: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_filter_kind: Option<Rc<dyn Fn(Option<String>, &mut Window, &mut App)>>,
    pub on_load_more: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_promote: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_apply_copy: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_delete: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_undo: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_watch_enabled: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_toggle_watch_paused: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_open_lightbox: Option<Rc<dyn Fn(Option<String>, &mut Window, &mut App)>>,
    pub on_toggle_cleanup: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_select_cleanup_scope: Option<Rc<dyn Fn(ClipDeleteScope, &mut Window, &mut App)>>,
    pub on_select_cleanup_rule: Option<Rc<dyn Fn(ClipCleanupRule, &mut Window, &mut App)>>,
    pub on_cleanup_preview: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_cleanup_execute: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_refresh: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub search_input: Option<Entity<InputState>>,
}

#[derive(Clone, Debug, Default)]
pub struct HistoryPanelState {
    pub locale: crate::prefs::Locale,
    pub block_id: Option<String>,
    pub is_locked_block: bool,
    pub entries: Vec<HistoryEntryDto>,
    pub selected_op_id: Option<String>,
    pub selected_snapshot_text: Option<Zeroizing<String>>,
    pub current_text: Option<Zeroizing<String>>,
    pub word_diff: Option<InlineWordDiff>,
}

impl HistoryPanelState {
    pub fn load_comparison(&mut self, op_id: String, historical: String, current: String) {
        let diff = compute_inline_word_diff(&historical, &current);
        self.selected_op_id = Some(op_id);
        self.selected_snapshot_text = Some(Zeroizing::new(historical));
        self.current_text = Some(Zeroizing::new(current));
        self.word_diff = Some(diff);
    }

    /// Zeroize and scrub all plaintext snapshots and word-diff segments immediately on Vault lock.
    pub fn scrub_if_locked_block(&mut self) {
        if self.is_locked_block {
            if let Some(mut s) = self.selected_snapshot_text.take() {
                s.zeroize();
            }
            if let Some(mut s) = self.current_text.take() {
                s.zeroize();
            }
            if let Some(mut diff) = self.word_diff.take() {
                for seg in &mut diff.segments {
                    seg.text.zeroize();
                }
            }
            self.selected_op_id = None;
        }
    }

    pub fn contains_canary(&self, canary: &str) -> bool {
        self.selected_snapshot_text
            .as_deref()
            .is_some_and(|s| s.contains(canary))
            || self
                .current_text
                .as_deref()
                .is_some_and(|s| s.contains(canary))
            || self
                .word_diff
                .as_ref()
                .is_some_and(|d| d.segments.iter().any(|s| s.text.contains(canary)))
    }
}

#[derive(Clone, Default)]
pub struct HistoryPanelActions {
    pub on_select_op: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_revert_to_op: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_refresh: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Clone, Debug)]
pub struct PendingTrashConfirmation {
    pub action: String,
    pub confirm_nonce: String,
    pub key_count: usize,
    pub target_block_ids: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TrashPanelState {
    pub locale: crate::prefs::Locale,
    pub items: Vec<TrashItemDto>,
    pub pending_confirm: Option<PendingTrashConfirmation>,
    pub pending_confirm_count: usize,
    pub next_shred_ms: Option<i64>,
}

impl TrashPanelState {
    pub fn set_prepared(
        &mut self,
        resp: TrashActionPrepareResponse,
        target_block_ids: Vec<String>,
    ) {
        self.pending_confirm = Some(PendingTrashConfirmation {
            action: resp.action,
            confirm_nonce: resp.confirm_nonce,
            key_count: resp.key_count,
            target_block_ids,
        });
    }

    pub fn take_pending_nonce(&mut self) -> Option<PendingTrashConfirmation> {
        self.pending_confirm.take()
    }
}

#[derive(Clone, Default)]
pub struct TrashPanelActions {
    pub on_restore: Option<Rc<dyn Fn(String, bool, &mut Window, &mut App)>>,
    pub on_prepare_shred: Option<Rc<dyn Fn(String, Vec<String>, &mut Window, &mut App)>>,
    pub on_commit_pending: Option<Rc<dyn Fn(PendingTrashConfirmation, &mut Window, &mut App)>>,
    pub on_cancel_pending: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_refresh: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpaceOnboardTab {
    #[default]
    Create,
    Claim,
    Recover,
}

#[derive(Clone, Debug)]
pub struct PendingDeviceConfirmation {
    pub action: String,
    pub confirm_nonce: String,
    pub summary: serde_json::Value,
}

#[derive(Clone, Debug, Default)]
pub struct SpaceDevicePanelState {
    pub locale: crate::prefs::Locale,
    pub loading: bool,
    pub(crate) load_error: Option<String>,
    pub show_revoked: bool,
    pub devices_json: Option<serde_json::Value>,
    pub unclaimed_fresh: bool,
    pub space_id: Option<String>,
    pub space_locator: Option<String>,
    pub pending_confirm: Option<PendingDeviceConfirmation>,
    pub transient_recovery_words: Option<Zeroizing<String>>,
    pub active_onboard_tab: SpaceOnboardTab,
    pub active_qr_svg: Option<Zeroizing<String>>,
    pub active_pairing_code: Option<Zeroizing<String>>,
    pub sync_url: Option<String>,
    pub space_quota: Option<SpaceQuotaDto>,
    pub revoke_reason: String,
    pub revoke_confirm_self: bool,
}

impl SpaceDevicePanelState {
    pub fn set_prepared(&mut self, action: String, resp: DeviceActionPrepareResponse) {
        self.pending_confirm = Some(PendingDeviceConfirmation {
            action,
            confirm_nonce: resp.confirm_nonce,
            summary: resp.summary,
        });
    }

    pub fn parsed_devices(&self) -> Vec<DeviceInfoDto> {
        let Some(ref val) = self.devices_json else {
            return Vec::new();
        };
        if let Some(arr) = val.get("devices").and_then(|v| v.as_array()) {
            return arr
                .iter()
                .filter_map(|item| serde_json::from_value::<DeviceInfoDto>(item.clone()).ok())
                .collect();
        }
        if let Some(arr) = val.as_array() {
            return arr
                .iter()
                .filter_map(|item| serde_json::from_value::<DeviceInfoDto>(item.clone()).ok())
                .collect();
        }
        Vec::new()
    }

    pub fn clear_sensitive(&mut self) {
        if let Some(mut words) = self.transient_recovery_words.take() {
            words.zeroize();
        }
        if let Some(mut qr) = self.active_qr_svg.take() {
            qr.zeroize();
        }
        if let Some(mut code) = self.active_pairing_code.take() {
            code.zeroize();
        }
    }
}

impl Drop for SpaceDevicePanelState {
    fn drop(&mut self) {
        self.clear_sensitive();
    }
}

#[derive(Clone, Default)]
pub struct DevicesPanelActions {
    pub on_select_onboard_tab: Option<Rc<dyn Fn(SpaceOnboardTab, &mut Window, &mut App)>>,
    pub on_prepare_space_create: Option<Rc<dyn Fn(String, Option<String>, &mut Window, &mut App)>>,
    pub on_prepare_space_claim: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_prepare_space_recover:
        Option<Rc<dyn Fn(String, String, Option<String>, bool, &mut Window, &mut App)>>,
    pub on_prepare_add_device: Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>>,
    pub on_prepare_revoke_device: Option<Rc<dyn Fn(String, String, bool, &mut Window, &mut App)>>,
    pub on_commit_pending: Option<Rc<dyn Fn(PendingDeviceConfirmation, &mut Window, &mut App)>>,
    pub on_cancel_pending: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_clear_transient_secrets: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_revoke_existing: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_toggle_revoke_confirm_self: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_toggle_show_revoked: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_sync_now: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_refresh: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub invite_code_input: Option<Entity<InputState>>,
    pub device_name_input: Option<Entity<InputState>>,
    pub pairing_code_input: Option<Entity<InputState>>,
    pub space_locator_input: Option<Entity<InputState>>,
    pub recovery_words_input: Option<Entity<InputState>>,
    pub revoke_existing_on_recover: bool,
}

/// Interactive Vault unlock & macOS biometric (Touch ID / Owner Auth) panel state.
#[derive(Clone, Debug)]
pub struct VaultPanelState {
    pub open: bool,
    pub availability: BiometricAvailability,
    pub enrolled: bool,
    pub enroll_on_passphrase_unlock: bool,
    pub auth_in_flight: Option<u64>,
    pub auth_req_seq: u64,
    pub pending_rekey: Option<BiometricPassKeyRecord>,
    pub error_message: Option<String>,
    pub info_message: Option<String>,
}

impl Default for VaultPanelState {
    fn default() -> Self {
        Self {
            open: false,
            availability: BiometricAvailability::default(),
            enrolled: false,
            enroll_on_passphrase_unlock: false,
            auth_in_flight: None,
            auth_req_seq: 0,
            pending_rekey: None,
            error_message: None,
            info_message: None,
        }
    }
}

impl VaultPanelState {
    pub fn next_auth_req_id(&mut self) -> u64 {
        self.auth_req_seq = self.auth_req_seq.saturating_add(1);
        self.auth_in_flight = Some(self.auth_req_seq);
        self.auth_req_seq
    }

    pub fn invalidate_in_flight_auth(&mut self) {
        self.auth_req_seq = self.auth_req_seq.saturating_add(1);
        self.auth_in_flight = None;
    }

    /// Zeroize transient rekey material and invalidate any in-flight biometric callback.
    pub fn clear_sensitive(&mut self) {
        self.invalidate_in_flight_auth();
        if let Some(mut rec) = self.pending_rekey.take() {
            rec.zeroize();
        }
        self.error_message = None;
        self.info_message = None;
    }
}

impl Drop for VaultPanelState {
    fn drop(&mut self) {
        self.clear_sensitive();
    }
}

// ---------- Plugin Manager State & 3-step Scenario 试玩 ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginOptionKind {
    String,
    Number,
    Boolean,
    Secret,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PluginOptionSpec {
    pub key: String,
    pub label: String,
    pub description: Option<String>,
    pub kind: PluginOptionKind,
    pub required: bool,
    pub default_value: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginActionSpec {
    pub slot: PluginSlot,
    pub action_id: String,
    pub title: String,
    pub languages: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginScenarioStep {
    pub step_index: usize,
    pub title: String,
    pub description: String,
    pub sample_lang: String,
    pub sample_content: String,
    pub slot: PluginSlot,
    pub action_id: String,
}

#[derive(Clone, Debug)]
pub struct PluginCatalogItem {
    pub summary: PluginSummaryDto,
    pub options: Vec<PluginOptionSpec>,
    pub option_values: BTreeMap<String, serde_json::Value>,
    pub effective_values: BTreeMap<String, serde_json::Value>,
    pub configured_secrets: Vec<String>,
    pub actions: Vec<PluginActionSpec>,
    pub scenarios: Vec<PluginScenarioStep>,
}

pub fn localized_plugin_title_and_desc(
    id: &str,
    fallback_name: &str,
    fallback_desc: Option<&str>,
    is_zh: bool,
) -> (String, Option<String>) {
    if !is_zh {
        return (
            fallback_name.to_string(),
            fallback_desc.map(ToString::to_string),
        );
    }
    let mapped = match id {
        "agent-board" => Some((
            "跨端 Agent 协同看板",
            "基于端到端加密同步与乐观锁的多机 Agent 任务看板：支持一键初始化专属看板、防撞单认领与交棒、Mermaid 状态流转图检视及保存事件提醒。",
        )),
        "calc" => Some((
            "反应式活算纸",
            "离线精确小数与变量表达式求值：支持行内结果注解、结果表格与原位替换，兼容保险库加密块。",
        )),
        "clip-inbox" => Some((
            "剪贴板灵感分拣收件箱",
            "自动或手动将剪贴板内容按规则归类到指定笔记收件箱，并可配置来源设备与触发前缀。",
        )),
        "dead-drop" => Some((
            "端到端单向盲投递信箱",
            "零信任加密单向投递与离线载荷解封，适合跨设备/外部安全交接。",
        )),
        "dev-toolkit" => Some((
            "研发排版与编解码工作台",
            "零导入离线 JSON/YAML 对比、JWT 解码、Base64/URL 编解码与时间格式化，兼容保险库加密块。",
        )),
        "html-capsule" => Some((
            "离线单文件简报与加密密囊",
            "将笔记导出为零外部依赖的离线 HTML 简报或口令加密单文件密囊。",
        )),
        "json-inspect" => Some((
            "JSON 规范化与结构检视",
            "按键名排序规范化 JSON，提供扁平路径 KV 检视与表格视图，兼容保险库加密块。",
        )),
        "micro-handoff" => Some((
            "跨桌面瞬时微接力",
            "无落盘端到端加密跨桌面瞬时接力通道，支持桌面提醒与设备标签。",
        )),
        "oplog-timeline" => Some((
            "OpLog 变更时间线与换机审计",
            "可视化审阅本地与跨设备操作日志时间线及换机审计摘要。",
        )),
        "piclist" => Some((
            "PicList 图床自动上传与文章转存",
            "专为 Markdown 块打造的 PicList HTTP 图床插件：支持粘贴截图零本地备份直传 PicList、一键下载并转存文章外链与 HTML <img> 图片，并通过同源白名单代理安全内联展示（禁止 SVG 与保险库密文外发）。",
        )),
        "query-runner" => Some((
            "安全 HTTP 与只读 SQL 执行器",
            "内置防 SSRF 的受控 HTTP 请求与隔离只读 SQLite 查询执行器。",
        )),
        "bi-translate" => Some((
            "大模型双向交错翻译与词典",
            "面向普通 Markdown 与文本块的通用大模型双向翻译与词典插件：接入任意 OpenAI 兼容端点（云端 HTTPS 或本机/局域网/Tailscale），支持双向自动语种切换、单词/短语词典模式、SSE 流式重组与代码块无损保留。",
        )),
        "quick-excerpt" => Some((
            "选中内容一键摘录至默认笔记本",
            "在任意应用中选中片段后按下全局摘录热键，自动去缩进、识别语言并可选包裹引用格式，静默写入默认笔记本（如 inbox）。",
        )),
        "ahub-routines" => Some((
            "Agent Hub 定时例程管家",
            "在专属端到端加密笔记本中管理、校验与检视 ahub-assistant 声明式定时例程（ahub-routine/v1）。",
        )),
        _ => None,
    };
    if let Some((title, desc)) = mapped {
        (title.to_string(), Some(desc.to_string()))
    } else {
        (
            fallback_name.to_string(),
            fallback_desc.map(ToString::to_string),
        )
    }
}

pub fn localized_plugin_short_name(id: &str, fallback_name: &str, is_zh: bool) -> String {
    if !is_zh {
        let short = match id {
            "agent-board" => Some("Agent Board"),
            "calc" => Some("Calculator"),
            "clip-inbox" => Some("Clip Inbox"),
            "dead-drop" => Some("Dead Drop"),
            "dev-toolkit" => Some("Dev Toolkit"),
            "html-capsule" => Some("HTML Capsule"),
            "json-inspect" => Some("JSON Inspect"),
            "micro-handoff" => Some("Micro Handoff"),
            "oplog-timeline" => Some("OpLog Timeline"),
            "piclist" => Some("PicList"),
            "query-runner" => Some("Query Runner"),
            "bi-translate" => Some("LLM Translate"),
            "quick-excerpt" => Some("Quick Excerpt"),
            "ahub-routines" => Some("Routines"),
            _ => None,
        };
        return short.unwrap_or(fallback_name).to_string();
    }
    let short = match id {
        "agent-board" => Some("协同看板"),
        "calc" => Some("活算纸"),
        "clip-inbox" => Some("灵感收件箱"),
        "dead-drop" => Some("盲投递信箱"),
        "dev-toolkit" => Some("研发工具箱"),
        "html-capsule" => Some("离线密囊"),
        "json-inspect" => Some("JSON 检视"),
        "micro-handoff" => Some("微接力"),
        "oplog-timeline" => Some("OpLog 时间线"),
        "piclist" => Some("PicList"),
        "query-runner" => Some("查询执行器"),
        "bi-translate" => Some("双向翻译"),
        "quick-excerpt" => Some("一键摘录"),
        "ahub-routines" => Some("定时例程"),
        _ => None,
    };
    short.unwrap_or(fallback_name).to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginActionDisplayMeta {
    pub title: String,
    pub description: String,
    pub slot_label: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockPluginMenuAction {
    pub plugin_id: String,
    pub plugin_name: String,
    pub slot: PluginSlot,
    pub action_id: String,
    pub title: String,
    pub description: String,
    pub slot_label: &'static str,
    pub raw_title: String,
    pub languages: Vec<String>,
    pub is_tier2: bool,
    pub is_lang_specific: bool,
    pub disabled_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockPluginMenuGroup {
    pub plugin_id: String,
    pub plugin_name: String,
    pub is_tier2: bool,
    pub is_exec: bool,
    pub items: Vec<BlockPluginMenuAction>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockPluginMenuData {
    pub groups: Vec<BlockPluginMenuGroup>,
    pub total_actions: usize,
    pub hidden_tier1_count: usize,
}

fn slot_label_for(slot: PluginSlot, is_zh: bool) -> &'static str {
    match (slot, is_zh) {
        (PluginSlot::Transform, true) => "改写",
        (PluginSlot::Transform, false) => "Transform",
        (PluginSlot::Inspector, true) => "检视",
        (PluginSlot::Inspector, false) => "Inspect",
        (PluginSlot::Command, true) => "命令",
        (PluginSlot::Command, false) => "Command",
        (PluginSlot::Reactor, true) => "响应",
        (PluginSlot::Reactor, false) => "Reactor",
    }
}

pub fn format_required_languages_hint(languages: &[String], is_zh: bool) -> String {
    if languages.is_empty() {
        return if is_zh {
            "适用于所有块".to_string()
        } else {
            "Works on any block".to_string()
        };
    }
    let joined = languages.join("/");
    if is_zh {
        format!("仅支持 {joined} 块")
    } else {
        format!("Requires {joined} block")
    }
}

/// Deduplicate actions contributed to multiple slots with the same `(action_id, is_global)`
/// so Command Palette, Block Submenu, and Plugin Manager never show duplicate rows.
pub fn deduplicated_plugin_actions(actions: &[PluginActionSpec]) -> Vec<PluginActionSpec> {
    fn slot_rank(slot: PluginSlot) -> u8 {
        match slot {
            PluginSlot::Inspector => 3,
            PluginSlot::Command => 2,
            PluginSlot::Transform => 1,
            PluginSlot::Reactor => 0,
        }
    }

    let mut out: Vec<PluginActionSpec> = Vec::new();
    let mut keys: Vec<(String, bool)> = Vec::new();
    for act in actions {
        let key = (act.action_id.clone(), act.languages.is_empty());
        if let Some(pos) = keys.iter().position(|k| k == &key) {
            let existing = &mut out[pos];
            // Merge language filters (empty = universal)
            if existing.languages.is_empty() || act.languages.is_empty() {
                existing.languages.clear();
            } else {
                for lang in &act.languages {
                    if !existing
                        .languages
                        .iter()
                        .any(|l| l.eq_ignore_ascii_case(lang))
                    {
                        existing.languages.push(lang.clone());
                    }
                }
            }
            if slot_rank(act.slot) > slot_rank(existing.slot) {
                existing.slot = act.slot;
                existing.title = act.title.clone();
            }
        } else {
            keys.push(key);
            out.push(act.clone());
        }
    }
    out
}

pub fn localized_plugin_action_meta(
    plugin_id: &str,
    slot: PluginSlot,
    action_id: &str,
    fallback_title: &str,
    languages: &[String],
    plugin_desc: Option<&str>,
    is_zh: bool,
) -> PluginActionDisplayMeta {
    let custom: Option<(&'static str, &'static str, Option<&'static str>)> = match (plugin_id, slot, action_id, is_zh) {
        // PicList
        ("piclist", PluginSlot::Inspector, "inspect-images", true) => Some((
            "盘点文章图片外链与转存状态",
            "只读扫描 Markdown 图片与 <img> 标签（跳过代码块），列出待转存或已托管状态。",
            Some("检视"),
        )),
        ("piclist", PluginSlot::Inspector, "inspect-images", false) => Some((
            "Inspect Markdown Image Links",
            "Read-only audit of Markdown & <img> links (skips code fences) showing hosted vs pending status.",
            Some("Inspect"),
        )),
        ("piclist", _, "check-health", true) => Some((
            "检测 PicList 服务心跳与图床配置",
            "探测 PicList /heartbeat 连通性，并查看当前激活图床、白名单域名与跳过域名。",
            Some("命令"),
        )),
        ("piclist", _, "check-health", false) => Some((
            "Check PicList Heartbeat & Config",
            "Probe PicList /heartbeat connectivity and view active picbed, allowlisted hosts, and skip domains.",
            Some("Command"),
        )),
        ("piclist", _, "localize-images", true) => Some((
            "下载并转存文章外链图片至 PicList",
            "下载外链位图（禁 SVG）并上传至 PicList，原地将链接和 <img> 替换为图床永久地址。",
            Some("改写"),
        )),
        ("piclist", _, "localize-images", false) => Some((
            "Localize External Images to PicList",
            "Download external raster images (no SVG), upload to PicList, and rewrite links & <img> in place.",
            Some("Transform"),
        )),

        // Calc
        ("calc", PluginSlot::Inspector, "eval-gutter", true) => Some((
            "行内实时计算胶囊注解",
            "只读在每行末尾显示公式求值胶囊，点击结果即可复制，不改动正文内容。",
            Some("检视"),
        )),
        ("calc", PluginSlot::Inspector, "eval-gutter", false) => Some((
            "Inline Formula Gutter",
            "Show read-only calculated result pills beside each expression line with click-to-copy.",
            Some("Inspect"),
        )),
        ("calc", _, "eval-table", true) => Some((
            "将变量与算式汇总为结果表",
            "只读弹窗汇总当前块内所有变量赋值与表达式求值结果表格。",
            Some("命令"),
        )),
        ("calc", _, "eval-table", false) => Some((
            "Evaluate Expressions as Table",
            "Summarize all variable assignments and expression results into a read-only table view.",
            Some("Command"),
        )),
        ("calc", _, "eval-replace", true) => Some((
            "求值并写回表达式结果",
            "计算当前块中的变量与表达式，并在行尾写回/更新求值结果。",
            Some("改写"),
        )),
        ("calc", _, "eval-replace", false) => Some((
            "Evaluate & Write Back Results",
            "Evaluate variables and math expressions and write inline results back into the block.",
            Some("Transform"),
        )),

        // JSON Inspect
        ("json-inspect", _, "canonical-json", true) => Some((
            "规范化缩进并按字典序重排键名",
            "递归按字典序排列 JSON 键名并格式化缩进（支持 JSON/JSONL 原地替换）。",
            Some("改写"),
        )),
        ("json-inspect", _, "canonical-json", false) => Some((
            "Canonicalize & Sort JSON Keys",
            "Recursively sort JSON keys alphabetically and format indentation in place (JSON/JSONL).",
            Some("Transform"),
        )),
        ("json-inspect", _, "inspect-kv", true) => Some((
            "展开扁平化键值路径视图",
            "只读将嵌套 JSON 展开为 dot-path 键值对列表，便于快速查找与复制字段。",
            Some("检视"),
        )),
        ("json-inspect", _, "inspect-kv", false) => Some((
            "Inspect Flattened JSON Paths",
            "Flatten nested JSON into a read-only key/value path view for quick lookup and copying.",
            Some("Inspect"),
        )),
        ("json-inspect", _, "inspect-table", true) => Some((
            "以二维表格检视 JSON 记录",
            "只读将 JSON 数组或 JSONL 多行记录解析为可浏览的列对齐表格。",
            Some("检视"),
        )),
        ("json-inspect", _, "inspect-table", false) => Some((
            "Inspect JSON Records as Table",
            "Render a JSON array or JSONL lines into a read-only column-aligned table.",
            Some("Inspect"),
        )),

        // Dev Toolkit
        ("dev-toolkit", _, "base64-encode", true) => Some((
            "Base64 编码（原地替换）",
            "将当前块文本编码为 Base64 字符串并原地写回。",
            Some("改写"),
        )),
        ("dev-toolkit", _, "base64-encode", false) => Some((
            "Base64 Encode",
            "Encode block text as Base64 and replace the block content in place.",
            Some("Transform"),
        )),
        ("dev-toolkit", _, "base64-decode", true) => Some((
            "Base64 解码（兼容 URL-Safe）",
            "将标准或 URL-Safe Base64 内容解码为 UTF-8 文本并原地写回。",
            Some("改写"),
        )),
        ("dev-toolkit", _, "base64-decode", false) => Some((
            "Base64 Decode",
            "Decode standard or URL-safe Base64 back to UTF-8 text in place.",
            Some("Transform"),
        )),
        ("dev-toolkit", _, "url-encode", true) => Some((
            "URL 百分号编码",
            "对当前文本执行 RFC 3986 百分号编码并原地写回。",
            Some("改写"),
        )),
        ("dev-toolkit", _, "url-encode", false) => Some((
            "URL Percent-Encode",
            "Percent-encode block text and replace the block content in place.",
            Some("Transform"),
        )),
        ("dev-toolkit", _, "url-decode", true) => Some((
            "URL 百分号解码",
            "解码 URL 百分号转义字符并原地写回原文。",
            Some("改写"),
        )),
        ("dev-toolkit", _, "url-decode", false) => Some((
            "URL Percent-Decode",
            "Decode URL percent-escapes back to plain text in place.",
            Some("Transform"),
        )),
        ("dev-toolkit", _, "semantic-diff", true) => Some((
            "双段文本 / JSON 语义对比",
            "只读按分隔线（===）或键规范化对比两段文本/JSON 差异。",
            Some("检视"),
        )),
        ("dev-toolkit", _, "semantic-diff", false) => Some((
            "Semantic Diff",
            "Read-only canonical JSON/text diff across two sections split by delimiter (===).",
            Some("Inspect"),
        )),
        ("dev-toolkit", _, "inspect-tokens", true) => Some((
            "解析 JWT / 时间戳 / URL / CIDR / Cron",
            "只读离线提取并解码块内的 JWT 载荷、Unix 时间戳、URL 参数、CIDR 网段与 Cron。",
            Some("检视"),
        )),
        ("dev-toolkit", _, "inspect-tokens", false) => Some((
            "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)",
            "Read-only offline decoder for JWT payloads, timestamps, URLs, CIDRs, and Cron expressions.",
            Some("Inspect"),
        )),
        ("dev-toolkit", _, "inline-hints", true) => Some((
            "行内标注时间戳、CIDR 与 JWT",
            "只读在每行末尾以行内胶囊显示人类可读时间、网段范围与 JWT 到期状态。",
            Some("检视"),
        )),
        ("dev-toolkit", _, "inline-hints", false) => Some((
            "Inline Token & Timestamp Gutter",
            "Show read-only inline pills for timestamps, CIDR ranges, and JWT claims beside each line.",
            Some("Inspect"),
        )),

        // Agent Board
        ("agent-board", _, "init-board", true) => Some((
            "初始化 Agent 任务交接看板",
            "在专用 handoff 笔记本创建标准任务看板 JSON 结构，用于多机协同。",
            Some("命令"),
        )),
        ("agent-board", _, "init-board", false) => Some((
            "Initialize Agent Handoff Board",
            "Create a canonical task board JSON block in the dedicated handoff notebook.",
            Some("Command"),
        )),
        ("agent-board", _, "claim-task", true) => Some((
            "乐观锁认领看板任务",
            "使用 expected_heads 原子认领当前看板中的首个待办任务并更新负责人。",
            Some("命令"),
        )),
        ("agent-board", _, "claim-task", false) => Some((
            "Claim Task on Agent Board",
            "Atomically claim the next open task using expected_heads optimistic locking.",
            Some("Command"),
        )),
        ("agent-board", _, "handoff-task", true) => Some((
            "提交进度并交棒给对端设备",
            "更新任务状态与交接备注并通过端到端同步交付给下一台设备。",
            Some("命令"),
        )),
        ("agent-board", _, "handoff-task", false) => Some((
            "Handoff Task to Peer Agent",
            "Record progress notes and hand off the active task to a peer agent.",
            Some("Command"),
        )),
        ("agent-board", _, "inspect-board", true) => Some((
            "渲染任务看板 Mermaid 流转图",
            "只读生成当前任务看板的状态流转 Mermaid 拓扑图。",
            Some("检视"),
        )),
        ("agent-board", _, "inspect-board", false) => Some((
            "Render Agent Board Mermaid Flow",
            "Render a read-only Mermaid state diagram of tasks on the board.",
            Some("Inspect"),
        )),
        ("agent-board", _, "inspect-board-kv", true) => Some((
            "检视任务责任人与进度摘要",
            "只读统计看板各状态任务数量、当前负责人与交接状态。",
            Some("检视"),
        )),
        ("agent-board", _, "inspect-board-kv", false) => Some((
            "Inspect Agent Board Summary",
            "Show a read-only key/value summary of task counts, owners, and handoff state.",
            Some("Inspect"),
        )),

        // Clip Inbox
        ("clip-inbox", _, "triage-latest", true) => Some((
            "立即分拣匹配剪贴板至收件箱",
            "扫描最近云端/本地文本剪贴板，将匹配前缀的条目去重归档至收件箱笔记本。",
            Some("命令"),
        )),
        ("clip-inbox", _, "triage-latest", false) => Some((
            "Triage Matching Clips into Inbox",
            "Scan recent clipboard items and promote prefix-matching text into the inbox notebook.",
            Some("Command"),
        )),

        // Dead Drop
        ("dead-drop", _, "send-drop", true) => Some((
            "封装并发送加密盲投递信封",
            "将当前块内容封装为 mynote-drop/v1 密文信封并推入受限剪贴板投递通道。",
            Some("命令"),
        )),
        ("dead-drop", _, "send-drop", false) => Some((
            "Send E2EE Dead-Drop Envelope",
            "Seal block content into a mynote-drop/v1 encrypted envelope and push to the relay.",
            Some("Command"),
        )),
        ("dead-drop", _, "render-drop-client", true) => Some((
            "生成外部机器单向投递命令模板",
            "生成零依赖的独立投递脚本片段，供无 SMK 的外部机器单向盲投递。",
            Some("命令"),
        )),
        ("dead-drop", _, "render-drop-client", false) => Some((
            "Render Standalone Drop Client Snippet",
            "Generate a standalone clip-write snippet for blind drops from untrusted machines.",
            Some("Command"),
        )),
        ("dead-drop", _, "inspect-drop", true) => Some((
            "解析检视盲投递信封元数据",
            "只读检查当前 JSON/文本中的盲投递信封版本、载荷摘要与合法性。",
            Some("检视"),
        )),
        ("dead-drop", _, "inspect-drop", false) => Some((
            "Inspect Dead-Drop Envelope",
            "Read-only check of dead-drop envelope metadata, version, and payload structure.",
            Some("Inspect"),
        )),

        // HTML Capsule
        ("html-capsule", _, "export-html", true) => Some((
            "导出零外链离线单文件 HTML",
            "将当前块渲染为不依赖任何外部 CDN 的自包含离线 HTML 简报。",
            Some("命令"),
        )),
        ("html-capsule", _, "export-html", false) => Some((
            "Export Self-Contained Offline HTML",
            "Export the block as a zero-dependency standalone HTML brief.",
            Some("Command"),
        )),
        ("html-capsule", _, "export-capsule", true) => Some((
            "导出 WebCrypto 口令自解密密囊",
            "使用 WebCrypto AES-GCM 口令加密当前块并生成可在浏览器离线自解密的 HTML。",
            Some("命令"),
        )),
        ("html-capsule", _, "export-capsule", false) => Some((
            "Export Encrypted WebCrypto HTML Capsule",
            "Encrypt the block with a passphrase into an offline self-decrypting HTML capsule.",
            Some("Command"),
        )),
        ("html-capsule", _, "preview-html", true) => Some((
            "预览离线 HTML 源码结构",
            "只读预览生成的零外链 HTML 源码与内联样式结构，不写磁盘。",
            Some("检视"),
        )),
        ("html-capsule", _, "preview-html", false) => Some((
            "Preview Self-Contained HTML Source",
            "Read-only preview of the generated standalone HTML source without writing files.",
            Some("Inspect"),
        )),

        // Micro Handoff
        ("micro-handoff", _, "send-handoff", true) => Some((
            "向在线桌面瞬态直推当前块",
            "通过加密瞬态剪贴板通道将当前块内容即时推送到其他在线桌面（不长期留存）。",
            Some("命令"),
        )),
        ("micro-handoff", _, "send-handoff", false) => Some((
            "Send Ephemeral Handoff to Desktops",
            "Push block content over the ephemeral encrypted channel to online peer desktops.",
            Some("Command"),
        )),

        // OpLog Timeline
        ("oplog-timeline", _, "context-handoff", true) => Some((
            "生成近期跨端改动交接摘要",
            "汇总最近跨设备编辑 OpLog 与活动摘要，便于切换设备或交接 Agent 时快速对齐。",
            Some("命令"),
        )),
        ("oplog-timeline", _, "context-handoff", false) => Some((
            "Context Handoff Digest",
            "Summarize recent cross-device OpLog edits for quick device or agent context handoff.",
            Some("Command"),
        )),
        ("oplog-timeline", PluginSlot::Command, "preview-timeline", true) => Some((
            "预览全局 OpLog 编辑会话时间线",
            "只读查看整个笔记库按时间聚合的跨设备操作会话流。",
            Some("命令"),
        )),
        ("oplog-timeline", PluginSlot::Command, "preview-timeline", false) => Some((
            "Preview Global OpLog Timeline",
            "Read-only timeline of cross-device editing sessions across the vault.",
            Some("Command"),
        )),
        ("oplog-timeline", PluginSlot::Inspector, "preview-timeline", true) => Some((
            "检视当前块编辑会话时间线",
            "只读追踪当前块的历史操作设备来源与时间线分布。",
            Some("检视"),
        )),
        ("oplog-timeline", PluginSlot::Inspector, "preview-timeline", false) => Some((
            "Inspect Block Session Timeline",
            "Read-only OpLog session timeline scoped to the current block.",
            Some("Inspect"),
        )),
        ("oplog-timeline", _, "export-postmortem", true) => Some((
            "导出时间线复盘草稿至 postmortem",
            "将近期 OpLog 变更序列整理为结构化 Markdown 复盘草稿并写入 postmortem 笔记本。",
            Some("命令"),
        )),
        ("oplog-timeline", _, "export-postmortem", false) => Some((
            "Export OpLog Postmortem Draft",
            "Compile recent OpLog history into a Markdown postmortem block in the postmortem notebook.",
            Some("Command"),
        )),

        // Query Runner
        ("query-runner", _, "run-http", true) => Some((
            "发送 HTTP 请求并在下方插入响应",
            "执行块内 HTTP 请求（默认防 SSRF 拦截内网）并在当前块下方插入响应结果块。",
            Some("命令"),
        )),
        ("query-runner", _, "run-http", false) => Some((
            "Run HTTP Request & Insert Response",
            "Execute the HTTP request block (with SSRF guard) and insert the response block below.",
            Some("Command"),
        )),
        ("query-runner", _, "run-sql", true) => Some((
            "执行只读 SQL 并插入 Markdown 表格",
            "在隔离或只读 SQLite 上执行查询，并将 Markdown 结果表插在当前块下方。",
            Some("命令"),
        )),
        ("query-runner", _, "run-sql", false) => Some((
            "Run SQL & Insert Markdown Table",
            "Execute read-only SQLite query and insert a Markdown table block below.",
            Some("Command"),
        )),
        ("query-runner", _, "inspect-sql", true) => Some((
            "预览 SQL 查询结果表格",
            "只读运行当前 SQL 查询并在内联面板中预览结果表，不插入新块。",
            Some("检视"),
        )),
        ("query-runner", _, "inspect-sql", false) => Some((
            "Preview SQL Result Table",
            "Run read-only SQL query and preview the table inline without inserting a new block.",
            Some("Inspect"),
        )),

        // Universal LLM Bidirectional Translator & Dictionary
        ("bi-translate", _, "interleave-translate", true) => Some((
            "按段自动双向交错翻译",
            "逐段自动识别语种方向并调用 OpenAI 兼容大模型交错插入译文（单词或短语可按词典模式输出），完整保留代码块、公式与 YAML 头。",
            Some("改写"),
        )),
        ("bi-translate", _, "interleave-translate", false) => Some((
            "Bidirectional Translate & Interleave",
            "Bidirectionally translate prose paragraphs via any OpenAI-compatible LLM (with optional word/phrase dictionary mode) while preserving code and math fences.",
            Some("Transform"),
        )),
        ("bi-translate", _, "preview-bi-diff", true) => Some((
            "只读预览双语交错对照差异",
            "不改动当前笔记块，在检视面板中对比原文与大模型双语交错译文。",
            Some("检视"),
        )),
        ("bi-translate", _, "preview-bi-diff", false) => Some((
            "Preview Bilingual Translation Diff",
            "Preview original vs. bilingual interleaved output without modifying the block.",
            Some("Inspect"),
        )),
        ("bi-translate", _, "dict-lookup", true) => Some((
            "词典查词（单词/短语）",
            "参照 Bob 词典卡片结构输出音标、词性释义、词形变化与双语例句（优先使用选区文本）。",
            Some("检视"),
        )),
        ("bi-translate", _, "dict-lookup", false) => Some((
            "Dictionary Lookup (Word / Phrase)",
            "Output a Bob-style dictionary card with phonetics, POS meanings, inflections, and bilingual examples (prioritizes selection).",
            Some("Inspect"),
        )),
        ("bi-translate", _, "explain-english", true) => Some((
            "六维语法与表达精讲",
            "按句式、语法、固定结构、核心词汇、典故与其他表达方式六个维度生成中文精讲。",
            Some("检视"),
        )),
        ("bi-translate", _, "explain-english", false) => Some((
            "Explain Grammar & Expressions",
            "Generate a 6-part Chinese study breakdown (sentence structure, grammar, idioms, vocabulary, allusions, alternatives).",
            Some("Inspect"),
        )),

        // Quick Excerpt
        ("quick-excerpt", _, "add-to-default-buffer", true) => Some((
            "跨应用摘录选中内容至默认笔记本",
            "通过全局摘录热键提取任意应用中的选中片段，自动去缩进与识别语言后静默追加到默认笔记本。",
            Some("命令"),
        )),
        ("quick-excerpt", _, "add-to-default-buffer", false) => Some((
            "Excerpt External Selection to Default Notebook",
            "Capture selected text from any app via the global excerpt hotkey, dedent, infer language, and silently append to your default notebook.",
            Some("Command"),
        )),

        // Agent Hub Routines Manager
        ("ahub-routines", _, "new-routine", true) => Some((
            "新建 Agent 定时例程块",
            "在专属例程笔记本中插入一条标准 ahub-routine/v1 定时任务模板。",
            Some("命令"),
        )),
        ("ahub-routines", _, "new-routine", false) => Some((
            "New Agent Routine Block",
            "Insert a standard ahub-routine/v1 schedule template into the dedicated routines notebook.",
            Some("Command"),
        )),
        ("ahub-routines", _, "toggle-routine", true) => Some((
            "切换例程启用 / 暂停状态",
            "快速切换当前例程块的 enabled 状态并写回变更。",
            Some("命令"),
        )),
        ("ahub-routines", _, "toggle-routine", false) => Some((
            "Toggle Routine Enabled/Paused",
            "Flip the enabled state of the active routine block and save it back.",
            Some("Command"),
        )),
        ("ahub-routines", _, "inspect-routines-table", true) => Some((
            "总览全部定时例程状态表",
            "只读扫描例程笔记本中的所有定时任务，汇总表达式、时区与启用状态。",
            Some("检视"),
        )),
        ("ahub-routines", _, "inspect-routines-table", false) => Some((
            "Inspect All Routines Overview",
            "Read-only overview table of all routines, cron schedules, timezones, and states.",
            Some("Inspect"),
        )),
        ("ahub-routines", _, "inspect-routine-kv", true) => Some((
            "校验并检视当前例程字段",
            "只读校验当前 ahub-routine/v1 例程块字段完整性并展开结构化键值视图。",
            Some("检视"),
        )),
        ("ahub-routines", _, "inspect-routine-kv", false) => Some((
            "Validate & Inspect Routine",
            "Read-only schema validation and key/value breakdown of the active routine block.",
            Some("Inspect"),
        )),

        _ => None,
    };

    if let Some((title, desc, custom_slot)) = custom {
        return PluginActionDisplayMeta {
            title: title.to_string(),
            description: desc.to_string(),
            slot_label: custom_slot.unwrap_or_else(|| slot_label_for(slot, is_zh)),
        };
    }

    let slot_label = slot_label_for(slot, is_zh);
    let lang_hint = format_required_languages_hint(languages, is_zh);
    let slot_effect = match (slot, is_zh) {
        (PluginSlot::Transform, true) => "原地改写块内容",
        (PluginSlot::Transform, false) => "Transforms block content in place",
        (PluginSlot::Inspector, true) => "只读检视结果（不修改原文）",
        (PluginSlot::Inspector, false) => "Read-only inspection view",
        (PluginSlot::Command, true) => "执行插件命令",
        (PluginSlot::Command, false) => "Executes plugin command",
        (PluginSlot::Reactor, true) => "后台事件响应",
        (PluginSlot::Reactor, false) => "Background event reactor",
    };
    let desc = match plugin_desc.map(str::trim).filter(|s| !s.is_empty()) {
        Some(d) => {
            if is_zh {
                format!("{slot_effect} · {lang_hint} — {d}")
            } else {
                format!("{slot_effect} · {lang_hint} — {d}")
            }
        }
        None => format!("{slot_effect} · {lang_hint}"),
    };
    PluginActionDisplayMeta {
        title: fallback_title.to_string(),
        description: desc,
        slot_label,
    }
}

pub fn build_block_plugin_menu_groups(
    locale: crate::prefs::Locale,
    block_lang: &str,
    block_locked: bool,
    vault_unlocked: bool,
    catalog: &[PluginCatalogItem],
) -> BlockPluginMenuData {
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    let s = t(locale);
    let mut data = BlockPluginMenuData::default();
    let mut specific_groups: Vec<BlockPluginMenuGroup> = Vec::new();
    let mut universal_groups: Vec<BlockPluginMenuGroup> = Vec::new();

    for item in catalog {
        if item.summary.id == "quick-excerpt" {
            continue;
        }
        let is_exec = item.summary.runtime.eq_ignore_ascii_case("exec");
        let is_tier2 = item.summary.tier2_capable && !is_exec;
        let short_name =
            localized_plugin_short_name(&item.summary.id, &item.summary.name, is_zh);
        let (_, loc_desc) = localized_plugin_title_and_desc(
            &item.summary.id,
            &item.summary.name,
            item.summary.description.as_deref(),
            is_zh,
        );

        let deduped = deduplicated_plugin_actions(&item.actions);
        let mut matched_actions: Vec<BlockPluginMenuAction> = Vec::new();
        for act in deduped {
            let is_lang_specific = !act.languages.is_empty();
            let lang_ok = !is_lang_specific
                || act
                    .languages
                    .iter()
                    .any(|cand| cand.eq_ignore_ascii_case(block_lang));
            if !lang_ok {
                continue;
            }
            if block_locked && !is_tier2 {
                data.hidden_tier1_count += 1;
                continue;
            }
            let disabled_reason = if block_locked && is_tier2 && !vault_unlocked {
                Some(s.vault_locked.to_string())
            } else {
                None
            };
            let meta = localized_plugin_action_meta(
                &item.summary.id,
                act.slot,
                &act.action_id,
                &act.title,
                &act.languages,
                loc_desc.as_deref(),
                is_zh,
            );
            matched_actions.push(BlockPluginMenuAction {
                plugin_id: item.summary.id.clone(),
                plugin_name: short_name.clone(),
                slot: act.slot,
                action_id: act.action_id,
                title: meta.title,
                description: meta.description,
                slot_label: meta.slot_label,
                raw_title: act.title,
                languages: act.languages,
                is_tier2,
                is_lang_specific,
                disabled_reason,
            });
        }

        if matched_actions.is_empty() {
            continue;
        }
        // Language-specific actions appear before universal actions within each plugin group.
        matched_actions.sort_by(|a, b| b.is_lang_specific.cmp(&a.is_lang_specific));
        let has_specific = matched_actions.iter().any(|a| a.is_lang_specific);
        data.total_actions += matched_actions.len();
        let group = BlockPluginMenuGroup {
            plugin_id: item.summary.id.clone(),
            plugin_name: short_name,
            is_tier2,
            is_exec,
            items: matched_actions,
        };
        if has_specific {
            specific_groups.push(group);
        } else {
            universal_groups.push(group);
        }
    }

    specific_groups.extend(universal_groups);
    data.groups = specific_groups;
    data
}

pub fn filter_block_plugin_menu_groups(
    data: &BlockPluginMenuData,
    query: &str,
) -> Vec<BlockPluginMenuGroup> {
    let q = query.trim();
    if q.is_empty() {
        return data.groups.clone();
    }
    let mut out = Vec::new();
    for group in &data.groups {
        let mut matched_items = Vec::new();
        for item in &group.items {
            let haystack = format!(
                "{} {} {} {} {} {} {}",
                item.title,
                item.description,
                item.plugin_name,
                item.plugin_id,
                item.raw_title,
                item.action_id,
                item.slot_label
            );
            if crate::buffer_match::match_buffer_name(&haystack, q).is_some() {
                matched_items.push(item.clone());
            }
        }
        if !matched_items.is_empty() {
            out.push(BlockPluginMenuGroup {
                plugin_id: group.plugin_id.clone(),
                plugin_name: group.plugin_name.clone(),
                is_tier2: group.is_tier2,
                is_exec: group.is_exec,
                items: matched_items,
            });
        }
    }
    out
}

impl From<PluginSummaryDto> for PluginCatalogItem {
    fn from(summary: PluginSummaryDto) -> Self {
        let (builtin_actions, scenarios, builtin_options) =
            builtin_plugin_metadata(&summary.id, false);
        let mut actions = Vec::new();
        for t in &summary.contributes.transforms {
            actions.push(PluginActionSpec {
                slot: PluginSlot::Transform,
                action_id: t.id.clone(),
                title: t.title.clone(),
                languages: t.languages.clone(),
            });
        }
        for c in &summary.contributes.commands {
            actions.push(PluginActionSpec {
                slot: PluginSlot::Command,
                action_id: c.id.clone(),
                title: c.title.clone(),
                languages: c.languages.clone(),
            });
        }
        for i in &summary.contributes.inspectors {
            actions.push(PluginActionSpec {
                slot: PluginSlot::Inspector,
                action_id: i.id.clone(),
                title: i.title.clone(),
                languages: i.languages.clone(),
            });
        }
        if actions.is_empty() {
            actions = builtin_actions;
        }
        let options = if !summary.options.is_empty() {
            summary
                .options
                .iter()
                .map(|o| PluginOptionSpec {
                    key: o.key.clone(),
                    label: o.label.clone().unwrap_or_else(|| o.key.clone()),
                    description: o.description.clone(),
                    kind: match o.kind {
                        mynote_core::plugin::PluginOptionKind::String => PluginOptionKind::String,
                        mynote_core::plugin::PluginOptionKind::Number => PluginOptionKind::Number,
                        mynote_core::plugin::PluginOptionKind::Boolean => PluginOptionKind::Boolean,
                        mynote_core::plugin::PluginOptionKind::Secret => PluginOptionKind::Secret,
                    },
                    required: o.required,
                    default_value: o.default.clone(),
                })
                .collect()
        } else {
            builtin_options
        };
        let configured_secrets = summary.configured_secrets.clone();
        Self {
            summary,
            options,
            option_values: BTreeMap::new(),
            effective_values: BTreeMap::new(),
            configured_secrets,
            actions,
            scenarios,
        }
    }
}

fn builtin_plugin_metadata(
    plugin_id: &str,
    is_zh: bool,
) -> (
    Vec<PluginActionSpec>,
    Vec<PluginScenarioStep>,
    Vec<PluginOptionSpec>,
) {
    match plugin_id {
        "calc" => (
            vec![
                PluginActionSpec {
                    slot: PluginSlot::Inspector,
                    action_id: "eval-gutter".to_string(),
                    title: if is_zh {
                        "行内公式求值注解".to_string()
                    } else {
                        "Inline Formula Annotations".to_string()
                    },
                    languages: vec!["calc".into(), "markdown".into(), "text".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "eval-table".to_string(),
                    title: if is_zh {
                        "计算结果表格".to_string()
                    } else {
                        "Evaluation Table".to_string()
                    },
                    languages: vec!["calc".into(), "markdown".into(), "text".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Transform,
                    action_id: "eval-replace".to_string(),
                    title: if is_zh {
                        "原位替换求值结果".to_string()
                    } else {
                        "Replace with Evaluated Results".to_string()
                    },
                    languages: vec!["calc".into()],
                },
            ],
            vec![
                PluginScenarioStep {
                    step_index: 0,
                    title: if is_zh {
                        "步骤 1：载入示例表达式块".to_string()
                    } else {
                        "Step 1: Load sample expression block".to_string()
                    },
                    description: if is_zh {
                        "创建或填充一段包含变量赋值的 calc 文本块，无需联网即可沙箱求值。".to_string()
                    } else {
                        "Insert or populate a calc block with variable assignments for offline sandboxed evaluation.".to_string()
                    },
                    sample_lang: "calc".to_string(),
                    sample_content: "unit_price = 19.5\nqty = 4\nsubtotal = unit_price * qty\nsubtotal * 1.08".to_string(),
                    slot: PluginSlot::Inspector,
                    action_id: "eval-gutter".to_string(),
                },
                PluginScenarioStep {
                    step_index: 1,
                    title: if is_zh {
                        "步骤 2：执行只读/命令求值".to_string()
                    } else {
                        "Step 2: Run read-only / command evaluation".to_string()
                    },
                    description: if is_zh {
                        "调用 calc 沙箱插件的 eval-table 或 eval-gutter，生成精确小数结果。".to_string()
                    } else {
                        "Invoke calc plugin's eval-table or eval-gutter for exact decimal results.".to_string()
                    },
                    sample_lang: "calc".to_string(),
                    sample_content: "unit_price = 19.5\nqty = 4\nsubtotal = unit_price * qty\nsubtotal * 1.08".to_string(),
                    slot: PluginSlot::Command,
                    action_id: "eval-table".to_string(),
                },
                PluginScenarioStep {
                    step_index: 2,
                    title: if is_zh {
                        "步骤 3：审阅表格或复制行内注解".to_string()
                    } else {
                        "Step 3: Inspect table or copy inline pills".to_string()
                    },
                    description: if is_zh {
                        "查看下方表格视图或点击行侧胶囊直接复制计算数值。".to_string()
                    } else {
                        "Inspect the table view below or click any gutter pill to copy the computed value.".to_string()
                    },
                    sample_lang: "calc".to_string(),
                    sample_content: "unit_price = 19.5\nqty = 4\nsubtotal = unit_price * qty\nsubtotal * 1.08".to_string(),
                    slot: PluginSlot::Transform,
                    action_id: "eval-replace".to_string(),
                },
            ],
            vec![PluginOptionSpec {
                key: "precision".to_string(),
                label: if is_zh {
                    "小数精度".to_string()
                } else {
                    "Decimal Precision".to_string()
                },
                description: Some(if is_zh {
                    "最大保留小数位数（0..=8）".to_string()
                } else {
                    "Maximum decimal places (0..=8)".to_string()
                }),
                kind: PluginOptionKind::Number,
                required: false,
                default_value: Some(serde_json::json!(8)),
            }],
        ),
        "json-inspect" => (
            vec![
                PluginActionSpec {
                    slot: PluginSlot::Inspector,
                    action_id: "inspect-kv".to_string(),
                    title: if is_zh {
                        "扁平路径 KV 检视".to_string()
                    } else {
                        "Flat Path KV Inspector".to_string()
                    },
                    languages: vec!["json".into(), "jsonl".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "inspect-table".to_string(),
                    title: if is_zh {
                        "JSON 记录表格视图".to_string()
                    } else {
                        "JSON Records Table".to_string()
                    },
                    languages: vec!["json".into(), "jsonl".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Transform,
                    action_id: "canonical-json".to_string(),
                    title: if is_zh {
                        "按键名排序规范化".to_string()
                    } else {
                        "Canonical Key-Sorted JSON".to_string()
                    },
                    languages: vec!["json".into(), "jsonl".into()],
                },
            ],
            vec![
                PluginScenarioStep {
                    step_index: 0,
                    title: if is_zh {
                        "步骤 1：载入 JSON 样本".to_string()
                    } else {
                        "Step 1: Load JSON sample".to_string()
                    },
                    description: if is_zh {
                        "支持已解锁的保险库加密块，在独立隔离沙箱线程运行。".to_string()
                    } else {
                        "Supports unlocked Vault blocks inside an isolated sandbox thread.".to_string()
                    },
                    sample_lang: "json".to_string(),
                    sample_content: "{\"z_env\":\"prod\",\"a_service\":{\"port\":8443,\"tls\":true}}".to_string(),
                    slot: PluginSlot::Inspector,
                    action_id: "inspect-kv".to_string(),
                },
                PluginScenarioStep {
                    step_index: 1,
                    title: if is_zh {
                        "步骤 2：执行路径检视 / 排序".to_string()
                    } else {
                        "Step 2: Inspect paths / sort keys".to_string()
                    },
                    description: if is_zh {
                        "运行 inspect-kv 展开嵌套字段，或使用 canonical-json 规范化缩进。".to_string()
                    } else {
                        "Run inspect-kv to flatten nested fields or canonical-json to normalize indentation.".to_string()
                    },
                    sample_lang: "json".to_string(),
                    sample_content: "{\"z_env\":\"prod\",\"a_service\":{\"port\":8443,\"tls\":true}}".to_string(),
                    slot: PluginSlot::Transform,
                    action_id: "canonical-json".to_string(),
                },
                PluginScenarioStep {
                    step_index: 2,
                    title: if is_zh {
                        "步骤 3：确认并应用输出".to_string()
                    } else {
                        "Step 3: Review and apply output".to_string()
                    },
                    description: if is_zh {
                        "点击“应用替换”回写规范化结果，或点击 KV 条目复制字段值。".to_string()
                    } else {
                        "Click Apply Replacement to update the block or click any KV entry to copy.".to_string()
                    },
                    sample_lang: "json".to_string(),
                    sample_content: "{\"z_env\":\"prod\",\"a_service\":{\"port\":8443,\"tls\":true}}".to_string(),
                    slot: PluginSlot::Command,
                    action_id: "inspect-table".to_string(),
                },
            ],
            vec![PluginOptionSpec {
                key: "indent".to_string(),
                label: if is_zh {
                    "缩进空格数".to_string()
                } else {
                    "Indent Spaces".to_string()
                },
                description: Some(if is_zh {
                    "0 表示紧凑单行，默认 2".to_string()
                } else {
                    "0 for compact single-line output, default 2".to_string()
                }),
                kind: PluginOptionKind::Number,
                required: false,
                default_value: Some(serde_json::json!(2)),
            }],
        ),
        "piclist" => {
            let sample_md = if is_zh {
                concat!(
                    "# WebGPU 渲染管线剪藏笔记\n\n",
                    "剪藏自技术博客的架构示意图（待转存至 PicList 图床）：\n\n",
                    "![帧图架构示意](https://images.unsplash.com/photo-1518770660439-4636190af475?auto=format&fit=crop&w=900&q=80 \"FrameGraph\")\n\n",
                    "富文本复制进来的 HTML 图片标签也会自动转换为标准 Markdown 语法：\n\n",
                    "<img src=\"https://images.unsplash.com/photo-1558494949-ef010cbdcc31?auto=format&fit=crop&w=900&q=80\" alt=\"机房拓扑快照\" width=\"640\" />\n\n",
                    "```markdown\n",
                    "![代码块中的示例链接绝不会被误改](https://example.com/do-not-touch.png)\n",
                    "```"
                )
            } else {
                concat!(
                    "# WebGPU Render Pipeline Clip Note\n\n",
                    "Architecture diagram clipped from a technical post (ready for PicList upload):\n\n",
                    "![FrameGraph Diagram](https://images.unsplash.com/photo-1518770660439-4636190af475?auto=format&fit=crop&w=900&q=80 \"FrameGraph\")\n\n",
                    "Rich-text HTML image tags are also normalized to standard Markdown syntax:\n\n",
                    "<img src=\"https://images.unsplash.com/photo-1558494949-ef010cbdcc31?auto=format&fit=crop&w=900&q=80\" alt=\"Rack Topology Snapshot\" width=\"640\" />\n\n",
                    "```markdown\n",
                    "![Links inside fenced code blocks are never modified](https://example.com/do-not-touch.png)\n",
                    "```"
                )
            };
            (
                vec![
                    PluginActionSpec {
                        slot: PluginSlot::Inspector,
                        action_id: "inspect-images".to_string(),
                        title: if is_zh {
                            "盘点文章图片外链与转存状态".to_string()
                        } else {
                            "Inspect Markdown Article Image Links".to_string()
                        },
                        languages: vec!["markdown".into(), "md".into()],
                    },
                    PluginActionSpec {
                        slot: PluginSlot::Command,
                        action_id: "check-health".to_string(),
                        title: if is_zh {
                            "检测 PicList 服务心跳与图床配置".to_string()
                        } else {
                            "Check PicList Server Heartbeat & Config".to_string()
                        },
                        languages: vec![],
                    },
                    PluginActionSpec {
                        slot: PluginSlot::Transform,
                        action_id: "localize-images".to_string(),
                        title: if is_zh {
                            "下载并上传文章外链图片至 PicList".to_string()
                        } else {
                            "Download & Upload External Images to PicList".to_string()
                        },
                        languages: vec!["markdown".into(), "md".into()],
                    },
                    PluginActionSpec {
                        slot: PluginSlot::Command,
                        action_id: "localize-images".to_string(),
                        title: if is_zh {
                            "下载并上传文章外链图片至 PicList（命令）".to_string()
                        } else {
                            "Localize External Images to PicList (Command)".to_string()
                        },
                        languages: vec!["markdown".into(), "md".into()],
                    },
                ],
                vec![
                    PluginScenarioStep {
                        step_index: 0,
                        title: if is_zh {
                            "步骤 1：盘点剪藏文章外链与 HTML 图片".to_string()
                        } else {
                            "Step 1: Inspect external Markdown & HTML images".to_string()
                        },
                        description: if is_zh {
                            "载入含外链 Markdown 图片、HTML <img> 与围栏代码块的剪藏样本，自动忽略代码块并列出待转存条目。".to_string()
                        } else {
                            "Load a sample note with Markdown images, HTML <img> tags, and fenced code blocks while safely ignoring code fences.".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Inspector,
                        action_id: "inspect-images".to_string(),
                    },
                    PluginScenarioStep {
                        step_index: 1,
                        title: if is_zh {
                            "步骤 2：检测局域网 PicList 服务心跳".to_string()
                        } else {
                            "Step 2: Check PicList server heartbeat".to_string()
                        },
                        description: if is_zh {
                            "探测 http://192.168.31.254:36677/heartbeat 连通性与当前激活图床配置，也可直接在 Markdown 块按 Cmd/Ctrl+V 粘贴截图直传。".to_string()
                        } else {
                            "Probe http://192.168.31.254:36677/heartbeat connectivity and active image host profile, or paste screenshots via Cmd/Ctrl+V in Markdown blocks.".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Command,
                        action_id: "check-health".to_string(),
                    },
                    PluginScenarioStep {
                        step_index: 2,
                        title: if is_zh {
                            "步骤 3：一键下载外链并转存至 PicList".to_string()
                        } else {
                            "Step 3: Localize external images to PicList".to_string()
                        },
                        description: if is_zh {
                            "执行防盗链下载、位图魔数校验（禁 SVG）、SHA-256 去重上传与链接替换，并在预览中通过白名单代理安全内联展示（本地零备份）。".to_string()
                        } else {
                            "Download images, verify raster magic bytes (SVG blocked), upload to PicList with SHA-256 dedup, and preview via allowlisted proxy (zero local backups).".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Transform,
                        action_id: "localize-images".to_string(),
                    },
                ],
                vec![
                    PluginOptionSpec {
                        key: "endpoint".to_string(),
                        label: if is_zh {
                            "PicList 上传接口地址".to_string()
                        } else {
                            "PicList Upload Endpoint".to_string()
                        },
                        description: Some(if is_zh {
                            "PicList HTTP Server 上传地址，默认 http://192.168.31.254:36677/upload。"
                                .to_string()
                        } else {
                            "PicList HTTP Server upload URL (default: http://192.168.31.254:36677/upload)."
                                .to_string()
                        }),
                        kind: PluginOptionKind::String,
                        required: false,
                        default_value: Some(serde_json::json!(
                            "http://192.168.31.254:36677/upload"
                        )),
                    },
                    PluginOptionSpec {
                        key: "server_key".to_string(),
                        label: if is_zh {
                            "PicList 鉴权密钥".to_string()
                        } else {
                            "PicList Server Key".to_string()
                        },
                        description: Some(if is_zh {
                            "仅在 PicList 开启 Server Key 鉴权时填写（对应 ?key=...），仅加密存于系统凭据库。"
                                .to_string()
                        } else {
                            "Only needed if your PicList server enables Server Key auth (?key=...), stored in the OS credential vault."
                                .to_string()
                        }),
                        kind: PluginOptionKind::Secret,
                        required: false,
                        default_value: None,
                    },
                    PluginOptionSpec {
                        key: "picbed".to_string(),
                        label: if is_zh {
                            "指定图床类型（picbed）".to_string()
                        } else {
                            "Target PicBed Type (picbed)".to_string()
                        },
                        description: Some(if is_zh {
                            "留空即使用 PicList 当前默认图床；仅在需临时覆盖图床类型时填写（如 s3、alist、github、smms、qiniu、webdav）。"
                                .to_string()
                        } else {
                            "Leave blank to use PicList's active default uploader. Set only to override ?picbed= (e.g. s3, alist, github, smms, qiniu, webdav)."
                                .to_string()
                        }),
                        kind: PluginOptionKind::String,
                        required: false,
                        default_value: Some(serde_json::json!("")),
                    },
                    PluginOptionSpec {
                        key: "config_name".to_string(),
                        label: if is_zh {
                            "图床配置方案名（configName）".to_string()
                        } else {
                            "PicBed Config Profile (configName)".to_string()
                        },
                        description: Some(if is_zh {
                            "留空即使用默认配置方案；仅在 PicList 为同一图床配置了多个方案名时填写对应名称（?configName=...）。"
                                .to_string()
                        } else {
                            "Leave blank for the default profile. Set only when targeting a named PicList profile (?configName=...)."
                                .to_string()
                        }),
                        kind: PluginOptionKind::String,
                        required: false,
                        default_value: Some(serde_json::json!("")),
                    },
                    PluginOptionSpec {
                        key: "auto_upload_paste".to_string(),
                        label: if is_zh {
                            "粘贴与拖拽图片自动上传".to_string()
                        } else {
                            "Auto-Upload Pasted & Dropped Images".to_string()
                        },
                        description: Some(if is_zh {
                            "仅在未锁定的 Markdown（markdown/md）块生效：支持 Cmd/Ctrl+V 粘贴截图/复制的图片/图片文件，或拖入 PNG/JPEG/WebP/GIF 直传 PicList（本地零备份，禁 SVG）。"
                                .to_string()
                        } else {
                            "Works in unlocked Markdown (markdown/md) blocks: press Cmd/Ctrl+V with screenshots, images, or image files, or drop PNG/JPEG/WebP/GIF to upload directly with zero local backups (SVG blocked)."
                                .to_string()
                        }),
                        kind: PluginOptionKind::Boolean,
                        required: false,
                        default_value: Some(serde_json::json!(true)),
                    },
                    PluginOptionSpec {
                        key: "trusted_image_hosts".to_string(),
                        label: if is_zh {
                            "可信图片内联展示域名白名单".to_string()
                        } else {
                            "Trusted Image Hosts".to_string()
                        },
                        description: Some(if is_zh {
                            "通过本插件上传成功后会自动记录图床域名；仅需为历史笔记中已有的外链图床手动补充（逗号分隔，支持 *.example.com）。"
                                .to_string()
                        } else {
                            "Uploaded CDN hosts are auto-recorded. Add legacy CDN domains here (comma-separated, supports *.example.com) for inline preview."
                                .to_string()
                        }),
                        kind: PluginOptionKind::String,
                        required: false,
                        default_value: Some(serde_json::json!("")),
                    },
                    PluginOptionSpec {
                        key: "skip_domains".to_string(),
                        label: if is_zh {
                            "转存跳过域名列表".to_string()
                        } else {
                            "Skip Domains During Localization".to_string()
                        },
                        description: Some(if is_zh {
                            "执行「文章外链图片转存」时跳过的外部域名（逗号分隔）。".to_string()
                        } else {
                            "Comma-separated external domains skipped during batch article localization."
                                .to_string()
                        }),
                        kind: PluginOptionKind::String,
                        required: false,
                        default_value: Some(serde_json::json!("")),
                    },
                    PluginOptionSpec {
                        key: "download_timeout_sec".to_string(),
                        label: if is_zh {
                            "单图下载/上传超时（秒）".to_string()
                        } else {
                            "HTTP Timeout (Seconds)".to_string()
                        },
                        description: Some(if is_zh {
                            "单张图片下载与上传超时秒数，范围 2-25，默认 15。".to_string()
                        } else {
                            "Per-image download and upload timeout in seconds (range 2-25, default 15)."
                                .to_string()
                        }),
                        kind: PluginOptionKind::Number,
                        required: false,
                        default_value: Some(serde_json::json!(15)),
                    },
                    PluginOptionSpec {
                        key: "max_images_per_run".to_string(),
                        label: if is_zh {
                            "单次批量转存上限".to_string()
                        } else {
                            "Max Images Per Localization Run".to_string()
                        },
                        description: Some(if is_zh {
                            "单次批量转存最多处理的去重外链图片数，范围 1-50，默认 20。"
                                .to_string()
                        } else {
                            "Maximum unique external images localized per run (range 1-50, default 20)."
                                .to_string()
                        }),
                        kind: PluginOptionKind::Number,
                        required: false,
                        default_value: Some(serde_json::json!(20)),
                    },
                    PluginOptionSpec {
                        key: "allow_private_download".to_string(),
                        label: if is_zh {
                            "允许从内网地址下载文章原图".to_string()
                        } else {
                            "Allow Private Network Image Downloads".to_string()
                        },
                        description: Some(if is_zh {
                            "默认关闭以防御内网探测；仅在批量转存局域网/本机图片源时开启。"
                                .to_string()
                        } else {
                            "Disabled by default for SSRF protection; enable only when localizing images hosted on private LAN addresses."
                                .to_string()
                        }),
                        kind: PluginOptionKind::Boolean,
                        required: false,
                        default_value: Some(serde_json::json!(false)),
                    },
                ],
            )
        }
        "quick-excerpt" => {
            let sample_code = "    def greet(name: str) -> str:\n        return f\"hello {name}\"\n";
            (
                vec![PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "add-to-default-buffer".to_string(),
                    title: if is_zh {
                        "将选区或当前块加入默认笔记本".to_string()
                    } else {
                        "Add Selection or Block to Default Buffer".to_string()
                    },
                    languages: vec![],
                }],
                vec![PluginScenarioStep {
                    step_index: 0,
                    title: if is_zh {
                        "步骤 1：摘录缩进代码片段至默认笔记本".to_string()
                    } else {
                        "Step 1: Excerpt indented snippet to default buffer".to_string()
                    },
                    description: if is_zh {
                        "自动剥离公共前导缩进、推断语言标签，并将摘录追加至 default_buffer（默认 inbox）。".to_string()
                    } else {
                        "Strip common leading indentation, infer the language tag, and append to default_buffer (defaults to inbox).".to_string()
                    },
                    sample_lang: "text".to_string(),
                    sample_content: sample_code.to_string(),
                    slot: PluginSlot::Command,
                    action_id: "add-to-default-buffer".to_string(),
                }],
                vec![
                    PluginOptionSpec {
                        key: "default_buffer".to_string(),
                        label: if is_zh {
                            "默认目标笔记本".to_string()
                        } else {
                            "Default Target Buffer".to_string()
                        },
                        description: Some(if is_zh {
                            "目标笔记本名称（1-64 个可打印字符，禁止控制字符且不得以 '-' 开头，默认 inbox）。".to_string()
                        } else {
                            "Target notebook name (1-64 printable chars, no control chars, must not start with '-', defaults to inbox).".to_string()
                        }),
                        kind: PluginOptionKind::String,
                        required: false,
                        default_value: Some(serde_json::json!("inbox")),
                    },
                    PluginOptionSpec {
                        key: "dedent_code".to_string(),
                        label: if is_zh {
                            "自动去除公共前导缩进".to_string()
                        } else {
                            "Dedent Code".to_string()
                        },
                        description: Some(if is_zh {
                            "剥离提取代码片段或统一缩进摘录中的公共前导空白。".to_string()
                        } else {
                            "Strip common leading indentation from extracted code snippets or uniformly indented excerpts.".to_string()
                        }),
                        kind: PluginOptionKind::Boolean,
                        required: false,
                        default_value: Some(serde_json::json!(true)),
                    },
                    PluginOptionSpec {
                        key: "detect_lang".to_string(),
                        label: if is_zh {
                            "自动识别语言标签".to_string()
                        } else {
                            "Detect Language".to_string()
                        },
                        description: Some(if is_zh {
                            "当源语言为通用文本时，自动根据围栏标记或代码特征推断语言。".to_string()
                        } else {
                            "Infer language from fenced blocks or code heuristics when source language is generic.".to_string()
                        }),
                        kind: PluginOptionKind::Boolean,
                        required: false,
                        default_value: Some(serde_json::json!(true)),
                    },
                    PluginOptionSpec {
                        key: "wrap_as_quote".to_string(),
                        label: if is_zh {
                            "正文包装为引用块".to_string()
                        } else {
                            "Wrap Prose as Quote".to_string()
                        },
                        description: Some(if is_zh {
                            "将 Markdown 或纯文本摘录格式化为引用块，并在来源不同时附带来源笔记本页脚。".to_string()
                        } else {
                            "Format markdown or plain-text excerpts as Markdown blockquotes with an optional source buffer footer.".to_string()
                        }),
                        kind: PluginOptionKind::Boolean,
                        required: false,
                        default_value: Some(serde_json::json!(false)),
                    },
                ],
            )
        }
        "bi-translate" => {
            let sample_md = if is_zh {
                "# 大模型双语交错示例\n\nZero-knowledge end-to-end encryption keeps sensitive notes unreadable on the relay server.\n\n```rust\nlet keep_intact = true;\n```"
            } else {
                "# Bilingual Interleave Sample\n\nZero-knowledge end-to-end encryption keeps sensitive notes unreadable on the relay server.\n\n```rust\nlet keep_intact = true;\n```"
            };
            let opt = |key: &str,
                       zh_label: &str,
                       en_label: &str,
                       zh_desc: &str,
                       en_desc: &str,
                       kind: PluginOptionKind,
                       default_value: Option<serde_json::Value>| PluginOptionSpec {
                key: key.to_string(),
                label: if is_zh { zh_label } else { en_label }.to_string(),
                description: Some(if is_zh { zh_desc } else { en_desc }.to_string()),
                kind,
                required: false,
                default_value,
            };
            (
                vec![
                    PluginActionSpec {
                        slot: PluginSlot::Transform,
                        action_id: "interleave-translate".to_string(),
                        title: if is_zh {
                            "按段双向交错翻译".to_string()
                        } else {
                            "Bidirectional Translate & Interleave".to_string()
                        },
                        languages: vec!["markdown".into(), "text".into()],
                    },
                    PluginActionSpec {
                        slot: PluginSlot::Inspector,
                        action_id: "preview-bi-diff".to_string(),
                        title: if is_zh {
                            "预览双语交错翻译差异".to_string()
                        } else {
                            "Preview Bilingual Translation Diff".to_string()
                        },
                        languages: vec!["markdown".into(), "text".into()],
                    },
                    PluginActionSpec {
                        slot: PluginSlot::Inspector,
                        action_id: "dict-lookup".to_string(),
                        title: if is_zh {
                            "词典查词（单词/短语）".to_string()
                        } else {
                            "Dictionary Lookup (Word / Phrase)".to_string()
                        },
                        languages: vec!["markdown".into(), "text".into()],
                    },
                    PluginActionSpec {
                        slot: PluginSlot::Inspector,
                        action_id: "explain-english".to_string(),
                        title: if is_zh {
                            "六维语法与表达精讲".to_string()
                        } else {
                            "Explain Grammar & Expressions".to_string()
                        },
                        languages: vec!["markdown".into(), "text".into()],
                    },
                ],
                vec![
                    PluginScenarioStep {
                        step_index: 0,
                        title: if is_zh {
                            "步骤 1：预览双语交错翻译差异".to_string()
                        } else {
                            "Step 1: Preview bilingual translation diff".to_string()
                        },
                        description: if is_zh {
                            "在不改动原文的情况下预览按段交错结果，代码块与表格自动原样保留。".to_string()
                        } else {
                            "Preview paragraph-interleaved output without mutating source text; code fences and tables stay untouched.".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Inspector,
                        action_id: "preview-bi-diff".to_string(),
                    },
                    PluginScenarioStep {
                        step_index: 1,
                        title: if is_zh {
                            "步骤 2：原地写入双语交错译文".to_string()
                        } else {
                            "Step 2: Apply interleaved translation in place".to_string()
                        },
                        description: if is_zh {
                            "支持双向语种自动切换与重复执行幂等跳过，避免产生重复译文段落。".to_string()
                        } else {
                            "Supports bidirectional auto detection and idempotent re-runs to prevent duplicate translation paragraphs.".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Transform,
                        action_id: "interleave-translate".to_string(),
                    },
                ],
                vec![
                    opt("api_key", "API Key", "API Key", "公网 HTTPS 端点必填（仅加密保存于系统凭据库）；本机/局域网/Tailscale 免鉴权端点可留空。", "Required for public HTTPS endpoints (stored in OS keyring); leave blank for unauthenticated local/LAN/Tailscale endpoints.", PluginOptionKind::Secret, None),
                    opt("base_url", "API 基础地址", "API Base URL", "任意 OpenAI 兼容 /chat/completions 基础地址（公网仅允许 HTTPS，本机/局域网/Tailscale 支持 HTTP）。", "OpenAI-compatible /chat/completions base URL (HTTPS required on public hosts; HTTP allowed on loopback/LAN/Tailscale).", PluginOptionKind::String, Some(serde_json::json!("https://api.openai.com/v1"))),
                    opt("model", "模型标识", "Model", "OpenAI 兼容模型名（如 gpt-4o-mini、deepseek-chat、qwen-plus、gemini-2.5-flash、qwen2.5:14b）。", "OpenAI-compatible model identifier (e.g. gpt-4o-mini, deepseek-chat, qwen-plus, gemini-2.5-flash, qwen2.5:14b).", PluginOptionKind::String, Some(serde_json::json!("gpt-4o-mini"))),
                    opt("source_language", "源语言", "Source Language", "Bob 标准语言代码或 'auto' 自动检测。", "Bob language code (e.g. zh-Hans, zh-Hant, en, ja, ko) or 'auto'.", PluginOptionKind::String, Some(serde_json::json!("auto"))),
                    opt("target_language", "目标语言", "Target Language", "设为 'auto' 时在主语言与副语言间双向自动切换，也可指定固定语言代码。", "Bob language code or 'auto' for bidirectional switching between first_language and second_language.", PluginOptionKind::String, Some(serde_json::json!("auto"))),
                    opt("first_language", "自动互译主语言", "Primary Language (Auto)", "目标语言为 auto 且原文非主语言时，默认翻译为此语言（默认 zh-Hans）。", "Target language when target_language='auto' and source text is not already in first_language.", PluginOptionKind::String, Some(serde_json::json!("zh-Hans"))),
                    opt("second_language", "自动互译副语言", "Secondary Language (Auto)", "目标语言为 auto 且原文已为主语言时，自动切换为此语言（默认 en）。", "Fallback target language when target_language='auto' and source text matches first_language.", PluginOptionKind::String, Some(serde_json::json!("en"))),
                    opt("dictionary_mode", "单词与短语词典模式", "Word & Phrase Dictionary Mode", "开启后，对单个单词或短语输出音标、词性释义、词形变化与双语例句。", "When true, single words or short phrases output pronunciation, POS definitions, inflections, and bilingual examples.", PluginOptionKind::Boolean, Some(serde_json::json!(true))),
                    opt("stream", "启用 SSE 流式请求", "SSE Streaming Request", "请求体附加 stream=true 并重组 SSE 分片（自动忽略 reasoning_content）。", "Send stream=true over /chat/completions and reassemble SSE delta chunks (ignores reasoning_content).", PluginOptionKind::Boolean, Some(serde_json::json!(false))),
                    opt("insert_style", "译文插排样式", "Insert Style", "译文交错插入方式：'paragraph'（独立段落）或 'blockquote'（引用块）。", "How translations are interleaved: 'paragraph' or 'blockquote'.", PluginOptionKind::String, Some(serde_json::json!("paragraph"))),
                    opt("context", "背景上下文", "Context", "可选的背景说明，用于专业术语或语境消歧。", "Optional background context for disambiguation.", PluginOptionKind::String, Some(serde_json::json!(""))),
                    opt("glossary", "行内术语表", "Inline Glossary", "每行一条术语映射（支持 =>、->、→、= 或制表符，# 开头忽略）。", "Optional glossary entries, one per line (supports =>, ->, →, =, or tab; # lines ignored).", PluginOptionKind::String, Some(serde_json::json!(""))),
                    opt("style", "翻译风格", "Translation Style", "可选翻译风格指令（例如：'书面语，简洁准确'）。", "Optional translation style instruction.", PluginOptionKind::String, Some(serde_json::json!(""))),
                    opt("custom_prompt", "自定义提示词模板", "Custom Prompt Template", "可选模板，支持 {target_lang}、{source_lang}、{source_text}、{context}、{glossary}、{style}。", "Optional template supporting {target_lang}, {source_lang}, {source_text}, {context}, {glossary}, and {style}.", PluginOptionKind::String, Some(serde_json::json!(""))),
                    opt("temperature", "采样温度", "Temperature", "可选采样温度（>= 0）；留空则不在请求体中发送。", "Optional sampling temperature (>= 0). Leave empty to omit.", PluginOptionKind::String, Some(serde_json::json!(""))),
                    opt("top_p", "核采样 Top-p", "Top-p", "可选核采样参数（0..=1）；留空则不在请求体中发送。", "Optional nucleus sampling parameter (0..=1). Leave empty to omit.", PluginOptionKind::String, Some(serde_json::json!(""))),
                    opt("max_tokens", "最大输出 Token 数", "Max Tokens", "可选最大输出 Token 数（整数 >= 1）；留空则不发送。", "Optional maximum output tokens (integer >= 1). Leave empty to omit.", PluginOptionKind::String, Some(serde_json::json!(""))),
                    opt("extra_json", "附加 JSON 请求体", "Extra JSON Payload", "可选 JSON 对象，在请求发送前合并到请求体末尾。", "Optional JSON object merged last into the request body.", PluginOptionKind::String, Some(serde_json::json!(""))),
                    opt("http_timeout_sec", "HTTP 请求超时（秒）", "HTTP Timeout (sec)", "单次 HTTP 请求超时秒数（1..=28，默认 25）。", "Per-request HTTP timeout in seconds (1..=28, default 25).", PluginOptionKind::Number, Some(serde_json::json!(25))),
                ],
            )
        }
        "clip-inbox" | "agent-board" | "dead-drop" | "dev-toolkit" | "html-capsule"
        | "micro-handoff" | "oplog-timeline" | "query-runner" | "ahub-routines" => {
            let opt = |key: &str,
                       zh_label: &str,
                       en_label: &str,
                       zh_desc: &str,
                       en_desc: &str,
                       kind: PluginOptionKind,
                       default_value: Option<serde_json::Value>| PluginOptionSpec {
                key: key.to_string(),
                label: if is_zh { zh_label } else { en_label }.to_string(),
                description: Some(if is_zh { zh_desc } else { en_desc }.to_string()),
                kind,
                required: false,
                default_value,
            };
            let opts = match plugin_id {
                "clip-inbox" => vec![
                    opt("auto_promote", "自动分拣匹配的剪贴板条目", "Auto-Promote Matching Clips", "默认关闭（建议仅在一台常驻桌面开启）：自动将匹配的剪贴板文本归入目标收件箱。云端剪贴板保留期受限（主空间 30 天/1000 条，受邀空间 14 天/500 条）。", "Default false (enable on one always-on desktop only). Automatically promotes matching clip.received text items into inbox_buffer (relay retention is bounded: 30d/1,000 items primary, 14d/500 items invited).", PluginOptionKind::Boolean, Some(serde_json::json!(false))),
                    opt("inbox_buffer", "收件箱目标笔记本", "Inbox Target Buffer", "归档剪贴板条目的目标笔记本名称（首次写入时自动创建）。", "Target note buffer name for promoted blocks (created automatically on first insert).", PluginOptionKind::String, Some(serde_json::json!("inbox"))),
                    opt("match_prefix", "触发前缀", "Trigger Prefix", "不区分大小写，入库前自动剥离前缀与紧随空白；留空则匹配全部通过筛选的文本剪贴板。", "Case-insensitive prefix stripped with following whitespace before block insertion; empty matches all filtered text clips.", PluginOptionKind::String, Some(serde_json::json!("@inbox"))),
                    opt("source_device_filter", "允许的来源设备 ID", "Allowed Source Device IDs", "逗号分隔的来源 device_id 白名单；留空表示接收全部设备。", "Comma-separated allowlist of source device_id values; leave empty to accept all devices.", PluginOptionKind::String, Some(serde_json::json!(""))),
                ],
                "agent-board" => vec![
                    opt("target_buffer", "协同看板专用笔记本", "Target Handoff Buffer", "Agent 任务看板所在的专用笔记本名称；后台保存监听会自动忽略其他笔记本。", "Non-empty dedicated buffer name for the agent board; on-board-saved ignores all other buffers.", PluginOptionKind::String, Some(serde_json::json!("handoff"))),
                    opt("default_owner", "默认任务认领人", "Default Task Owner", "执行认领任务且未显式传入 owner 参数时使用的默认负责人标识。", "Fallback owner identifier used by claim-task when owner arg is omitted.", PluginOptionKind::String, Some(serde_json::json!(""))),
                ],
                "dead-drop" => vec![
                    opt("target_buffer", "盲投递归档笔记本", "Target Buffer", "接收并归档盲投递通知卡片的目标笔记本名称。", "Destination buffer where received dead-drop alert cards are archived.", PluginOptionKind::String, Some(serde_json::json!("drops"))),
                    opt("drop_prefix", "明文投递识别前缀", "Plaintext Drop Prefix", "除标准 mynote-drop/v1 JSON 信封外额外识别的明文投递前缀。", "Plaintext prefix recognized alongside standard mynote-drop/v1 JSON envelopes.", PluginOptionKind::String, Some(serde_json::json!("@drop"))),
                    opt("max_drops_per_min", "每分钟最大发送次数", "Max Drops Per Minute", "本机 60 秒滑动窗口内的盲投递发送速率上限（1..=60）。", "Local 60-second sliding window send cap for send-drop (integer 1..=60).", PluginOptionKind::Number, Some(serde_json::json!(10))),
                    opt("default_sender", "默认发送方标识", "Default Sender Label", "外发 mynote-drop/v1 信封默认附带的发送方标签。", "Default sender identifier stamped on outgoing mynote-drop/v1 envelopes.", PluginOptionKind::String, Some(serde_json::json!(""))),
                ],
                "dev-toolkit" => vec![
                    opt("indent", "JSON 对比缩进空格数", "JSON Diff Indent", "语义对比规范化 JSON 时的缩进空格数（0..=8，0 为紧凑单行）。", "JSON canonicalization indentation spaces in semantic-diff (0..=8, 0 for compact single-line).", PluginOptionKind::Number, Some(serde_json::json!(2))),
                    opt("delimiter", "双段对比分隔符", "Diff Delimiter", "未显式传入右侧文本时，用于切分上下两段待对比内容的单行分隔符。", "Non-empty single-line delimiter splitting left and right sections when right arg is omitted.", PluginOptionKind::String, Some(serde_json::json!("==="))),
                ],
                "html-capsule" => vec![
                    opt("output_dir", "默认导出目录", "Default Output Directory", "可选的默认导出目录（须位于数据目录之外）；留空时默认返回 HTML 源码预览。", "Optional default export directory outside data dir; empty returns HTML source preview unless out arg is given.", PluginOptionKind::String, Some(serde_json::json!(""))),
                    opt("theme", "导出配色主题", "Color Theme", "内联样式主题：auto（跟随系统）、light（浅色）或 dark（深色）。", "Inline CSS color theme: auto, light, or dark.", PluginOptionKind::String, Some(serde_json::json!("auto"))),
                    opt("include_shred_banner", "附带销毁边界提示横幅", "Include Shred Boundary Banner", "在导出页面顶部提示离线 HTML 文件脱离约 37 天密码学销毁边界。", "Render notice that exported HTML files are outside the ~37-day cryptographic shred boundary.", PluginOptionKind::Boolean, Some(serde_json::json!(true))),
                    opt("passphrase", "密囊加密口令", "Capsule Passphrase", "加密保存在系统凭据库中的默认导出密囊口令（不能为空）。", "OS credential store passphrase for export-capsule (empty rejected).", PluginOptionKind::Secret, None),
                    opt("pbkdf2_iterations", "口令派生迭代次数", "PBKDF2 Iterations", "PBKDF2-HMAC-SHA256 密钥派生迭代次数（600000..=2000000）。", "PBKDF2-HMAC-SHA256 iteration count (integer 600000..=2000000).", PluginOptionKind::Number, Some(serde_json::json!(600000))),
                ],
                "micro-handoff" => vec![
                    opt("desktop_notify", "接收端系统桌面通知", "Passive OS Desktop Notification", "收到跨桌面瞬时接力内容时弹出零命令插值的原生系统通知。", "Emit a zero-shell-interpolation passive OS notification on receiving desktops when true.", PluginOptionKind::Boolean, Some(serde_json::json!(true))),
                    opt("sender_label", "发送端设备显示名", "Sender Label", "外发瞬时接力消息时附带的可读来源设备标签。", "Optional readable source device label attached to outgoing handoff envelopes.", PluginOptionKind::String, Some(serde_json::json!(""))),
                ],
                "oplog-timeline" => vec![
                    opt("since_hours", "默认回溯时长（小时）", "Lookback Window (Hours)", "时间线聚合默认向前回溯的小时数（0.1..=720）。", "Default aggregation lookback window in hours (0.1..=720).", PluginOptionKind::Number, Some(serde_json::json!(24))),
                    opt("other_device_only", "仅汇总跨设备变更", "Cross-Device Changes Only", "开启后仅统计来源设备与本机不同的远端改动。", "Summarize only changes where device_id differs from the local device_id.", PluginOptionKind::Boolean, Some(serde_json::json!(false))),
                    opt("target_buffer", "复盘草稿目标笔记本", "Postmortem Target Buffer", "导出复盘草稿时写入的目标笔记本名称。", "Target buffer name for export-postmortem drafts.", PluginOptionKind::String, Some(serde_json::json!("postmortem"))),
                    opt("max_blocks", "单次最大扫描块数", "Max Scanned Blocks", "单次运行最多扫描的近期活跃与回收站块数量（1..=200）。", "Maximum number of recent active and trashed blocks scanned per run (1..=200).", PluginOptionKind::Number, Some(serde_json::json!(50))),
                ],
                "query-runner" => vec![
                    opt("allow_private_network", "允许访问本机与局域网地址", "Allow Private Network", "开启后放行 localhost、回环、局域网与 Tailscale 内网地址请求（默认关闭以防 SSRF）。", "Disable SSRF blocking of localhost, loopback, RFC 1918 private networks, CGNAT/Tailscale, and link-local addresses.", PluginOptionKind::Boolean, Some(serde_json::json!(false))),
                    opt("http_timeout_sec", "HTTP 请求超时（秒）", "HTTP Timeout (Seconds)", "单次 HTTP 连接与读取超时秒数（1..=25）。", "Per-request HTTP connect and read timeout in seconds (1..=25).", PluginOptionKind::Number, Some(serde_json::json!(15))),
                    opt("max_response_bytes", "最大响应字节数", "Max HTTP Response Bytes", "HTTP 响应体截断前的最大读取字节数（1024..=1048576）。", "Maximum HTTP response body bytes to read before truncation (1024..=1048576).", PluginOptionKind::Number, Some(serde_json::json!(131072))),
                    opt("use_hurl_if_available", "优先调用本机 hurl", "Use Hurl If Available", "通过相同的地址安全校验后，若 PATH 中存在 hurl 则调用其执行请求。", "Invoke hurl from PATH when true after passing the same SSRF URL/IP validation.", PluginOptionKind::Boolean, Some(serde_json::json!(false))),
                    opt("bearer_token", "默认 Bearer 鉴权令牌", "Default Bearer Token", "存于系统凭据库的可选默认 Bearer 令牌（未手写 Authorization 头时自动注入并在输出中脱敏）。", "Optional OS credential store Bearer token injected when no Authorization header is present and scrubbed from outputs.", PluginOptionKind::Secret, None),
                    opt("sql_db_path", "只读 SQLite 数据库路径", "SQLite Database Path", "默认每次使用独立 ':memory:' 内存库，或填写数据目录之外的外部只读文件路径。", "Target SQLite path: ':memory:' per call by default, or an external read-only file outside data dir.", PluginOptionKind::String, Some(serde_json::json!(":memory:"))),
                    opt("max_sql_rows", "SQL 最大返回行数", "Max SQL Rows", "单条 SQL 查询最多返回的结果行数（1..=1000）。", "Maximum result rows returned per SQL query (1..=1000).", PluginOptionKind::Number, Some(serde_json::json!(100))),
                ],
                "ahub-routines" => vec![
                    opt("target_buffer", "例程专用笔记本", "Target Routines Buffer", "存放 ahub-routine/v1 定时例程块的专用笔记本名称（默认 routines）。", "Dedicated buffer name for ahub-routine/v1 blocks; on-routine-saved ignores all other buffers.", PluginOptionKind::String, Some(serde_json::json!("routines"))),
                    opt("default_timezone", "默认时区（IANA）", "Default IANA Timezone", "例程块省略 timezone 字段时使用的默认时区（例如 Asia/Shanghai）。", "Fallback IANA timezone when a routine block omits timezone (e.g. Asia/Shanghai).", PluginOptionKind::String, Some(serde_json::json!("Asia/Shanghai"))),
                    opt("max_routines", "最大启用例程告警阈值", "Max Enabled Routines", "当启用态例程数超过该上限时在总览与后台检查中发出提醒。", "Warn in overview/reactor when enabled routines exceed MAX_ROUTINES.", PluginOptionKind::Number, Some(serde_json::json!(20))),
                ],
                _ => Vec::new(),
            };
            (Vec::new(), Vec::new(), opts)
        }
        _ => (Vec::new(), Vec::new(), Vec::new()),
    }
}

/// Resolve localized `(label, description, short_input_placeholder)` for any plugin option,
/// preferring built-in localized metadata when available so raw English manifest strings never
/// leak into Chinese UI or get clipped inside narrow single-line inputs.
pub fn localized_plugin_option_meta(
    plugin_id: &str,
    opt: &PluginOptionSpec,
    is_zh: bool,
) -> (String, Option<String>, String) {
    let (_, _, bi_options) = builtin_plugin_metadata(plugin_id, is_zh);
    let builtin = bi_options.into_iter().find(|b| b.key == opt.key);
    let label = builtin
        .as_ref()
        .map(|b| b.label.clone())
        .unwrap_or_else(|| opt.label.clone());
    let description = builtin
        .and_then(|b| b.description)
        .or_else(|| opt.description.clone());
    let placeholder = match (plugin_id, opt.key.as_str(), is_zh) {
        ("piclist", "endpoint", _) => "http://192.168.31.254:36677/upload".to_string(),
        ("piclist", "picbed", true) => "留空使用 PicList 默认图床".to_string(),
        ("piclist", "picbed", false) => "Blank = PicList default".to_string(),
        ("piclist", "config_name", true) => "留空使用默认配置方案".to_string(),
        ("piclist", "config_name", false) => "Blank = default profile".to_string(),
        ("piclist", "trusted_image_hosts", true) => "例如：img.example.com, *.cdn.com".to_string(),
        ("piclist", "trusted_image_hosts", false) => "e.g. img.example.com, *.cdn.com".to_string(),
        ("piclist", "skip_domains", true) => "例如：badges.example.com".to_string(),
        ("piclist", "skip_domains", false) => "e.g. badges.example.com".to_string(),
        ("piclist", "download_timeout_sec", _) => "15".to_string(),
        ("piclist", "max_images_per_run", _) => "20".to_string(),
        ("bi-translate", "base_url", _) => "https://api.openai.com/v1".to_string(),
        ("bi-translate", "model", _) => "gpt-4o-mini".to_string(),
        ("bi-translate", "source_language", _) => "auto".to_string(),
        ("bi-translate", "target_language", _) => "auto | zh-Hans | en | ja ...".to_string(),
        ("bi-translate", "first_language", _) => "zh-Hans".to_string(),
        ("bi-translate", "second_language", _) => "en".to_string(),
        ("bi-translate", "insert_style", _) => "paragraph | blockquote".to_string(),
        ("quick-excerpt", "default_buffer", _) => "inbox".to_string(),
        ("clip-inbox", "inbox_buffer", _) => "inbox".to_string(),
        ("clip-inbox", "match_prefix", _) => "@inbox".to_string(),
        ("agent-board", "target_buffer", _) => "handoff".to_string(),
        ("dead-drop", "target_buffer", _) => "drops".to_string(),
        ("dead-drop", "drop_prefix", _) => "@drop".to_string(),
        ("dev-toolkit", "delimiter", _) => "===".to_string(),
        ("html-capsule", "theme", _) => "auto | light | dark".to_string(),
        ("oplog-timeline", "target_buffer", _) => "postmortem".to_string(),
        ("query-runner", "sql_db_path", _) => ":memory:".to_string(),
        ("ahub-routines", "target_buffer", _) => "routines".to_string(),
        ("ahub-routines", "default_timezone", _) => "Asia/Shanghai".to_string(),
        _ => label.clone(),
    };
    (label, description, placeholder)
}

/// Concise structured usage notes displayed inside the Plugin Manager panel for built-in plugins.
pub fn builtin_plugin_guide(plugin_id: &str, is_zh: bool) -> Vec<(&'static str, &'static str)> {
    match (plugin_id, is_zh) {
        ("piclist", true) => vec![
            (
                "最小配置",
                "通常只需确认上传接口地址（其余均为选填）；picbed 与 configName 留空即使用 PicList 当前默认图床，修改后点击右下角「保存配置」。",
            ),
            (
                "粘贴 / 拖拽直传",
                "仅在未锁定的 Markdown（markdown / md）块生效：复制截图、网页图片或 PNG/JPEG/WebP/GIF 文件后按 Cmd/Ctrl+V，或直接拖入块卡片即可直传（本地零备份，禁止 SVG）。",
            ),
            (
                "预览与文章转存",
                "上传成功后会自动记住图床域名以支持内联预览；历史笔记外链可在白名单补充域名，或通过命令面板（Cmd/Ctrl+K）批量转存外链图片。",
            ),
        ],
        ("piclist", false) => vec![
            (
                "Minimal Setup",
                "Usually only Upload Endpoint is needed (all other fields are optional). Leave picbed and configName blank to use PicList's active default uploader, then click Save Options.",
            ),
            (
                "Paste & Drop Upload",
                "Works in unlocked Markdown (markdown / md) blocks: press Cmd/Ctrl+V with copied screenshots, images, or PNG/JPEG/WebP/GIF files, or drop them onto a card (zero local backups, SVG blocked).",
            ),
            (
                "Preview & Localization",
                "Uploaded CDN hosts are remembered automatically for inline preview. Add legacy CDN domains under Trusted Image Hosts or run article localization via Cmd/Ctrl+K.",
            ),
        ],
        ("bi-translate", true) => vec![
            (
                "通用 OpenAI 兼容端点",
                "支持任意云端 OpenAI 兼容 HTTPS 服务（如 OpenAI、DeepSeek、通义千问、Gemini、OpenRouter，需填 API Key）以及本机 Ollama/vLLM、局域网或 Tailscale 上的免鉴权 HTTP 服务。",
            ),
            (
                "Bob 双向语种对与无损交错",
                "目标语言设为 auto 时自动在 first_language 与 second_language 间逐段双向互译（默认 zh-Hans 与 en 互译），完整跳过 YAML 头、代码块、公式与表格并幂等跳过已插入译文。",
            ),
            (
                "单词词典模式与语法精讲",
                "开启 dictionary_mode 后，单个单词或短语自动输出音标、词性释义、词形变化与双语例句；也可单独运行「词典查词」或「六维语法与表达精讲」只读检视。",
            ),
        ],
        ("bi-translate", false) => vec![
            (
                "Universal OpenAI-Compatible Endpoints",
                "Connect to any cloud HTTPS OpenAI-compatible API (OpenAI, DeepSeek, Qwen, Gemini, OpenRouter; API Key required) or unauthenticated localhost/LAN/Tailscale HTTP servers such as Ollama or vLLM.",
            ),
            (
                "Bob-Style Bidirectional Language Pair",
                "With target_language='auto', each prose paragraph switches bidirectionally between first_language and second_language (default zh-Hans <-> en) while preserving front matter, code fences, math, and tables.",
            ),
            (
                "Dictionary Mode & Study Inspector",
                "With dictionary_mode enabled, single words and short phrases return phonetics, POS definitions, inflections, and bilingual examples. Run Dictionary Lookup or Grammar Breakdown for read-only views.",
            ),
        ],
        ("quick-excerpt", true) => vec![(
            "全局快捷键一键摘录",
            "在任意应用中选中文本后按全局摘录热键（默认 ⌃⌥D / Ctrl+Alt+D，可在右上角「偏好设置」中点击修改），无需唤起主窗口即可静默摘录到默认笔记本。macOS 首次跨应用划词需在「系统设置 - 辅助功能」中授权 MyNote；亦支持系统「服务 -> Send Selection to MyNote Default Buffer」。",
        )],
        ("quick-excerpt", false) => vec![(
            "One-Key Global Shortcut",
            "Select text in any app and press the global excerpt hotkey (default Ctrl/⌃+Alt/⌥+D, customizable in Preferences) to silently format and append it to your default notebook without raising the main window. Grant Accessibility access on first use on macOS, or use macOS Services.",
        )],
        _ => Vec::new(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct PluginManagerState {
    pub locale: crate::prefs::Locale,
    pub plugins_dir: Option<String>,
    pub catalog: Vec<PluginCatalogItem>,
    pub errors: Vec<PluginDiagnosticDto>,
    pub reactor_stats: BTreeMap<String, ReactorPluginStatsDto>,
    pub selected_plugin_id: Option<String>,
    pub search_query: String,
    pub draft_values: BTreeMap<String, serde_json::Value>,
    pub draft_secrets: BTreeMap<String, String>,
    pub unset_keys: Vec<String>,
    pub active_scenario_step: usize,
    pub scenario_preview_result: Option<PluginResult>,
    pub saving_options: bool,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
}

impl PluginManagerState {
    pub fn apply_discovery_report(&mut self, report: &PluginDiscoveryReportDto) {
        self.plugins_dir = report.plugins_dir.clone();
        self.errors = report.errors.clone();
        self.reactor_stats = report.reactor_stats.clone();
        let existing_by_id: BTreeMap<String, PluginCatalogItem> = self
            .catalog
            .drain(..)
            .map(|c| (c.summary.id.clone(), c))
            .collect();
        self.catalog = report
            .plugins
            .iter()
            .cloned()
            .map(|summary| {
                let fresh = PluginCatalogItem::from(summary);
                if let Some(prev) = existing_by_id.get(&fresh.summary.id) {
                    PluginCatalogItem {
                        summary: fresh.summary,
                        options: if !prev.options.is_empty() {
                            prev.options.clone()
                        } else {
                            fresh.options
                        },
                        option_values: prev.option_values.clone(),
                        effective_values: prev.effective_values.clone(),
                        configured_secrets: if !fresh.configured_secrets.is_empty() {
                            fresh.configured_secrets
                        } else {
                            prev.configured_secrets.clone()
                        },
                        actions: fresh.actions,
                        scenarios: fresh.scenarios,
                    }
                } else {
                    fresh
                }
            })
            .collect();
        if self
            .selected_plugin_id
            .as_ref()
            .is_none_or(|sel| !self.catalog.iter().any(|c| &c.summary.id == sel))
        {
            self.selected_plugin_id = self.catalog.first().map(|c| c.summary.id.clone());
        }
    }

    pub fn apply_options_json(&mut self, plugin_id: &str, json: &serde_json::Value) {
        let Some(item) = self
            .catalog
            .iter_mut()
            .find(|c| c.summary.id == plugin_id)
        else {
            return;
        };
        if let Some(schema_arr) = json.get("schema").and_then(|v| v.as_array()) {
            let parsed_opts = schema_arr
                .iter()
                .filter_map(|raw| {
                    let key = raw.get("key")?.as_str()?.to_string();
                    let label = raw
                        .get("label")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&key)
                        .to_string();
                    let kind_str = raw
                        .get("kind")
                        .or_else(|| raw.get("type"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("string");
                    let kind = match kind_str {
                        "number" | "integer" => PluginOptionKind::Number,
                        "boolean" | "bool" => PluginOptionKind::Boolean,
                        "secret" => PluginOptionKind::Secret,
                        _ => PluginOptionKind::String,
                    };
                    Some(PluginOptionSpec {
                        key,
                        label,
                        description: raw
                            .get("description")
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string),
                        kind,
                        required: raw
                            .get("required")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        default_value: raw.get("default").cloned(),
                    })
                })
                .collect::<Vec<_>>();
            if !parsed_opts.is_empty() {
                item.options = parsed_opts;
            }
        }
        if let Some(vals) = json.get("values").and_then(|v| v.as_object()) {
            item.option_values = vals
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
        }
        if let Some(eff) = json.get("effective_values").and_then(|v| v.as_object()) {
            item.effective_values = eff
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
        }
        if let Some(sec) = json.get("configured_secrets").and_then(|v| v.as_array()) {
            item.configured_secrets = sec
                .iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect();
        }
        if self.selected_plugin_id.as_deref() == Some(plugin_id) {
            self.draft_values = item.option_values.clone();
            self.clear_draft_secrets();
            self.unset_keys.clear();
        }
    }

    pub fn select_plugin(&mut self, plugin_id: &str) {
        self.clear_draft_secrets();
        self.unset_keys.clear();
        self.active_scenario_step = 0;
        self.scenario_preview_result = None;
        self.error_message = None;
        self.selected_plugin_id = Some(plugin_id.to_string());
        if let Some(item) = self.catalog.iter().find(|c| c.summary.id == plugin_id) {
            self.draft_values = item.option_values.clone();
        } else {
            self.draft_values.clear();
        }
    }

    pub fn selected_plugin(&self) -> Option<&PluginCatalogItem> {
        let id = self.selected_plugin_id.as_deref()?;
        self.catalog.iter().find(|c| c.summary.id == id)
    }

    pub fn clear_draft_secrets(&mut self) {
        for val in self.draft_secrets.values_mut() {
            val.zeroize();
        }
        self.draft_secrets.clear();
    }
}

impl Drop for PluginManagerState {
    fn drop(&mut self) {
        self.clear_draft_secrets();
    }
}

#[derive(Clone, Default)]
pub struct PluginManagerActions {
    pub on_select_plugin: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_refresh_catalog: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_bool_option: Option<Rc<dyn Fn(String, String, bool, &mut Window, &mut App)>>,
    pub on_save_options: Option<
        Rc<
            dyn Fn(
                String,
                BTreeMap<String, serde_json::Value>,
                BTreeMap<String, String>,
                Vec<String>,
                &mut Window,
                &mut App,
            ),
        >,
    >,
    pub on_unset_secret: Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>>,
    pub on_execute_action: Option<Rc<dyn Fn(String, PluginSlot, String, &mut Window, &mut App)>>,
    pub on_scenario_step:
        Option<Rc<dyn Fn(String, usize, PluginScenarioStep, &mut Window, &mut App)>>,
    pub on_copy_dir: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub search_input: Option<Entity<InputState>>,
    pub option_inputs: BTreeMap<String, Entity<InputState>>,
    pub secret_inputs: BTreeMap<String, Entity<InputState>>,
}

// ---------- Existing Stage D drawer entry point (signature preserved!) ----------

/// Render the active Stage D side drawer in GPUI with full light/dark theme awareness.
pub fn render_active_drawer(
    active: ActiveDrawer,
    clipboard: &ClipboardDrawerState,
    history: &HistoryPanelState,
    trash: &TrashPanelState,
    devices: &SpaceDevicePanelState,
) -> Option<AnyElement> {
    match active {
        ActiveDrawer::None => None,
        ActiveDrawer::Clipboard => Some(render_clipboard_panel(
            100,
            clipboard,
            ClipboardPanelActions::default(),
        )),
        ActiveDrawer::History => Some(render_history_panel(
            200,
            history,
            HistoryPanelActions::default(),
        )),
        ActiveDrawer::Trash => Some(render_trash_panel(300, trash, TrashPanelActions::default())),
        ActiveDrawer::DevicesAndSpace => Some(render_devices_panel(
            400,
            devices,
            DevicesPanelActions::default(),
        )),
    }
}

// ---------- Interactive Panel Builders ----------

pub fn render_clipboard_panel(
    id_seed: u64,
    state: &ClipboardDrawerState,
    actions: ClipboardPanelActions,
) -> AnyElement {
    ClipboardPanelElement {
        id_seed,
        state: state.clone(),
        actions,
    }
    .into_any_element()
}

pub fn render_history_panel(
    id_seed: u64,
    state: &HistoryPanelState,
    actions: HistoryPanelActions,
) -> AnyElement {
    HistoryPanelElement {
        id_seed,
        state: state.clone(),
        actions,
    }
    .into_any_element()
}

pub fn render_trash_panel(
    id_seed: u64,
    state: &TrashPanelState,
    actions: TrashPanelActions,
) -> AnyElement {
    TrashPanelElement {
        id_seed,
        state: state.clone(),
        actions,
    }
    .into_any_element()
}

pub fn render_devices_panel(
    id_seed: u64,
    state: &SpaceDevicePanelState,
    actions: DevicesPanelActions,
) -> AnyElement {
    DevicesPanelElement {
        id_seed,
        state: state.clone(),
        actions,
    }
    .into_any_element()
}

pub fn render_plugin_manager_panel(
    id_seed: u64,
    state: &PluginManagerState,
    actions: PluginManagerActions,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
) -> AnyElement {
    PluginManagerPanelElement {
        id_seed,
        state: state.clone(),
        actions,
        mermaid_cache,
        security_audit,
    }
    .into_any_element()
}

/// Build an imperative `AlertDialog` for two-phase Trash shred confirmation (`confirm_nonce` bound).
pub fn build_trash_confirm_alert_dialog(
    confirm: PendingTrashConfirmation,
    locale: crate::prefs::Locale,
    actions: TrashPanelActions,
    cx: &mut App,
) -> AlertDialog {
    let s = t(locale);
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    let commit_cb = actions.on_commit_pending.clone();
    let cancel_cb = actions.on_cancel_pending.clone();
    let action_title = match confirm.action.as_str() {
        "expedite_shred" => {
            if is_zh {
                "确认立即碎纸".to_string()
            } else {
                s.shred_title_expedite.to_string()
            }
        }
        "confirm_pending" => {
            if is_zh {
                "确认待碎纸密钥".to_string()
            } else {
                s.shred_title_pending.to_string()
            }
        }
        "purge_history" => {
            if is_zh {
                "确认清理历史密钥".to_string()
            } else {
                s.shred_title_purge.to_string()
            }
        }
        other => other.to_string(),
    };
    let description = if is_zh {
        format!(
            "操作类型：{} · 影响密钥 {} 个 · 目标块 {} 个。\n7 天宽限期外或显式确认后将执行加密碎纸，此操作不可撤销（已绑定当前会话一次性 nonce）。",
            confirm.action,
            confirm.key_count,
            confirm.target_block_ids.len()
        )
    } else {
        format!(
            "Action: {} · {} key(s) · {} block(s).\nOnce executed, encrypted keys are permanently erased and ciphertext cannot be recovered (bound to a single-use session confirmation).",
            confirm.action,
            confirm.key_count,
            confirm.target_block_ids.len()
        )
    };
    let confirm_payload = confirm;

    AlertDialog::new(cx)
        .confirm()
        .centered()
        .title(action_title)
        .description(description)
        .ok_text(s.shred_confirm_btn)
        .ok_variant(ButtonVariant::Danger)
        .cancel_text(s.common_cancel)
        .on_ok(move |_, window, cx| {
            if let Some(ref cb) = commit_cb {
                cb(confirm_payload.clone(), window, cx);
            }
            true
        })
        .on_cancel(move |_, window, cx| {
            if let Some(ref cb) = cancel_cb {
                cb(window, cx);
            }
            true
        })
}

/// Build an imperative `AlertDialog` for two-phase Device / Space action confirmation.
pub fn build_device_confirm_alert_dialog(
    confirm: PendingDeviceConfirmation,
    locale: crate::prefs::Locale,
    actions: DevicesPanelActions,
    cx: &mut App,
) -> AlertDialog {
    let s = t(locale);
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    let commit_cb = actions.on_commit_pending.clone();
    let cancel_cb = actions.on_cancel_pending.clone();
    let is_destructive = confirm.action.contains("revoke") || confirm.action.contains("recover");
    let description = if is_zh {
        format!(
            "即将执行设备/空间操作：{}\n摘要：{}\n确认后将提交当前会话一次性 confirm_nonce。",
            confirm.action, confirm.summary
        )
    } else {
        format!(
            "Device / space action: {}\nSummary: {}\nConfirming submits the single-use confirmation token for this session.",
            confirm.action, confirm.summary
        )
    };
    let confirm_payload = confirm;

    AlertDialog::new(cx)
        .confirm()
        .centered()
        .title(if is_zh {
            "确认设备与空间操作"
        } else {
            "Confirm Device & Space Action"
        })
        .description(description)
        .ok_text(s.devices_confirm_submit)
        .ok_variant(if is_destructive {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Primary
        })
        .cancel_text(s.common_cancel)
        .on_ok(move |_, window, cx| {
            if let Some(ref cb) = commit_cb {
                cb(confirm_payload.clone(), window, cx);
            }
            true
        })
        .on_cancel(move |_, window, cx| {
            if let Some(ref cb) = cancel_cb {
                cb(window, cx);
            }
            true
        })
}

// ---------- Internal RenderOnce Elements ----------

#[derive(IntoElement)]
struct ClipboardPanelElement {
    id_seed: u64,
    state: ClipboardDrawerState,
    actions: ClipboardPanelActions,
}

impl RenderOnce for ClipboardPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);
        let is_zh = state.locale == crate::prefs::Locale::ZhCn;

        let mut header_actions = div().flex().items_center().gap_1p5();
        if state.has_undo {
            let undo_cb = actions.on_undo.clone();
            header_actions = header_actions
                .child(
                    UiButton::new(("clip-undo", id_seed))
                        .secondary()
                        .compact()
                        .label(if is_zh { "撤销复制" } else { "Undo" })
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = undo_cb {
                                cb(window, cx);
                            }
                        }),
                )
                .child(ui_keycap("⌘Z", &pal));
        }
        {
            let toggle_cleanup_cb = actions.on_toggle_cleanup.clone();
            header_actions = header_actions.child(
                UiButton::new(("clip-cleanup-toggle", id_seed))
                    .tone(if state.cleanup_open {
                        ActionTone::SoftAccent
                    } else {
                        ActionTone::Ghost
                    })
                    .compact()
                    .label(s.clip_cleanup)
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = toggle_cleanup_cb {
                            cb(window, cx);
                        }
                    }),
            );
        }
        if let Some(refresh_cb) = actions.on_refresh.clone() {
            header_actions = header_actions.child(
                UiButton::new(("clip-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.common_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("clip-close", id_seed),
                s.common_close,
                move |_, window, cx| close_cb(window, cx),
            ));
        }

        let header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(s.clip_drawer_title),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(5.0))
                            .bg(pal.bg_inset)
                            .text_xs()
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .child(format_count(s.clip_count_chip, state.total_count)),
                    ),
            )
            .child(header_actions);

        // Watch switches
        let watch_enabled = state.watch.watch_enabled;
        let watch_paused = state.watch.watch_paused;
        let on_watch_en = actions.on_toggle_watch_enabled.clone();
        let on_watch_pause = actions.on_toggle_watch_paused.clone();

        let watch_bar = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .p_2()
            .rounded(px(8.0))
            .bg(pal.bg_inset)
            .border_1()
            .border_color(pal.border_subtle)
            .child(
                Switch::new(("clip-watch-en", id_seed))
                    .small()
                    .checked(watch_enabled)
                    .label(s.clip_watch_auto_label)
                    .on_change(move |checked, window, cx| {
                        if let Some(ref cb) = on_watch_en {
                            cb(*checked, window, cx);
                        }
                    }),
            )
            .child(
                Switch::new(("clip-watch-pause", id_seed))
                    .small()
                    .checked(watch_paused)
                    .disabled(!watch_enabled)
                    .label(s.clip_watch_pause_label)
                    .on_change(move |checked, window, cx| {
                        if let Some(ref cb) = on_watch_pause {
                            cb(*checked, window, cx);
                        }
                    }),
            )
            .when_else(
                !state.watch.auto_apply_mirror.is_empty(),
                |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(pal.text_muted)
                            .child({
                                let mode_label = match state.watch.auto_apply_mirror.as_str() {
                                    "silent" | "on" | "true" => s.clip_watch_mode_silent,
                                    "off" | "false" => s.clip_watch_mode_off,
                                    "inbox-only" | "inbox" => s.clip_watch_mode_inbox,
                                    _ => s.clip_watch_mode_on,
                                };
                                format_placeholders(s.clip_watch_auto_write, &[("mode", mode_label)])
                            }),
                    )
                },
                |d| d,
            );

        // Search & filter bar (unified segmented lens control)
        let mut filter_track = ui_segmented_track(true, &pal);
        let filters: [(&str, Option<&str>); 3] = [
            (s.clip_filter_all, None),
            (s.clip_filter_text, Some("text")),
            (s.clip_filter_image, Some("image")),
        ];
        for (label, kind_opt) in filters {
            let active = state.filter_kind.as_deref() == kind_opt;
            let cb = actions.on_filter_kind.clone();
            let next_kind = kind_opt.map(ToString::to_string);
            filter_track = filter_track.child(
                ui_segmented_item(
                    SharedString::from(format!("clip-filter-{id_seed}-{label}")),
                    label,
                    active,
                    true,
                    &pal,
                )
                .on_click(move |_, window, cx| {
                    if let Some(ref f) = cb {
                        f(next_kind.clone(), window, cx);
                    }
                }),
            );
        }
        let filter_row = div().w_full().flex().items_center().child(filter_track);

        let mut search_bar = div().w_full().flex().flex_col().gap_2();
        if let Some(ref search_input) = actions.search_input {
            search_bar = search_bar.child(
                Input::new(search_input)
                    .small()
                    .cleanable(true)
                    .prefix(div().text_xs().text_color(pal.text_muted).child(s.clip_search_prefix)),
            );
        } else if !state.search_query.is_empty() {
            search_bar = search_bar.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(pal.bg_inset)
                    .text_xs()
                    .text_color(pal.text_muted)
                    .child(format_placeholders(
                        s.clip_filter_query_label,
                        &[("query", state.search_query.as_str())],
                    )),
            );
        }
        search_bar = search_bar.child(filter_row);

        // Storage & Cloud Quota bar
        let quota_bar = render_clip_quota_bar(&state, &pal);
        let cleanup_panel = state
            .cleanup_open
            .then(|| render_clip_cleanup_panel(id_seed, &state, &actions, &pal));

        let mut list_body = div()
            .id(("clip-scroll", id_seed))
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .pr_3()
            .overflow_y_scrollbar();

        if state.items.is_empty() {
            list_body = list_body.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.clip_empty_title))
                        .description(
                            EmptyDescription::new().child(s.clip_empty_desc),
                        ),
                ),
            );
        } else {
            for (idx, item) in state.items.iter().enumerate() {
                let clip_id = item.clip_id.clone();
                let preview = item
                    .text_preview
                    .as_deref()
                    .unwrap_or(if item.kind == "image" {
                        s.clip_bitmap_fallback
                    } else {
                        ""
                    })
                    .to_string();
                let size_text = item
                    .blob_bytes
                    .map(|b| format_bytes(b.max(0) as u64))
                    .unwrap_or_else(|| format!("{} B", preview.len()));

                let thumb_el = if item.kind == "image" {
                    state
                        .full_image_cache
                        .get(&item.clip_id)
                        .or_else(|| {
                            state
                                .thumb_cache
                                .get_or_decode(&item.clip_id, item.thumb_data_url.as_deref())
                        })
                        .map(|(render_img, w, h)| {
                            let scale = (340.0 / w.max(1) as f32)
                                .min(136.0 / h.max(1) as f32)
                                .min(1.0);
                            let disp_w = ((w as f32) * scale).round().max(32.0);
                            let disp_h = ((h as f32) * scale).round().max(24.0);
                            let open_lb = actions.on_open_lightbox.clone();
                            let lb_id = clip_id.clone();
                            div()
                                .id(SharedString::from(format!("clip-thumb-{id_seed}-{idx}")))
                                .w_full()
                                .py_1()
                                .px_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .rounded(px(7.0))
                                .bg(pal.bg_inset)
                                .border_1()
                                .border_color(pal.image_outline)
                                .hover(|h| h.border_color(pal.border_focus))
                                .overflow_hidden()
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = open_lb {
                                        cb(Some(lb_id.clone()), window, cx);
                                    }
                                })
                                .child(img(render_img).w(px(disp_w)).h(px(disp_h)))
                        })
                } else {
                    None
                };

                let apply_cb = actions.on_apply_copy.clone();
                let promote_cb = actions.on_promote.clone();
                let delete_cb = actions.on_delete.clone();
                let id_copy = clip_id.clone();
                let id_promote = clip_id.clone();
                let id_delete = clip_id.clone();
                let fallback_text = item.text_preview.clone().unwrap_or_default();

                let card = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2p5()
                    .rounded(px(R_INSET))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border)
                    .shadow(shadow_card_rest(&pal))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .text_xs()
                            .font_features(tnum_features())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.0))
                                            .bg(pal.bg_inset)
                                            .text_color(pal.text_secondary)
                                            .child(if item.kind == "image" {
                                                if is_zh { "图片" } else { "Image" }
                                            } else if is_zh {
                                                "文本"
                                            } else {
                                                "Text"
                                            }),
                                    )
                                    .when_else(
                                        !item.source_mode.is_empty(),
                                        |d| {
                                            d.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(4.0))
                                                    .bg(pal.bg_inset)
                                                    .text_color(pal.text_muted)
                                                    .child(localize_clip_source(
                                                        &item.source_mode,
                                                        is_zh,
                                                    )),
                                            )
                                        },
                                        |d| d,
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(pal.text_muted)
                                    .child(format!(
                                        "{} · {}",
                                        format_relative_time_ms(item.created_at_ms, is_zh),
                                        size_text
                                    )),
                            ),
                    )
                    .when_some(thumb_el, |d, el| d.child(el))
                    .when_else(
                        !preview.is_empty(),
                        |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_secondary)
                                    .child(preview),
                            )
                        },
                        |d| d,
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_1p5()
                            .child(
                                UiButton::new(SharedString::from(format!(
                                    "clip-copy-{id_seed}-{idx}"
                                )))
                                .secondary()
                                .compact()
                                .label(s.clip_lightbox_copy)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = apply_cb {
                                        cb(id_copy.clone(), window, cx);
                                    } else if !fallback_text.is_empty() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            fallback_text.clone(),
                                        ));
                                    }
                                }),
                            )
                            .child(
                                UiButton::new(SharedString::from(format!(
                                    "clip-promote-{id_seed}-{idx}"
                                )))
                                .ghost()
                                .compact()
                                .label(s.clip_promote)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = promote_cb {
                                        cb(id_promote.clone(), window, cx);
                                    }
                                }),
                            )
                            .child(
                                UiButton::new(SharedString::from(format!(
                                    "clip-del-{id_seed}-{idx}"
                                )))
                                .danger_ghost()
                                .compact()
                                .label(s.clip_delete)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = delete_cb {
                                        cb(id_delete.clone(), window, cx);
                                    }
                                }),
                            ),
                    );

                list_body = list_body.child(card);
            }

            if let Some(cursor) = state.next_cursor().map(ToString::to_string) {
                let load_more = actions.on_load_more.clone();
                list_body = list_body.child(
                    UiButton::new(("clip-load-more", id_seed))
                        .secondary()
                        .medium()
                        .w_full()
                        .label(s.clip_load_more)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = load_more {
                                cb(cursor.clone(), window, cx);
                            }
                        }),
                );
            }
        }

        div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .bg(pal.bg_elev)
            .p_3()
            .gap_2p5()
            .child(header)
            .child(watch_bar)
            .child(search_bar)
            .child(quota_bar)
            .when_some(cleanup_panel, |d, el| d.child(el))
            .child(list_body)
            .into_any_element()
    }
}

fn render_clip_cleanup_panel(
    id_seed: u64,
    state: &ClipboardDrawerState,
    actions: &ClipboardPanelActions,
    pal: &EditorialPalette,
) -> AnyElement {
    let s = t(state.locale);
    let scopes = [
        (ClipDeleteScope::Local, s.clip_cleanup_scope_local),
        (ClipDeleteScope::Cloud, s.clip_cleanup_scope_cloud),
        (ClipDeleteScope::All, s.clip_cleanup_scope_all),
    ];
    let mut scope_row = div().w_full().flex().flex_wrap().gap_1p5();
    for (idx, (scope, label)) in scopes.into_iter().enumerate() {
        let active = state.cleanup_scope == scope;
        let cb = actions.on_select_cleanup_scope.clone();
        scope_row = scope_row.child(
            UiButton::new(SharedString::from(format!("clip-cleanup-scope-{id_seed}-{idx}")))
                .tone(if active {
                    ActionTone::SoftAccent
                } else {
                    ActionTone::Secondary
                })
                .compact()
                .disabled(state.cleanup_busy)
                .label(label)
                .on_click(move |_, window, cx| {
                    if let Some(ref f) = cb {
                        f(scope, window, cx);
                    }
                }),
        );
    }

    let rules = [
        (ClipCleanupRule::OlderThan30Days, s.clip_cleanup_rule_30d),
        (ClipCleanupRule::OlderThan7Days, s.clip_cleanup_rule_7d),
        (ClipCleanupRule::KeepLatest200, s.clip_cleanup_rule_keep_200),
        (ClipCleanupRule::ImagesOnly, s.clip_cleanup_rule_images),
        (ClipCleanupRule::All, s.clip_cleanup_rule_all),
    ];
    let mut rule_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap_1p5()
        .pt_1p5()
        .border_t_1()
        .border_color(pal.border_subtle);
    for (idx, (rule, label)) in rules.into_iter().enumerate() {
        let active = state.cleanup_rule == rule;
        let cb = actions.on_select_cleanup_rule.clone();
        rule_row = rule_row.child(
            UiButton::new(SharedString::from(format!("clip-cleanup-rule-{id_seed}-{idx}")))
                .tone(if active {
                    ActionTone::SoftAccent
                } else {
                    ActionTone::Secondary
                })
                .compact()
                .disabled(state.cleanup_busy)
                .label(label)
                .on_click(move |_, window, cx| {
                    if let Some(ref f) = cb {
                        f(rule, window, cx);
                    }
                }),
        );
    }

    let preview_cb = actions.on_cleanup_preview.clone();
    let run_cb = actions.on_cleanup_execute.clone();
    let actions_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_end()
        .gap_1p5()
        .pt_1p5()
        .border_t_1()
        .border_color(pal.border_subtle)
        .child(
            UiButton::new(("clip-cleanup-preview", id_seed))
                .secondary()
                .compact()
                .disabled(state.cleanup_busy || state.cleanup_rule == ClipCleanupRule::All)
                .label(s.clip_cleanup_preview)
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = preview_cb {
                        cb(window, cx);
                    }
                }),
        )
        .child(
            UiButton::new(("clip-cleanup-run", id_seed))
                .danger_solid()
                .compact()
                .disabled(state.cleanup_busy)
                .label(s.clip_cleanup_execute)
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = run_cb {
                        cb(window, cx);
                    }
                }),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .p_2p5()
        .rounded(px(R_INSET))
        .bg(pal.bg_card)
        .border_1()
        .border_color(pal.border)
        .shadow(shadow_card_rest(pal))
        .child(scope_row)
        .child(rule_row)
        .when_some(state.cleanup_preview_text.clone(), |d, txt| {
            d.child(
                div()
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .font_features(tnum_features())
                    .child(txt),
            )
        })
        .when_some(state.cleanup_error.clone(), |d, err| {
            d.child(div().text_xs().text_color(pal.red).child(err))
        })
        .child(actions_row)
        .into_any_element()
}

fn render_clip_quota_bar(state: &ClipboardDrawerState, pal: &EditorialPalette) -> AnyElement {
    let s = t(state.locale);
    let mut bar = div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded(px(6.0))
        .bg(pal.bg_inset)
        .border_1()
        .border_color(pal.border_subtle)
        .text_xs()
        .font_features(tnum_features())
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .text_color(pal.text_muted)
                .child(format_placeholders(
                    s.clip_local_cache_summary,
                    &[
                        ("bytes", &format_bytes(state.local_blob_bytes)),
                        ("files", &state.local_blob_files.to_string()),
                    ],
                ))
                .when_else(
                    state.uncached_blob_items > 0,
                    |d| d.child(format_count(s.clip_uncached_count, state.uncached_blob_items)),
                    |d| d,
                ),
        );

    if let Some(ref q) = state.cloud_quota {
        let ratio = if q.limit_bytes > 0 {
            (q.used_bytes as f32 / q.limit_bytes as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fill_color = if ratio >= 1.0 {
            pal.red
        } else if ratio >= 0.8 {
            pal.amber
        } else {
            pal.accent
        };
        let pct_w = (ratio * 100.0).round();
        bar = bar
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_color(if ratio >= 0.8 { fill_color } else { pal.text_secondary })
                    .child(format_placeholders(
                        s.clip_cloud_quota_summary,
                        &[
                            ("used", &format_bytes(q.used_bytes)),
                            ("limit", &format_bytes(q.limit_bytes)),
                            ("items", &q.item_count.to_string()),
                            ("max", &q.item_limit.to_string()),
                        ],
                    )),
            )
            .child(
                div()
                    .w_full()
                    .h(px(5.0))
                    .rounded(px(3.0))
                    .bg(pal.border_subtle)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(gpui_kit::relative((pct_w / 100.0).clamp(0.0, 1.0)))
                            .bg(fill_color),
                    ),
            );
        if ratio >= 0.8 {
            bar = bar.child(
                div()
                    .text_xs()
                    .text_color(fill_color)
                    .child(if ratio >= 1.0 {
                        s.clip_quota_full
                    } else {
                        s.clip_quota_warn
                    }),
            );
        }
    }

    if state.rejected_svg_count > 0 {
        bar = bar.child(
            div()
                .text_color(pal.amber)
                .child(format_count(
                    s.clip_blocked_svg_notice,
                    state.rejected_svg_count as usize,
                )),
        );
    }

    bar.into_any_element()
}

#[derive(IntoElement)]
struct HistoryPanelElement {
    id_seed: u64,
    state: HistoryPanelState,
    actions: HistoryPanelActions,
}

impl RenderOnce for HistoryPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);
        let is_zh = state.locale == crate::prefs::Locale::ZhCn;

        let mut header_actions = div().flex().items_center().gap_1p5();
        if let Some(refresh_cb) = actions.on_refresh.clone() {
            header_actions = header_actions.child(
                UiButton::new(("hist-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.common_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("hist-close", id_seed),
                s.common_close,
                move |_, window, cx| close_cb(window, cx),
            ));
        }

        let header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(s.history_panel_title),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(5.0))
                            .bg(pal.bg_inset)
                            .text_xs()
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .child(format_count(s.history_count_chip, state.entries.len())),
                    )
                    .when_else(
                        state.is_locked_block,
                        |d| {
                            d.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .bg(pal.amber_soft)
                                    .text_xs()
                                    .text_color(pal.amber)
                                    .child(s.history_vault_badge),
                            )
                        },
                        |d| d,
                    ),
            )
            .child(header_actions);

        let diff_section = state.word_diff.as_ref().map(|diff| {
            let revert_btn = state.selected_op_id.clone().and_then(|op_id| {
                let is_shredded = state
                    .entries
                    .iter()
                    .find(|e| e.op_id == op_id)
                    .is_some_and(|e| e.shredded || !e.content_available);
                if is_shredded {
                    return None;
                }
                actions.on_revert_to_op.clone().map(|revert_cb| {
                    UiButton::new(("hist-revert", id_seed))
                        .primary()
                        .compact()
                        .label(s.history_revert_btn)
                        .on_click(move |_, window, cx| revert_cb(op_id.clone(), window, cx))
                })
            });

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(render_inline_word_diff_lines(
                    id_seed + 17,
                    diff,
                    Some(s.history_diff_old_label),
                    Some(s.history_diff_new_label),
                    cx,
                ))
                .when_some(revert_btn, |d, btn| {
                    d.child(div().w_full().flex().justify_end().child(btn))
                })
        });

        let mut list_body = div()
            .id(("hist-scroll", id_seed))
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_1p5()
            .pr_3()
            .overflow_y_scrollbar();

        if state.entries.is_empty() {
            list_body = list_body.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.history_empty))
                        .description(EmptyDescription::new().child(s.history_empty_desc)),
                ),
            );
        } else {
            for (idx, entry) in state.entries.iter().enumerate() {
                let selected = state.selected_op_id.as_deref() == Some(entry.op_id.as_str());
                let select_cb = actions.on_select_op.clone();
                let op_id = entry.op_id.clone();
                let disabled = entry.shredded || !entry.content_available;

                list_body = list_body.child(
                    div()
                        .id(SharedString::from(format!("hist-entry-{id_seed}-{idx}")))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2p5()
                        .rounded(px(R_INSET))
                        .bg(if selected { pal.bg_active } else { pal.bg_card })
                        .border_1()
                        .border_color(if selected {
                            pal.border_focus
                        } else {
                            pal.border
                        })
                        .shadow(shadow_card_rest(&pal))
                        .when_else(
                            !disabled,
                            |d| {
                                d.cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(if selected {
                                            pal.bg_active
                                        } else {
                                            pal.bg_hover
                                        })
                                    })
                                    .active(|a| a.bg(pal.bg_active))
                            },
                            |d| d.cursor_not_allowed().opacity(0.60),
                        )
                        .on_click(move |_, window, cx| {
                            if !disabled {
                                if let Some(ref cb) = select_cb {
                                    cb(op_id.clone(), window, cx);
                                }
                            }
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .font_features(tnum_features())
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text)
                                        .child(format!(
                                            "{} · {}",
                                            localize_op_type(&entry.op_type, is_zh),
                                            if entry.actor == "human" {
                                                s.history_actor_user
                                            } else {
                                                entry.actor.as_str()
                                            }
                                        )),
                                )
                                .child(
                                    div()
                                        .text_color(if entry.shredded {
                                            pal.red
                                        } else if entry.is_locked {
                                            pal.amber
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(if entry.shredded {
                                            s.history_tag_shredded
                                        } else if entry.is_locked {
                                            s.history_vault_badge
                                        } else {
                                            s.history_tag_standard
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .font_family(mono_font.clone())
                                .text_xs()
                                .text_color(pal.text_muted)
                                .font_features(tnum_features())
                                .child(format!(
                                    "{} · {} ({})",
                                    format_date_time_ms(entry.created_at_ms),
                                    format_relative_time_ms(entry.created_at_ms, is_zh),
                                    short_id(&entry.device_id),
                                )),
                        ),
                );
            }
        }

        div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .bg(pal.bg_elev)
            .p_3()
            .gap_2p5()
            .child(header)
            .when_some(diff_section, |d, diff_el| d.child(diff_el))
            .child(list_body)
            .into_any_element()
    }
}

#[derive(IntoElement)]
struct TrashPanelElement {
    id_seed: u64,
    state: TrashPanelState,
    actions: TrashPanelActions,
}

impl RenderOnce for TrashPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);

        let mut header_actions = div().flex().items_center().gap_1p5();
        if !state.items.is_empty() {
            if let Some(expedite_all_cb) = actions.on_prepare_shred.clone() {
                let all_ids: Vec<String> = state.items.iter().map(|i| i.id.clone()).collect();
                header_actions = header_actions.child(
                    UiButton::new(("trash-expedite-all", id_seed))
                        .danger()
                        .compact()
                        .label(s.trash_expedite_all)
                        .on_click(move |_, window, cx| {
                            expedite_all_cb(
                                "expedite_shred".to_string(),
                                all_ids.clone(),
                                window,
                                cx,
                            );
                        }),
                );
            }
        }
        if let Some(refresh_cb) = actions.on_refresh.clone() {
            header_actions = header_actions.child(
                UiButton::new(("trash-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.common_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("trash-close", id_seed),
                s.common_close,
                move |_, window, cx| close_cb(window, cx),
            ));
        }

        let header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(s.trash_panel_title),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(5.0))
                            .bg(pal.bg_inset)
                            .text_xs()
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .child(format_count(s.clip_count_chip, state.items.len())),
                    ),
            )
            .child(header_actions);

        let pending_item_ids: Vec<String> = state
            .items
            .iter()
            .filter(|i| i.shred_state == "pending_confirm")
            .map(|i| i.id.clone())
            .collect();
        let pending_count = state.pending_confirm_count.max(pending_item_ids.len());

        let pending_shred_banner = if pending_count > 0 {
            let prep_cb = actions.on_prepare_shred.clone();
            let target_ids = pending_item_ids;
            Some(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .p_2p5()
                    .rounded(px(R_INSET))
                    .bg(pal.amber_soft)
                    .border_1()
                    .border_color(pal.vault_border)
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(pal.amber)
                            .font_features(tnum_features())
                            .child(format_count(s.trash_pending_alert, pending_count)),
                    )
                    .child(
                        UiButton::new(("trash-confirm-pending-all", id_seed))
                            .danger()
                            .compact()
                            .label(format_count(s.trash_confirm_pending, pending_count))
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = prep_cb {
                                    cb("confirm_pending".to_string(), target_ids.clone(), window, cx);
                                }
                            }),
                    ),
            )
        } else {
            None
        };

        let confirm_card = state.pending_confirm.as_ref().map(|confirm| {
            let commit_cb = actions.on_commit_pending.clone();
            let cancel_cb = actions.on_cancel_pending.clone();
            let confirm_payload = confirm.clone();

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(R_INSET))
                .bg(pal.red_soft)
                .border_1()
                .border_color(pal.red.opacity(0.40))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.red)
                        .font_features(tnum_features())
                        .child(format_placeholders(
                            s.trash_second_confirm_banner,
                            &[
                                ("action", confirm.action.as_str()),
                                ("keys", &confirm.key_count.to_string()),
                            ],
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1p5()
                        .child(
                            UiButton::new(("trash-commit-cancel", id_seed))
                                .secondary()
                                .compact()
                                .label(s.common_cancel)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = cancel_cb {
                                        cb(window, cx);
                                    }
                                }),
                        )
                        .child(
                            UiButton::new(("trash-commit-ok", id_seed))
                                .danger_solid()
                                .compact()
                                .label(s.shred_confirm_btn)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = commit_cb {
                                        cb(confirm_payload.clone(), window, cx);
                                    }
                                }),
                        ),
                )
        });

        let mut list_body = div()
            .id(("trash-scroll", id_seed))
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .pr_3()
            .overflow_y_scrollbar();

        if state.items.is_empty() {
            list_body = list_body.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.trash_empty))
                        .description(
                            EmptyDescription::new().child(s.trash_empty_desc),
                        ),
                ),
            );
        } else {
            for (idx, item) in state.items.iter().enumerate() {
                let restore_cb = actions.on_restore.clone();
                let expedite_cb = actions.on_prepare_shred.clone();
                let id_restore = item.id.clone();
                let id_shred = item.id.clone();
                let is_locked = item.is_locked;
                let preview_text = if item.is_locked {
                    s.trash_locked_card_preview.to_string()
                } else {
                    item.preview
                        .clone()
                        .unwrap_or_else(|| s.trash_empty_block_preview.to_string())
                };

                list_body = list_body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_2p5()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(pal.border)
                        .shadow(shadow_card_rest(&pal))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .font_features(tnum_features())
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text)
                                        .child(format!(
                                            "{} · {}",
                                            if item.buffer_name.is_empty() {
                                                short_id(&item.buffer_id)
                                            } else {
                                                item.buffer_name.as_str()
                                            },
                                            short_id(&item.id)
                                        )),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .bg(if item.shred_state == "pending_confirm" {
                                            pal.amber_soft
                                        } else {
                                            pal.bg_inset
                                        })
                                        .text_color(if item.shred_state == "pending_confirm" {
                                            pal.amber
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(if item.shred_state == "pending_confirm" {
                                            s.trash_state_pending_confirm.to_string()
                                        } else if let Some(nb) = item.shred_not_before_ms {
                                            format_placeholders(
                                                s.trash_shred_earliest,
                                                &[("time", &format_date_time_ms(nb))],
                                            )
                                        } else {
                                            s.trash_within_grace.to_string()
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(preview_text),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap_1p5()
                                .child(
                                    UiButton::new(SharedString::from(format!(
                                        "trash-restore-{id_seed}-{idx}"
                                    )))
                                    .secondary()
                                    .compact()
                                    .label(s.trash_restore)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = restore_cb {
                                            cb(id_restore.clone(), is_locked, window, cx);
                                        }
                                    }),
                                )
                                .child(
                                    UiButton::new(SharedString::from(format!(
                                        "trash-expedite-{id_seed}-{idx}"
                                    )))
                                    .danger()
                                    .compact()
                                    .label(s.trash_expedite)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = expedite_cb {
                                            cb(
                                                "expedite_shred".to_string(),
                                                vec![id_shred.clone()],
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                                ),
                        ),
                );
            }
        }

        div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .bg(pal.bg_elev)
            .p_3()
            .gap_2p5()
            .child(header)
            .when_some(pending_shred_banner, |d, b| d.child(b))
            .when_some(confirm_card, |d, c| d.child(c))
            .child(list_body)
            .into_any_element()
    }
}

#[derive(IntoElement)]
struct DevicesPanelElement {
    id_seed: u64,
    state: SpaceDevicePanelState,
    actions: DevicesPanelActions,
}

impl RenderOnce for DevicesPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);
        let is_zh = state.locale == crate::prefs::Locale::ZhCn;

        let mut header_actions = div().flex().items_center().gap_1p5();
        if let Some(sync_cb) = actions.on_sync_now.clone() {
            header_actions = header_actions.child(
                UiButton::new(("dev-sync", id_seed))
                    .secondary()
                    .compact()
                    .label(s.devices_sync_now)
                    .on_click(move |_, window, cx| sync_cb(window, cx)),
            );
        }
        if let Some(refresh_cb) = actions.on_refresh.clone() {
            header_actions = header_actions.child(
                UiButton::new(("dev-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.common_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("dev-close", id_seed),
                s.common_close,
                move |_, window, cx| close_cb(window, cx),
            ));
        }

        let header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(s.devices_panel_title),
            )
            .child(header_actions);

        let pending_confirm_card = state.pending_confirm.as_ref().map(|confirm| {
            let commit_cb = actions.on_commit_pending.clone();
            let cancel_cb = actions.on_cancel_pending.clone();
            let confirm_payload = confirm.clone();
            let is_destructive =
                confirm.action.contains("revoke") || confirm.action.contains("recover");

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(R_INSET))
                .bg(if is_destructive {
                    pal.red_soft
                } else {
                    pal.amber_soft
                })
                .border_1()
                .border_color(if is_destructive {
                    pal.red.opacity(0.40)
                } else {
                    pal.vault_border
                })
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_destructive { pal.red } else { pal.amber })
                        .child(format_placeholders(
                            s.devices_pending_confirm,
                            &[("action", confirm.action.as_str())],
                        )),
                )
                .child(
                    div()
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(confirm.summary.to_string()),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1p5()
                        .child(
                            UiButton::new(("dev-confirm-cancel", id_seed))
                                .secondary()
                                .compact()
                                .label(s.common_cancel)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = cancel_cb {
                                        cb(window, cx);
                                    }
                                }),
                        )
                        .child(
                            UiButton::new(("dev-confirm-ok", id_seed))
                                .tone(if is_destructive {
                                    ActionTone::DangerSolid
                                } else {
                                    ActionTone::Primary
                                })
                                .compact()
                                .label(s.devices_confirm_submit)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = commit_cb {
                                        cb(confirm_payload.clone(), window, cx);
                                    }
                                }),
                        ),
                )
        });

        let mut pinned_top = div().w_full().flex().flex_col().gap_2p5();
        let mut body = div()
            .id(("dev-scroll", id_seed))
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .pr_3()
            .overflow_y_scrollbar();

        if state.loading && state.devices_json.is_none() && !state.unclaimed_fresh {
            body = body.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.devices_loading))
                        .description(EmptyDescription::new().child(s.devices_loading_desc)),
                ),
            );
        } else if let Some(ref err_msg) = state.load_error && state.devices_json.is_none() && !state.unclaimed_fresh {
            let retry_cb = actions.on_refresh.clone();
            body = body.child(
                div()
                    .w_full()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .py_8()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(if is_zh {
                                "当前处于本机模式或尚未连接同步服务"
                            } else {
                                "Local mode or sync relay not configured"
                            }),
                    )
                    .child(
                        div()
                            .max_w(px(460.0))
                            .text_center()
                            .text_xs()
                            .text_color(pal.text_muted)
                            .child(err_msg.clone()),
                    )
                    .when_some(retry_cb, |el, cb| {
                        el.child(
                            UiButton::new(("dev-retry-load", id_seed))
                                .secondary()
                                .medium()
                                .icon(IconName::RefreshCw)
                                .label(s.common_refresh)
                                .on_click(move |_, window, cx| cb(window, cx)),
                        )
                    }),
            );
        } else if state.unclaimed_fresh {
            // 3-tab onboarding switcher (unified segmented track)
            let mut tabs_track = ui_segmented_track(false, &pal);
            for (tab, label) in [
                (SpaceOnboardTab::Create, s.onboard_tab_create),
                (SpaceOnboardTab::Claim, s.onboard_tab_join),
                (SpaceOnboardTab::Recover, s.onboard_tab_recover),
            ] {
                let active = state.active_onboard_tab == tab;
                let cb = actions.on_select_onboard_tab.clone();
                tabs_track = tabs_track.child(
                    ui_segmented_item(
                        SharedString::from(format!("dev-tab-{id_seed}-{label}")),
                        label,
                        active,
                        false,
                        &pal,
                    )
                    .on_click(move |_, window, cx| {
                        if let Some(ref f) = cb {
                            f(tab, window, cx);
                        }
                    }),
                );
            }
            let tabs_row = div().w_full().flex().items_center().child(tabs_track);

            let tab_content = match state.active_onboard_tab {
                SpaceOnboardTab::Create => {
                    let invite_ent = actions.invite_code_input.clone();
                    let name_ent = actions.device_name_input.clone();
                    let create_cb = actions.on_prepare_space_create.clone();
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(pal.border)
                        .shadow(shadow_card_rest(&pal))
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(s.devices_create_space_hint),
                        )
                        .when_some(invite_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .when_some(name_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .child(
                            div().flex().justify_end().child(
                                UiButton::new(("dev-onboard-create", id_seed))
                                    .primary()
                                    .medium()
                                    .label(s.onboard_tab_create)
                                    .on_click(move |_, window, cx| {
                                        let invite = invite_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().to_string())
                                            .unwrap_or_default();
                                        let name = name_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().trim().to_string())
                                            .filter(|s| !s.is_empty());
                                        if let Some(ref cb) = create_cb {
                                            cb(invite, name, window, cx);
                                        }
                                    }),
                            ),
                        )
                }
                SpaceOnboardTab::Claim => {
                    let pair_ent = actions.pairing_code_input.clone();
                    let claim_cb = actions.on_prepare_space_claim.clone();
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(pal.border)
                        .shadow(shadow_card_rest(&pal))
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(s.devices_join_space_hint),
                        )
                        .when_some(pair_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .child(
                            div().flex().justify_end().child(
                                UiButton::new(("dev-onboard-claim", id_seed))
                                    .primary()
                                    .medium()
                                    .label(s.devices_join_btn)
                                    .on_click(move |_, window, cx| {
                                        let code = pair_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().to_string())
                                            .unwrap_or_default();
                                        if let Some(ref cb) = claim_cb {
                                            cb(code, window, cx);
                                        }
                                    }),
                            ),
                        )
                }
                SpaceOnboardTab::Recover => {
                    let loc_ent = actions.space_locator_input.clone();
                    let words_ent = actions.recovery_words_input.clone();
                    let name_ent = actions.device_name_input.clone();
                    let recover_cb = actions.on_prepare_space_recover.clone();
                    let revoke_existing = actions.revoke_existing_on_recover;
                    let toggle_revoke_cb = actions.on_toggle_revoke_existing.clone();
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(pal.border)
                        .shadow(shadow_card_rest(&pal))
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(s.devices_recover_hint),
                        )
                        .when_some(loc_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .when_some(words_ent.as_ref(), |d, inp| {
                            d.child(Input::new(inp).small().cleanable(true))
                        })
                        .child(
                            Checkbox::new(("dev-recover-revoke", id_seed))
                                .checked(revoke_existing)
                                .label(s.devices_recover_revoke_label)
                                .on_click(move |checked, window, cx| {
                                    if let Some(ref cb) = toggle_revoke_cb {
                                        cb(*checked, window, cx);
                                    }
                                }),
                        )
                        .child(
                            div().flex().justify_end().child(
                                UiButton::new(("dev-onboard-recover", id_seed))
                                    .primary()
                                    .medium()
                                    .label(s.devices_recover_btn)
                                    .on_click(move |_, window, cx| {
                                        let loc = loc_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().to_string())
                                            .unwrap_or_default();
                                        let words = words_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().to_string())
                                            .unwrap_or_default();
                                        let name = name_ent
                                            .as_ref()
                                            .map(|e| e.read(cx).value().trim().to_string())
                                            .filter(|s| !s.is_empty());
                                        if let Some(ref cb) = recover_cb {
                                            cb(loc, words, name, revoke_existing, window, cx);
                                        }
                                    }),
                            ),
                        )
                }
            };

            body = body.child(tabs_row).child(tab_content);
        } else {
            // Bound space summary + quota (pinned above scroll list so it never scrolls away)
            pinned_top = pinned_top.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border)
                    .shadow(shadow_card_rest(&pal))
                    .text_xs()
                    .font_features(tnum_features())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(format!(
                                "{}：{}",
                                if is_zh { "空间" } else { "Space" },
                                state.space_id.as_deref().unwrap_or(if is_zh {
                                    "本地模式"
                                } else {
                                    "Local only"
                                })
                            )),
                    )
                    .when_some(state.space_locator.as_ref(), |d, loc| {
                        d.child(
                            div()
                                .font_family(mono_font.clone())
                                .text_color(pal.text_muted)
                                .child(loc.clone()),
                        )
                    })
                    .when_some(state.space_quota.as_ref(), |d, q| {
                        d.child(
                            div().text_color(pal.text_secondary).child(if is_zh {
                                format!(
                                    "活跃设备 {} / {} · 笔记日志 {} · 云端剪贴板 {}",
                                    q.active_devices,
                                    q.max_devices
                                        .map(|m| m.to_string())
                                        .unwrap_or_else(|| "不限".to_string()),
                                    format_bytes(q.ops_bytes_used),
                                    format_bytes(q.clip_bytes_used),
                                )
                            } else {
                                format!(
                                    "Active {} / {} · Ops {} · Clip {}",
                                    q.active_devices,
                                    q.max_devices
                                        .map(|m| m.to_string())
                                        .unwrap_or_else(|| "∞".to_string()),
                                    format_bytes(q.ops_bytes_used),
                                    format_bytes(q.clip_bytes_used),
                                )
                            }),
                        )
                    }),
            );

            // Add device bar (pinned above scroll list)
            if let Some(add_cb) = actions.on_prepare_add_device.clone() {
                let name_ent = actions.device_name_input.clone();
                pinned_top = pinned_top.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(name_ent.as_ref(), |d, inp| {
                            d.child(div().flex_1().child(Input::new(inp).small()))
                        })
                        .child(
                            UiButton::new(("dev-add-device", id_seed))
                                .primary()
                                .medium()
                                .icon(IconName::Plus)
                                .label(s.devices_add_btn)
                                .on_click(move |_, window, cx| {
                                    let dev_name = name_ent
                                        .as_ref()
                                        .map(|e| e.read(cx).value().trim().to_string())
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or_else(|| "New Device".to_string());
                                    add_cb(dev_name, "read+clip".to_string(), window, cx);
                                }),
                        ),
                );
            }

            // Transient QR / Pairing code / 24-word recovery secret card (with wipe button)
            if state.transient_recovery_words.is_some()
                || state.active_qr_svg.is_some()
                || state.active_pairing_code.is_some()
            {
                let clear_cb = actions.on_clear_transient_secrets.clone();
                let mut sec_card = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.amber_soft)
                    .border_1()
                    .border_color(pal.vault_border)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.amber)
                                    .child(s.devices_ephemeral_notice),
                            )
                            .child(
                                UiButton::new(("dev-wipe-sec", id_seed))
                                    .danger_ghost()
                                    .compact()
                                    .label(s.devices_wipe_now)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = clear_cb {
                                            cb(window, cx);
                                        }
                                    }),
                            ),
                    );

                if let Some(ref qr_svg) = state.active_qr_svg {
                    if let Ok(rendered_qr) = rasterize_svg_to_render_image(qr_svg.as_str(), 220) {
                        sec_card = sec_card.child(
                            div()
                                .w_full()
                                .flex()
                                .justify_center()
                                .p_2()
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(pal.image_outline)
                                .bg(pal.bg_card)
                                .child(
                                    img(rendered_qr.image)
                                        .w(px(160.0))
                                        .h(px(160.0)),
                                ),
                        );
                    }
                }
                if let Some(ref code) = state.active_pairing_code {
                    let copy_code = code.as_str().to_string();
                    sec_card = sec_card.child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .p_2()
                            .rounded(px(7.0))
                            .bg(pal.bg_card)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(pal.text)
                                    .child(code.as_str().to_string()),
                            )
                            .child(
                                UiButton::new(("dev-copy-pair", id_seed))
                                    .secondary()
                                    .compact()
                                    .icon(IconName::Copy)
                                    .label(s.common_copy)
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_code.clone(),
                                        ));
                                    }),
                            ),
                    );
                }
                if let Some(ref words) = state.transient_recovery_words {
                    let copy_words = words.as_str().to_string();
                    sec_card = sec_card.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .p_2p5()
                            .rounded(px(7.0))
                            .bg(pal.bg_card)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(pal.text)
                                    .child(words.as_str().to_string()),
                            )
                            .child(
                                div().w_full().flex().justify_end().child(
                                    UiButton::new(("dev-copy-words", id_seed))
                                        .secondary()
                                        .compact()
                                        .icon(IconName::Copy)
                                        .label(s.devices_copy_recovery_words)
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_words.clone(),
                                            ));
                                        }),
                                ),
                            ),
                    );
                }
                body = body.child(sec_card);
            }

            // Device list: separate active devices from collapsible revoked devices (matching Web)
            let devices = state.parsed_devices();
            let (revoked_devs, active_devs): (Vec<_>, Vec<_>) = devices
                .into_iter()
                .partition(|d| d.revoked_at_ms.is_some() || d.status == "revoked");
            if active_devs.is_empty() && revoked_devs.is_empty() {
                body = body.child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child(s.devices_empty_title))
                            .description(EmptyDescription::new().child(s.devices_empty_desc)),
                    ),
                );
            } else {
                let render_dev_row = |idx: usize, dev: DeviceInfoDto, is_revoked: bool| {
                    let revoke_cb = actions.on_prepare_revoke_device.clone();
                    let dev_id = dev.device_id.clone();
                    let reason = if state.revoke_reason.is_empty() {
                        "retired".to_string()
                    } else {
                        state.revoke_reason.clone()
                    };
                    let confirm_self = state.revoke_confirm_self || dev.is_current;
                    let seen_label = dev
                        .last_seen_at_ms
                        .map(|ms| format_relative_time_ms(ms, is_zh))
                        .unwrap_or_default();
                    let status_text = if is_revoked {
                        if is_zh { "已移除".to_string() } else { "Revoked".to_string() }
                    } else if dev.online {
                        if seen_label.is_empty() {
                            if is_zh { "在线".to_string() } else { "Online".to_string() }
                        } else if is_zh {
                            format!("在线 · {seen_label}")
                        } else {
                            format!("Online · {seen_label}")
                        }
                    } else if !seen_label.is_empty() {
                        if is_zh {
                            format!("离线 · {seen_label}")
                        } else {
                            format!("Offline · {seen_label}")
                        }
                    } else if is_zh {
                        "离线".to_string()
                    } else {
                        "Offline".to_string()
                    };
                    let (dot_color, dot_halo) = if is_revoked {
                        (pal.red, pal.red.alpha(0.22))
                    } else if dev.online {
                        (pal.green, pal.green.alpha(0.24))
                    } else {
                        (pal.text_muted, transparent_black())
                    };

                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .p_3()
                        .rounded(px(R_INSET))
                        .bg(pal.bg_card)
                        .border_1()
                        .border_color(if dev.is_current {
                            pal.border_focus
                        } else {
                            pal.border
                        })
                        .shadow(if dev.is_current {
                            shadow_card_focus(&pal)
                        } else {
                            shadow_card_rest(&pal)
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(ui_status_dot(dot_color, dot_halo))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text)
                                                .child(dev.device_name.clone()),
                                        )
                                        .when(dev.is_current, |d| {
                                            d.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(5.0))
                                                    .bg(pal.accent_soft)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.accent)
                                                    .child(if is_zh { "当前设备" } else { "This device" }),
                                            )
                                        })
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded(px(5.0))
                                                .bg(pal.bg_inset)
                                                .font_family(mono_font.clone())
                                                .text_color(pal.text_muted)
                                                .child(dev.scope.clone()),
                                        ),
                                )
                                .when_else(
                                    !is_revoked,
                                    |d| {
                                        d.child(
                                            UiButton::new(SharedString::from(format!(
                                                "dev-revoke-{id_seed}-{idx}"
                                            )))
                                            .danger()
                                            .compact()
                                            .label(if is_zh { "移除" } else { "Remove" })
                                            .on_click(move |_, window, cx| {
                                                if let Some(ref cb) = revoke_cb {
                                                    cb(
                                                        dev_id.clone(),
                                                        reason.clone(),
                                                        confirm_self,
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            }),
                                        )
                                    },
                                    |d| d,
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .font_features(tnum_features())
                                .child(
                                    div()
                                        .font_family(mono_font.clone())
                                        .text_color(pal.text_muted)
                                        .child(short_id(&dev.device_id).to_string()),
                                )
                                .child(
                                    div()
                                        .text_color(if is_revoked {
                                            pal.red
                                        } else if dev.online {
                                            pal.green
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(status_text),
                                ),
                        )
                };

                for (idx, dev) in active_devs.into_iter().enumerate() {
                    body = body.child(render_dev_row(idx, dev, false));
                }
                if !revoked_devs.is_empty() {
                    let rev_count = revoked_devs.len();
                    let toggle_rev = actions.on_toggle_show_revoked.clone();
                    let expanded = state.show_revoked;
                    body = body.child(
                        div()
                            .w_full()
                            .pt_1()
                            .child(
                                UiButton::new(("dev-toggle-revoked", id_seed))
                                    .ghost()
                                    .compact()
                                    .label(if is_zh {
                                        format!(
                                            "{} 已移除设备 ({rev_count})",
                                            if expanded { "▾" } else { "▸" }
                                        )
                                    } else {
                                        format!(
                                            "{} Revoked devices ({rev_count})",
                                            if expanded { "▾" } else { "▸" }
                                        )
                                    })
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = toggle_rev {
                                            cb(window, cx);
                                        }
                                    }),
                            ),
                    );
                    if expanded {
                        for (r_idx, dev) in revoked_devs.into_iter().enumerate() {
                            body = body.child(render_dev_row(1000 + r_idx, dev, true));
                        }
                    }
                }
            }
        }

        div()
            .debug_selector(|| "devices-panel".to_string())
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .p_5()
            .gap_3()
            .child(header)
            .when_some(pending_confirm_card, |d, c| d.child(c))
            .child(pinned_top)
            .child(body)
            .into_any_element()
    }
}

#[derive(IntoElement)]
struct PluginManagerPanelElement {
    id_seed: u64,
    state: PluginManagerState,
    actions: PluginManagerActions,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
}

impl RenderOnce for PluginManagerPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);
        let is_zh = state.locale == crate::prefs::Locale::ZhCn;

        let query_lower = state.search_query.trim().to_ascii_lowercase();
        let filtered_catalog: Vec<&PluginCatalogItem> = state
            .catalog
            .iter()
            .filter(|c| {
                if query_lower.is_empty() {
                    return true;
                }
                let (loc_name, loc_desc) = localized_plugin_title_and_desc(
                    &c.summary.id,
                    &c.summary.name,
                    c.summary.description.as_deref(),
                    is_zh,
                );
                c.summary.id.to_ascii_lowercase().contains(&query_lower)
                    || c.summary.name.to_ascii_lowercase().contains(&query_lower)
                    || c.summary
                        .description
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&query_lower)
                    || loc_name.to_lowercase().contains(&query_lower)
                    || loc_desc
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&query_lower)
            })
            .collect();

        let mut header_actions = div().flex().items_center().gap_1p5();
        if let Some(refresh_cb) = actions.on_refresh_catalog.clone() {
            header_actions = header_actions.child(
                UiButton::new(("pm-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.plugins_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("pm-close", id_seed),
                s.common_close,
                move |_, window, cx| close_cb(window, cx),
            ));
        }

        let header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(s.plugins_panel_title),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(5.0))
                            .bg(pal.bg_inset)
                            .text_xs()
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .child(format_count(s.plugins_found_chip, state.catalog.len())),
                    ),
            )
            .child(header_actions);

        let dir_row = state.plugins_dir.clone().map(|dir| {
            let copy_cb = actions.on_copy_dir.clone();
            let dir_copy = dir.clone();
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2p5()
                .py_1()
                .rounded(px(8.0))
                .bg(pal.bg_inset)
                .border_1()
                .border_color(pal.border_subtle)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(dir),
                )
                .child(
                    UiButton::new(("pm-copy-dir", id_seed))
                        .secondary()
                        .compact()
                        .icon(IconName::Copy)
                        .label(s.plugins_copy_dir)
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(dir_copy.clone()));
                            if let Some(ref cb) = copy_cb {
                                cb(dir_copy.clone(), window, cx);
                            }
                        }),
                )
        });

        let errors_banner = if state.errors.is_empty() {
            None
        } else {
            let mut err_col = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .p_2p5()
                .rounded(px(8.0))
                .bg(pal.amber_soft)
                .border_1()
                .border_color(pal.vault_border)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.amber)
                        .child(format_count(s.plugins_diag_heading, state.errors.len())),
                );
            for diag in state.errors.iter().take(4) {
                let who = diag
                    .plugin_id
                    .as_deref()
                    .unwrap_or(diag.manifest_path.as_str());
                err_col = err_col.child(
                    div()
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(format!("· {who}: {}", diag.message)),
                );
            }
            Some(err_col)
        };

        let search_row = actions
            .search_input
            .as_ref()
            .map(|inp| Input::new(inp).small().cleanable(true));

        let notice_banner = state.error_message.as_ref().map(|err| {
            div()
                .w_full()
                .p_2()
                .rounded(px(8.0))
                .bg(pal.red_soft)
                .border_1()
                .border_color(pal.red.opacity(0.4))
                .text_xs()
                .text_color(pal.red)
                .child(err.clone())
        }).or_else(|| {
            state.status_message.as_ref().map(|msg| {
                div()
                    .w_full()
                    .p_2()
                    .rounded(px(8.0))
                    .bg(pal.green_soft)
                    .border_1()
                    .border_color(pal.green.opacity(0.4))
                    .text_xs()
                    .text_color(pal.green)
                    .child(msg.clone())
            })
        });

        let mut catalog_col = div()
            .id(("pm-catalog-scroll", id_seed))
            .w(px(256.0))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_1p5()
            .pr_3()
            .pb_3()
            .border_r_1()
            .border_color(pal.border_subtle)
            .overflow_y_scrollbar();

        if filtered_catalog.is_empty() {
            catalog_col = catalog_col.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.plugins_empty_title))
                        .description(
                            EmptyDescription::new().child(s.plugins_empty_desc),
                        ),
                ),
            );
        } else {
            for (idx, item) in filtered_catalog.iter().enumerate() {
                let selected = state.selected_plugin_id.as_deref() == Some(item.summary.id.as_str());
                let select_cb = actions.on_select_plugin.clone();
                let pid = item.summary.id.clone();
                let (display_name, _) = localized_plugin_title_and_desc(
                    &item.summary.id,
                    &item.summary.name,
                    item.summary.description.as_deref(),
                    is_zh,
                );
                let is_exec = item.summary.runtime.eq_ignore_ascii_case("exec");
                let is_vault_safe = item.summary.tier2_capable && !is_exec;
                let runtime_label = if is_vault_safe {
                    if is_zh { "保险库安全" } else { "Vault Safe" }
                } else if is_exec {
                    if is_zh { "本机进程" } else { "Local Tool" }
                } else if is_zh {
                    "标准沙箱"
                } else {
                    "Sandbox"
                };

                catalog_col = catalog_col.child(
                    div()
                        .id(SharedString::from(format!("pm-item-{id_seed}-{idx}")))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2p5()
                        .rounded(px(R_INSET))
                        .bg(if selected { pal.bg_active } else { pal.bg_card })
                        .border_1()
                        .border_color(if selected {
                            pal.border_focus
                        } else {
                            pal.border
                        })
                        .shadow(shadow_card_rest(&pal))
                        .cursor_pointer()
                        .hover(move |s| {
                            s.bg(if selected {
                                pal.bg_active
                            } else {
                                pal.bg_hover
                            })
                        })
                        .active(|a| a.bg(pal.bg_active))
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = select_cb {
                                cb(pid.clone(), window, cx);
                            }
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text)
                                        .child(display_name),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(pal.text_muted)
                                        .font_features(tnum_features())
                                        .child(format!("v{}", item.summary.version)),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .text_xs()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .font_family(mono_font.clone())
                                        .text_color(pal.text_muted)
                                        .child(item.summary.id.clone()),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .bg(if is_vault_safe {
                                            pal.amber_soft
                                        } else {
                                            pal.bg_inset
                                        })
                                        .text_color(if is_vault_safe {
                                            pal.amber
                                        } else {
                                            pal.text_secondary
                                        })
                                        .child(runtime_label),
                                ),
                        ),
                );
            }
        }

        let detail_scroll_seed = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            id_seed.hash(&mut h);
            state.selected_plugin_id.hash(&mut h);
            h.finish()
        };
        let mut detail_col = div()
            .id(("pm-detail-scroll", detail_scroll_seed))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_3()
            .pl_2()
            .pr_4()
            .pb_3()
            .overflow_y_scrollbar();

        if let Some(item) = state.selected_plugin() {
            let pid = item.summary.id.clone();
            let (_bi_actions, bi_scenarios, _) = builtin_plugin_metadata(&pid, is_zh);
            let bi_guide = builtin_plugin_guide(&pid, is_zh);
            let (display_name, display_desc) = localized_plugin_title_and_desc(
                &item.summary.id,
                &item.summary.name,
                item.summary.description.as_deref(),
                is_zh,
            );
            let is_exec = item.summary.runtime.eq_ignore_ascii_case("exec");
            let is_vault_safe = item.summary.tier2_capable && !is_exec;
            let runtime_badge = if is_vault_safe {
                s.plugins_runtime_vault_safe
            } else if is_exec {
                s.plugins_runtime_local_tool
            } else {
                s.plugins_runtime_standard_sandbox
            };
            let mem_note = item
                .summary
                .memory_limit_bytes
                .map(|b| {
                    if is_zh {
                        format!(" · 内存上限 {}", format_bytes(b as u64))
                    } else {
                        format!(" · Memory cap {}", format_bytes(b as u64))
                    }
                })
                .unwrap_or_default();
            let scopes_line = if item.summary.scopes.is_empty() {
                None
            } else if is_zh {
                Some(format!("权限：{}", item.summary.scopes.join(", ")))
            } else {
                Some(format!("Scopes: {}", item.summary.scopes.join(", ")))
            };
            let reactor_line = state.reactor_stats.get(&pid).map(|st| {
                let err_suffix = st
                    .last_error_message
                    .as_deref()
                    .map(|m| {
                        if is_zh {
                            format!(" · 最近异常：{m}")
                        } else {
                            format!(" · Last error: {m}")
                        }
                    })
                    .unwrap_or_default();
                if is_zh {
                    format!(
                        "后台触发：{} 次（限流 {} 次）{}",
                        st.invocations, st.rate_limited, err_suffix
                    )
                } else {
                    format!(
                        "Background runs: {} ({} rate-limited){}",
                        st.invocations, st.rate_limited, err_suffix
                    )
                }
            });

            detail_col = detail_col.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border)
                    .shadow(shadow_card_rest(&pal))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .child(display_name),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .bg(pal.bg_inset)
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .child(item.summary.id.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .font_features(tnum_features())
                                    .child(format!("v{}", item.summary.version)),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .bg(if is_vault_safe {
                                        pal.amber_soft
                                    } else {
                                        pal.bg_inset
                                    })
                                    .text_xs()
                                    .text_color(if is_vault_safe {
                                        pal.amber
                                    } else {
                                        pal.text_secondary
                                    })
                                    .child(runtime_badge),
                            ),
                    )
                    .when_some(display_desc.clone(), |d, desc| {
                        d.child(div().text_xs().text_color(pal.text_secondary).child(desc))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .child(if is_zh {
                                format!(
                                    "能力槽位：{}{}",
                                    item.summary
                                        .slots
                                        .iter()
                                        .map(|sl| slot_label_for(*sl, true))
                                        .collect::<Vec<_>>()
                                        .join("、"),
                                    mem_note
                                )
                            } else {
                                format!(
                                    "Slots: {}{}",
                                    item.summary
                                        .slots
                                        .iter()
                                        .map(|sl| sl.as_str())
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                    mem_note
                                )
                            }),
                    )
                    .when_some(scopes_line, |d, line| {
                        d.child(div().text_xs().text_color(pal.text_muted).child(line))
                    })
                    .when_some(reactor_line, |d, line| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .font_features(tnum_features())
                                .child(line),
                        )
                    }),
            );

            // Contributed actions (deduplicated, with localized title + hover tooltip description)
            let deduped_actions = deduplicated_plugin_actions(&item.actions);
            if !deduped_actions.is_empty() {
                let mut act_row = div().w_full().flex().flex_wrap().gap_1p5();
                for (a_idx, act) in deduped_actions.iter().enumerate() {
                    let exec_cb = actions.on_execute_action.clone();
                    let act_pid = pid.clone();
                    let slot = act.slot;
                    let act_id = act.action_id.clone();
                    let meta = localized_plugin_action_meta(
                        &pid,
                        slot,
                        &act_id,
                        &act.title,
                        &act.languages,
                        display_desc.as_deref(),
                        is_zh,
                    );
                    act_row = act_row.child(
                        UiButton::new(SharedString::from(format!("pm-act-{id_seed}-{a_idx}")))
                            .secondary()
                            .compact()
                            .label(format!("[{}] {}", meta.slot_label, meta.title))
                            .tooltip(meta.description)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = exec_cb {
                                    cb(act_pid.clone(), slot, act_id.clone(), window, cx);
                                }
                            }),
                    );
                }
                detail_col = detail_col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(if is_zh { "可执行动作" } else { "Actions" }),
                        )
                        .child(act_row),
                );
            }

            if !bi_guide.is_empty() {
                let mut guide_box = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border)
                    .shadow(shadow_card_rest(&pal))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(if is_zh { "使用说明" } else { "Usage Guide" }),
                    );
                for (g_title, g_body) in bi_guide {
                    guide_box = guide_box.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .child(g_title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .child(g_body),
                            ),
                    );
                }
                detail_col = detail_col.child(guide_box);
            }

            // Options & Secrets
            let mut opts_section = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(R_INSET))
                .bg(pal.bg_card)
                .border_1()
                .border_color(pal.border)
                .shadow(shadow_card_rest(&pal))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_secondary)
                        .child(s.plugins_section_options),
                );

            if item.options.is_empty() {
                opts_section = opts_section.child(
                    div()
                        .text_xs()
                        .text_color(pal.text_muted)
                        .child(s.plugins_options_empty),
                );
            } else {
                for (o_idx, opt) in item.options.iter().enumerate() {
                    let key = opt.key.clone();
                    let (opt_label, opt_desc, _) = localized_plugin_option_meta(&pid, opt, is_zh);
                    let req_suffix = if opt.required {
                        if is_zh { " · 必填" } else { " · Required" }
                    } else if is_zh {
                        " · 选填"
                    } else {
                        " · Optional"
                    };
                    let current_val = state
                        .draft_values
                        .get(&key)
                        .or_else(|| item.effective_values.get(&key))
                        .or(opt.default_value.as_ref());

                    let row = match opt.kind {
                        PluginOptionKind::Boolean => {
                            let checked = current_val.and_then(|v| v.as_bool()).unwrap_or(false);
                            let toggle_cb = actions.on_toggle_bool_option.clone();
                            let t_pid = pid.clone();
                            let t_key = key.clone();
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text)
                                                .child(opt_label),
                                        )
                                        .when_some(opt_desc, |d, desc| {
                                            d.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(pal.text_muted)
                                                    .child(desc),
                                            )
                                        }),
                                )
                                .child(
                                    div().flex_shrink_0().child(
                                        Switch::new(SharedString::from(format!(
                                            "pm-opt-bool-{id_seed}-{o_idx}"
                                        )))
                                        .small()
                                        .checked(checked)
                                        .on_change(move |val, window, cx| {
                                            if let Some(ref cb) = toggle_cb {
                                                cb(t_pid.clone(), t_key.clone(), *val, window, cx);
                                            }
                                        }),
                                    ),
                                )
                        }
                        PluginOptionKind::Secret => {
                            let is_configured = item.configured_secrets.iter().any(|k| k == &key);
                            let unset_cb = actions.on_unset_secret.clone();
                            let u_pid = pid.clone();
                            let u_key = key.clone();
                            let sec_input = actions.secret_inputs.get(&key).cloned();

                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text)
                                                .child(if is_zh {
                                                    format!("{opt_label}{req_suffix} (密钥)")
                                                } else {
                                                    format!("{opt_label}{req_suffix} (Secret)")
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(if is_configured {
                                                            pal.green
                                                        } else {
                                                            pal.text_muted
                                                        })
                                                        .child(if is_configured {
                                                            s.plugins_secret_configured
                                                        } else {
                                                            s.plugins_secret_unset
                                                        }),
                                                )
                                                .when_else(
                                                    is_configured,
                                                    |d| {
                                                        d.child(
                                                            UiButton::new(SharedString::from(
                                                                format!(
                                                                    "pm-unset-{id_seed}-{o_idx}"
                                                                ),
                                                            ))
                                                            .danger_ghost()
                                                            .compact()
                                                            .label(s.plugins_clear_secret)
                                                            .on_click(move |_, window, cx| {
                                                                if let Some(ref cb) = unset_cb {
                                                                    cb(
                                                                        u_pid.clone(),
                                                                        u_key.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                }
                                                            }),
                                                        )
                                                    },
                                                    |d| d,
                                                ),
                                        ),
                                )
                                .when_some(sec_input.as_ref(), |d, inp| {
                                    d.child(Input::new(inp).small().cleanable(true))
                                })
                                .when_some(opt_desc, |d, desc| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.text_muted)
                                            .child(desc),
                                    )
                                })
                        }
                        PluginOptionKind::String | PluginOptionKind::Number => {
                            let opt_input = actions.option_inputs.get(&key).cloned();
                            let display_val = current_val
                                .map(|v| match v {
                                    serde_json::Value::String(s) => s.clone(),
                                    serde_json::Value::Null => String::new(),
                                    other => other.to_string(),
                                })
                                .unwrap_or_default();
                            let has_val = !display_val.trim().is_empty();

                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text)
                                                .child(format!("{opt_label}{req_suffix}")),
                                        )
                                        .when(has_val, |d| {
                                            d.child(
                                                div()
                                                    .font_family(mono_font.clone())
                                                    .text_xs()
                                                    .text_color(pal.text_muted)
                                                    .font_features(tnum_features())
                                                    .child(if is_zh {
                                                        format!("当前: {display_val}")
                                                    } else {
                                                        format!("Current: {display_val}")
                                                    }),
                                            )
                                        }),
                                )
                                .when_some(opt_input.as_ref(), |d, inp| {
                                    d.child(Input::new(inp).small().cleanable(true))
                                })
                                .when_some(opt_desc, |d, desc| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.text_muted)
                                            .child(desc),
                                    )
                                })
                        }
                    };
                    opts_section = opts_section.child(row);
                }

                if let Some(save_cb) = actions.on_save_options.clone() {
                    let s_pid = pid.clone();
                    let draft_vals = state.draft_values.clone();
                    let draft_secs = state.draft_secrets.clone();
                    let unset_keys = state.unset_keys.clone();
                    let opt_inputs = actions.option_inputs.clone();
                    let sec_inputs = actions.secret_inputs.clone();
                    let opt_specs = item.options.clone();
                    let saving = state.saving_options;

                    opts_section = opts_section.child(
                        div().w_full().flex().justify_end().child(
                            UiButton::new(("pm-save-opts", id_seed))
                                .primary()
                                .medium()
                                .loading(saving)
                                .label(if saving {
                                    if is_zh { "保存中..." } else { "Saving..." }
                                } else {
                                    s.plugins_save_options
                                })
                                .on_click(move |_, window, cx| {
                                    let mut vals = draft_vals.clone();
                                    let mut next_unset = unset_keys.clone();
                                    for spec in &opt_specs {
                                        if let Some(inp) = opt_inputs.get(&spec.key) {
                                            let raw = inp.read(cx).value().to_string();
                                            let trimmed = raw.trim();
                                            match spec.kind {
                                                PluginOptionKind::String => {
                                                    vals.insert(
                                                        spec.key.clone(),
                                                        serde_json::Value::String(
                                                            trimmed.to_string(),
                                                        ),
                                                    );
                                                }
                                                PluginOptionKind::Number => {
                                                    if trimmed.is_empty() {
                                                        vals.remove(&spec.key);
                                                        if !next_unset.contains(&spec.key) {
                                                            next_unset.push(spec.key.clone());
                                                        }
                                                    } else {
                                                        next_unset.retain(|k| k != &spec.key);
                                                        let parsed = trimmed
                                                            .parse::<i64>()
                                                            .map(serde_json::Value::from)
                                                            .or_else(|_| {
                                                                trimmed
                                                                    .parse::<f64>()
                                                                    .ok()
                                                                    .and_then(serde_json::Number::from_f64)
                                                                    .map(serde_json::Value::Number)
                                                                    .ok_or(())
                                                            })
                                                            .unwrap_or_else(|_| {
                                                                serde_json::Value::String(raw)
                                                            });
                                                        vals.insert(spec.key.clone(), parsed);
                                                    }
                                                }
                                                _ => {}
                                            }
                                        }
                                    }
                                    let mut secs = draft_secs.clone();
                                    for (k, inp) in &sec_inputs {
                                        let raw = inp.read(cx).value().to_string();
                                        if !raw.is_empty() {
                                            secs.insert(k.clone(), raw);
                                        }
                                    }
                                    save_cb(
                                        s_pid.clone(),
                                        vals,
                                        secs,
                                        next_unset,
                                        window,
                                        cx,
                                    );
                                }),
                        ),
                    );
                }
            }
            detail_col = detail_col.child(opts_section);

            // 3-step scenario 试玩
            if !item.scenarios.is_empty() {
                let active_step = state
                    .active_scenario_step
                    .min(item.scenarios.len().saturating_sub(1));
                let mut scen_box = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border)
                    .shadow(shadow_card_rest(&pal))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(s.plugins_demo_title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .font_features(tnum_features())
                                    .child(if is_zh {
                                        format!("步骤 {} / {}", active_step + 1, item.scenarios.len())
                                    } else {
                                        format!("Step {} / {}", active_step + 1, item.scenarios.len())
                                    }),
                            ),
                    );

                let scen_list: &[PluginScenarioStep] = if !bi_scenarios.is_empty() {
                    &bi_scenarios
                } else {
                    &item.scenarios
                };
                for (s_idx, step) in scen_list.iter().enumerate() {
                    let is_current = s_idx == active_step;
                    let step_cb = actions.on_scenario_step.clone();
                    let s_pid = pid.clone();
                    let step_clone = step.clone();

                    scen_box = scen_box.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .p_2p5()
                            .rounded(px(8.0))
                            .bg(if is_current { pal.bg_inset } else { pal.bg_elev })
                            .border_1()
                            .border_color(if is_current {
                                pal.border_focus
                            } else {
                                pal.border_subtle
                            })
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text)
                                            .child(step.title.clone()),
                                    )
                                    .child(
                                        UiButton::new(SharedString::from(format!(
                                            "pm-scen-{id_seed}-{s_idx}"
                                        )))
                                        .tone(if is_current {
                                            ActionTone::Primary
                                        } else {
                                            ActionTone::Secondary
                                        })
                                        .compact()
                                        .label(match s_idx {
                                            0 => s.plugins_demo_step_load,
                                            1 => s.plugins_demo_step_run,
                                            _ => s.plugins_demo_step_exec,
                                        })
                                        .on_click(move |_, window, cx| {
                                            if let Some(ref cb) = step_cb {
                                                cb(
                                                    s_pid.clone(),
                                                    s_idx,
                                                    step_clone.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .child(step.description.clone()),
                            )
                            .when_else(
                                is_current,
                                |d| {
                                    d.child(
                                        div()
                                            .w_full()
                                            .p_2()
                                            .rounded(px(6.0))
                                            .bg(pal.bg_card)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .font_family(mono_font.clone())
                                            .text_xs()
                                            .text_color(pal.text_secondary)
                                            .child(step.sample_content.clone()),
                                    )
                                },
                                |d| d,
                            ),
                    );
                }

                if let Some(ref preview_res) = state.scenario_preview_result {
                    scen_box = scen_box.child(render_declarative_plugin_result(
                        id_seed + 99,
                        &pid,
                        preview_res,
                        self.mermaid_cache,
                        self.security_audit,
                        state.locale,
                    ));
                }

                detail_col = detail_col.child(scen_box);
            }
        } else {
            detail_col = detail_col.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.plugins_select_title))
                        .description(
                            EmptyDescription::new().child(s.plugins_select_desc),
                        ),
                ),
            );
        }

        div()
            .debug_selector(|| "plugin-manager-panel".to_string())
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .p_4()
            .gap_3()
            .child(header)
            .when_some(dir_row, |d, r| d.child(r))
            .when_some(errors_banner, |d, e| d.child(e))
            .when_some(search_row, |d, s| d.child(s))
            .when_some(notice_banner, |d, n| d.child(n))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .gap_2p5()
                    .child(catalog_col)
                    .child(detail_col),
            )
            .into_any_element()
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

fn short_id(id: &str) -> &str {
    if id.len() > 10 { &id[..10] } else { id }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn decode_safe_clip_thumbnail_accepts_png_and_rejects_svg() {
        let png_url = format!("data:image/png;base64,{}", B64.encode(TINY_PNG));
        let (_img, w, h) = decode_safe_clip_thumbnail(&png_url).expect("PNG thumbnail decodes");
        assert_eq!((w, h), (1, 1));

        let svg_url = format!(
            "data:image/svg+xml;base64,{}",
            B64.encode(b"<svg xmlns='http://www.w3.org/2000/svg'/>")
        );
        assert!(decode_safe_clip_thumbnail(&svg_url).is_none());
    }

    #[test]
    fn plugin_manager_state_populates_3_step_scenarios_and_scrubs_secrets() {
        let mut mgr = PluginManagerState::default();
        mgr.apply_discovery_report(&PluginDiscoveryReportDto {
            plugins: vec![PluginSummaryDto {
                id: "calc".to_string(),
                name: "Calculator".to_string(),
                version: "0.1.0".to_string(),
                description: Some("Math".to_string()),
                runtime: "wasm".to_string(),
                tier2_capable: true,
                slots: vec![PluginSlot::Inspector, PluginSlot::Command],
                memory_limit_bytes: Some(16 * 1024 * 1024),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(mgr.selected_plugin_id.as_deref(), Some("calc"));
        assert_eq!(mgr.selected_plugin().unwrap().scenarios.len(), 3);

        mgr.draft_secrets
            .insert("api_token".to_string(), "sk-secret-canary".to_string());
        mgr.clear_draft_secrets();
        assert!(mgr.draft_secrets.is_empty());
    }

    struct PanelsHarness {
        cache: MermaidTextureCache,
        audit: MarkdownSecurityAudit,
    }

    impl gpui_kit::Render for PanelsHarness {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            let png_url = format!("data:image/png;base64,{}", B64.encode(TINY_PNG));
            let mut clip = ClipboardDrawerState::default();
            clip.apply_page(
                ClipListResponse {
                    items: vec![
                        ClipItemDto {
                            clip_id: "c1".into(),
                            clip_kid: "k1".into(),
                            device_id: "d1".into(),
                            kind: "text".into(),
                            mime: "text/plain".into(),
                            source_mode: "manual".into(),
                            created_at_ms: 1,
                            expires_at_ms: 999999,
                            text_preview: Some("hello clipboard".into()),
                            has_blob: false,
                            blob_bytes: None,
                            blob_sha256: None,
                            width: None,
                            height: None,
                            thumb_mime: None,
                            thumb_data_url: None,
                            cached_locally: true,
                        },
                        ClipItemDto {
                            clip_id: "c2".into(),
                            clip_kid: "k1".into(),
                            device_id: "d1".into(),
                            kind: "image".into(),
                            mime: "image/png".into(),
                            source_mode: "watch".into(),
                            created_at_ms: 2,
                            expires_at_ms: 999999,
                            text_preview: None,
                            has_blob: true,
                            blob_bytes: Some(68),
                            blob_sha256: None,
                            width: Some(1),
                            height: Some(1),
                            thumb_mime: Some("image/png".into()),
                            thumb_data_url: Some(png_url),
                            cached_locally: true,
                        },
                    ],
                    has_more: true,
                    total_count: 2,
                    cloud_quota: Some(CloudClipQuotaDto {
                        used_bytes: 850,
                        limit_bytes: 1000,
                        item_count: 2,
                        item_limit: 100,
                    }),
                    has_undo: true,
                    watch_enabled: true,
                    ..Default::default()
                },
                false,
            );
            clip.lightbox_clip_id = Some("c2".into());
            clip.cleanup_open = true;
            clip.cleanup_preview_text = Some("将删除 1 条，预计释放 68 B".into());
            clip.cleanup_error = Some("sample cleanup error".into());

            let mut hist = HistoryPanelState {
                block_id: Some("b1".into()),
                entries: vec![HistoryEntryDto {
                    op_id: "op-1".into(),
                    op_type: "patch".into(),
                    hlc: "1".into(),
                    device_id: "dev1".into(),
                    actor: "human".into(),
                    content_available: true,
                    has_content: true,
                    is_locked: false,
                    shredded: false,
                    key_id: None,
                    created_at_ms: 1000,
                }],
                ..Default::default()
            };
            hist.load_comparison(
                "op-1".into(),
                "line one\nold value".into(),
                "line one\nnew value\nline three".into(),
            );

            let trash = TrashPanelState {
                items: vec![TrashItemDto {
                    id: "t1".into(),
                    buffer_id: "buf1".into(),
                    buffer_name: "Inbox".into(),
                    is_locked: false,
                    preview: Some("deleted note".into()),
                    deleted_at_ms: 100,
                    deleted_by_device: "dev1".into(),
                    actor: "human".into(),
                    shred_not_before_ms: None,
                    shred_state: "pending_confirm".into(),
                }],
                pending_confirm: Some(PendingTrashConfirmation {
                    action: "confirm_pending".into(),
                    confirm_nonce: "nonce-1".into(),
                    key_count: 1,
                    target_block_ids: vec!["t1".into()],
                }),
                pending_confirm_count: 1,
                next_shred_ms: None,
                ..Default::default()
            };

            let mut devices = SpaceDevicePanelState::default();
            devices.unclaimed_fresh = true;
            devices.active_onboard_tab = SpaceOnboardTab::Recover;

            let mut mgr = PluginManagerState::default();
            mgr.apply_discovery_report(&PluginDiscoveryReportDto {
                plugins: vec![PluginSummaryDto {
                    id: "calc".into(),
                    name: "Calculator".into(),
                    version: "0.1.0".into(),
                    description: Some("Math".into()),
                    runtime: "wasm".into(),
                    tier2_capable: true,
                    slots: vec![PluginSlot::Inspector, PluginSlot::Command],
                    memory_limit_bytes: Some(16 * 1024 * 1024),
                    ..Default::default()
                }],
                ..Default::default()
            });

            div()
                .size_full()
                .flex()
                .children([
                    render_clipboard_panel(1, &clip, ClipboardPanelActions::default()),
                    render_history_panel(2, &hist, HistoryPanelActions::default()),
                    render_trash_panel(3, &trash, TrashPanelActions::default()),
                    render_devices_panel(4, &devices, DevicesPanelActions::default()),
                    render_plugin_manager_panel(
                        5,
                        &mgr,
                        PluginManagerActions::default(),
                        self.cache.clone(),
                        self.audit.clone(),
                    ),
                ])
        }
    }

    #[gpui_kit::test]
    fn interactive_workbench_panels_render_cleanly_in_light_and_dark_themes(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::base::Root;
        use gpui_kit::component::theme::{Theme, ThemeMode};
        use gpui_kit::test::TestWindowExt;
        use gpui_kit::{AppContext, size};

        cx.update(gpui_kit::init);
        let handle = cx.open_window(size(px(1800.), px(900.)), |window, cx| {
            let view = cx.new(|_| PanelsHarness {
                cache: MermaidTextureCache::new(),
                audit: MarkdownSecurityAudit::new(),
            });
            Root::new(view, window, cx)
        });
        cx.update_window(handle.into(), |_, window, cx| {
            Theme::change(ThemeMode::Light, Some(window), cx);
            window.render_frame(cx);
            Theme::change(ThemeMode::Dark, Some(window), cx);
            window.render_frame(cx);

            let _trash_dlg = build_trash_confirm_alert_dialog(
                PendingTrashConfirmation {
                    action: "confirm_pending".into(),
                    confirm_nonce: "n1".into(),
                    key_count: 2,
                    target_block_ids: vec!["b1".into()],
                },
                crate::prefs::Locale::En,
                TrashPanelActions::default(),
                cx,
            );
            let _dev_dlg = build_device_confirm_alert_dialog(
                PendingDeviceConfirmation {
                    action: "revoke".into(),
                    confirm_nonce: "n2".into(),
                    summary: serde_json::json!({"device_id": "d1"}),
                },
                crate::prefs::Locale::En,
                DevicesPanelActions::default(),
                cx,
            );
        })
        .unwrap();
    }

    #[test]
    fn decode_safe_clip_image_bytes_and_full_cache_lru_bounds() {
        let mut png_bytes = Vec::new();
        let img_buf = RgbaImage::from_pixel(4, 2, image::Rgba([0x12, 0x34, 0x56, 0xff]));
        let mut cursor = std::io::Cursor::new(&mut png_bytes);
        img_buf
            .write_to(&mut cursor, image::ImageFormat::Png)
            .expect("encode test png");

        let (render_img, w, h) =
            decode_safe_clip_image_bytes("image/png; charset=binary", &png_bytes)
                .expect("valid png bytes must decode");
        assert_eq!((w, h), (4, 2));

        assert!(decode_safe_clip_image_bytes("image/svg+xml", b"<svg/>").is_none());
        assert!(decode_safe_clip_image_bytes("image/png", b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_none());

        let cache = ClipFullImageCache::default();
        for i in 0..(MAX_FULL_CLIP_IMAGES_CACHED + 2) {
            cache.insert(format!("clip-{i}"), render_img.clone(), w, h);
        }
        assert!(cache.get("clip-0").is_none(), "oldest full image must evict");
        assert!(cache.get("clip-1").is_none(), "second oldest full image must evict");
        assert!(cache.get("clip-2").is_some(), "recent full image must remain cached");
    }

    #[test]
    fn clip_cleanup_rule_builds_expected_prune_requests() {
        for scope in [ClipDeleteScope::Local, ClipDeleteScope::Cloud, ClipDeleteScope::All] {
            for dry_run in [true, false] {
                let r30 = ClipCleanupRule::OlderThan30Days
                    .build_prune_request(scope, dry_run)
                    .expect("30d rule builds prune request");
                assert_eq!(r30.scope, Some(scope));
                assert_eq!(r30.before_days, Some(30));
                assert_eq!(r30.keep_latest, None);
                assert_eq!(r30.kind, None);
                assert_eq!(r30.dry_run, dry_run);

                let r7 = ClipCleanupRule::OlderThan7Days
                    .build_prune_request(scope, dry_run)
                    .expect("7d rule builds prune request");
                assert_eq!(r7.scope, Some(scope));
                assert_eq!(r7.before_days, Some(7));
                assert_eq!(r7.dry_run, dry_run);

                let r200 = ClipCleanupRule::KeepLatest200
                    .build_prune_request(scope, dry_run)
                    .expect("keep200 rule builds prune request");
                assert_eq!(r200.scope, Some(scope));
                assert_eq!(r200.keep_latest, Some(200));
                assert_eq!(r200.before_days, None);
                assert_eq!(r200.dry_run, dry_run);

                let rimg = ClipCleanupRule::ImagesOnly
                    .build_prune_request(scope, dry_run)
                    .expect("images rule builds prune request");
                assert_eq!(rimg.scope, Some(scope));
                assert_eq!(rimg.kind.as_deref(), Some("image"));
                assert_eq!(rimg.dry_run, dry_run);

                assert!(
                    ClipCleanupRule::All
                        .build_prune_request(scope, dry_run)
                        .is_none(),
                    "All rule uses DELETE /v1/local/clip rather than prune"
                );
            }
        }
    }

    #[gpui_kit::test]
    fn piclist_option_metadata_guide_and_panel_localize_cleanly(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::base::Root;
        use gpui_kit::component::input::InputState;
        use gpui_kit::test::TestWindowExt;
        use gpui_kit::{AppContext, size};

        fn contains_cjk(s: &str) -> bool {
            s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
        }

        let summary = PluginSummaryDto {
            id: "piclist".into(),
            name: "PicList Image Auto-Uploader".into(),
            version: "0.1.0".into(),
            description: Some("Markdown-only PicList HTTP image uploader".into()),
            runtime: "exec".into(),
            slots: vec![PluginSlot::Transform, PluginSlot::Command, PluginSlot::Inspector],
            options: vec![
                mynote_core::plugin::PluginOptionDef {
                    key: "endpoint".into(),
                    kind: mynote_core::plugin::PluginOptionKind::String,
                    label: Some("PicList Upload Endpoint".into()),
                    description: Some("PicList HTTP Server upload URL".into()),
                    required: false,
                    default: Some(serde_json::json!("http://192.168.31.254:36677/upload")),
                },
                mynote_core::plugin::PluginOptionDef {
                    key: "picbed".into(),
                    kind: mynote_core::plugin::PluginOptionKind::String,
                    label: Some("Target PicBed Type".into()),
                    description: Some("Optional PicList picbed type override".into()),
                    required: false,
                    default: Some(serde_json::json!("")),
                },
                mynote_core::plugin::PluginOptionDef {
                    key: "auto_upload_paste".into(),
                    kind: mynote_core::plugin::PluginOptionKind::Boolean,
                    label: Some("Auto-Upload Pasted & Dropped Images".into()),
                    description: Some("Automatically upload pasted raster images".into()),
                    required: false,
                    default: Some(serde_json::json!(true)),
                },
                mynote_core::plugin::PluginOptionDef {
                    key: "server_key".into(),
                    kind: mynote_core::plugin::PluginOptionKind::Secret,
                    label: Some("PicList Server Key".into()),
                    description: Some("Optional server auth key".into()),
                    required: false,
                    default: None,
                },
            ],
            ..Default::default()
        };
        let item = PluginCatalogItem::from(summary.clone());

        for opt in &item.options {
            let (zh_lbl, zh_desc, zh_ph) = localized_plugin_option_meta("piclist", opt, true);
            assert!(
                !zh_lbl.contains("Auto-Upload") && !zh_lbl.contains("Target PicBed"),
                "zh label must not leak raw English: {zh_lbl}"
            );
            let zh_d = zh_desc.expect("piclist options always provide helper description");
            assert!(
                !zh_d.contains("Optional PicList") && !zh_d.contains("Comma-separated"),
                "zh description must not leak raw English: {zh_d}"
            );
            assert!(!zh_ph.is_empty());

            let (en_lbl, en_desc, en_ph) = localized_plugin_option_meta("piclist", opt, false);
            assert!(!contains_cjk(&en_lbl));
            assert!(!contains_cjk(en_desc.as_deref().unwrap_or("")));
            assert!(!contains_cjk(&en_ph));
        }

        let zh_guide = builtin_plugin_guide("piclist", true);
        let en_guide = builtin_plugin_guide("piclist", false);
        assert_eq!(zh_guide.len(), 3);
        assert_eq!(en_guide.len(), 3);
        for (title, body) in &en_guide {
            assert!(!contains_cjk(title) && !contains_cjk(body));
        }

        struct PiclistPanelHarness {
            mgr: PluginManagerState,
            acts: PluginManagerActions,
            cache: MermaidTextureCache,
            audit: MarkdownSecurityAudit,
        }

        impl gpui_kit::Render for PiclistPanelHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut gpui_kit::Context<Self>,
            ) -> impl IntoElement {
                render_plugin_manager_panel(
                    99,
                    &self.mgr,
                    self.acts.clone(),
                    self.cache.clone(),
                    self.audit.clone(),
                )
            }
        }

        cx.update(gpui_kit::init);
        let handle = cx.open_window(size(px(1100.0), px(820.0)), |window, cx| {
            let mut mgr = PluginManagerState::default();
            mgr.locale = crate::prefs::Locale::ZhCn;
            mgr.apply_discovery_report(&PluginDiscoveryReportDto {
                plugins: vec![summary.clone()],
                ..Default::default()
            });
            let mut option_inputs = BTreeMap::new();
            option_inputs.insert(
                "endpoint".to_string(),
                cx.new(|cx| InputState::new(window, cx)),
            );
            option_inputs.insert(
                "picbed".to_string(),
                cx.new(|cx| InputState::new(window, cx)),
            );
            let mut secret_inputs = BTreeMap::new();
            secret_inputs.insert(
                "server_key".to_string(),
                cx.new(|cx| InputState::new(window, cx).masked(true)),
            );
            let view = cx.new(|_| PiclistPanelHarness {
                mgr,
                acts: PluginManagerActions {
                    option_inputs,
                    secret_inputs,
                    ..Default::default()
                },
                cache: MermaidTextureCache::new(),
                audit: MarkdownSecurityAudit::new(),
            });
            Root::new(view, window, cx)
        });
        cx.update_window(handle.into(), |root, window, cx| {
            window.render_frame(cx);
            let harness = root.downcast::<Root>().unwrap().read(cx).view().clone().downcast::<PiclistPanelHarness>().unwrap();
            harness.update(cx, |h, _| {
                h.mgr.locale = crate::prefs::Locale::En;
            });
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[test]
    fn all_14_plugins_have_complete_chinese_titles_actions_and_options() {
        let plugin_ids = [
            "agent-board",
            "ahub-routines",
            "bi-translate",
            "calc",
            "clip-inbox",
            "dead-drop",
            "dev-toolkit",
            "html-capsule",
            "json-inspect",
            "micro-handoff",
            "oplog-timeline",
            "piclist",
            "query-runner",
            "quick-excerpt",
        ];

        for pid in plugin_ids {
            let (zh_title, zh_desc) = localized_plugin_title_and_desc(
                pid,
                "Fallback English Name",
                Some("Fallback English Description"),
                true,
            );
            assert!(
                zh_title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) || pid == "piclist",
                "plugin `{pid}` Chinese title missing CJK: {zh_title}"
            );
            assert!(
                zh_desc
                    .as_deref()
                    .unwrap_or("")
                    .chars()
                    .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "plugin `{pid}` Chinese description missing CJK"
            );

            let (_, _, bi_opts) = builtin_plugin_metadata(pid, true);
            assert!(
                !bi_opts.is_empty(),
                "plugin `{pid}` should define localized built-in option metadata"
            );
            for opt in &bi_opts {
                let (zh_lbl, zh_d, _) = localized_plugin_option_meta(pid, opt, true);
                assert!(
                    zh_lbl.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
                        || opt.key == "api_key",
                    "plugin `{pid}` option `{}` Chinese label missing CJK: {zh_lbl}",
                    opt.key
                );
                assert!(
                    zh_d.as_deref()
                        .unwrap_or("")
                        .chars()
                        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                    "plugin `{pid}` option `{}` Chinese desc missing CJK",
                    opt.key
                );
            }
        }

        // Verify ahub-routines actions also localize cleanly in Chinese.
        for (slot, act_id) in [
            (PluginSlot::Command, "new-routine"),
            (PluginSlot::Command, "toggle-routine"),
            (PluginSlot::Inspector, "inspect-routines-table"),
            (PluginSlot::Inspector, "inspect-routine-kv"),
        ] {
            let meta = localized_plugin_action_meta(
                "ahub-routines",
                slot,
                act_id,
                "Fallback",
                &["markdown".to_string()],
                None,
                true,
            );
            assert!(
                meta.title
                    .chars()
                    .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "ahub-routines action `{act_id}` title missing CJK: {}",
                meta.title
            );
        }
    }
}
