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
    AnyElement, App, ClipboardItem, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderImage, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, img, px,
    transparent_black,
};
use image::{Frame, RgbaImage};
use mynote_core::plugin::{PluginResult, PluginSlot};
use zeroize::{Zeroize, Zeroizing};

use crate::i18n::{format_count, format_placeholders, t};
use crate::markdown::MarkdownSecurityAudit;
use crate::mermaid::{MermaidTextureCache, rasterize_svg_to_render_image};
use crate::plugin_view::{render_declarative_plugin_result, render_inline_word_diff_lines};
use crate::protocol::{
    ClipDeleteScope, ClipItemDto, ClipListResponse, ClipPruneRequest, ClipWatchConfigDto, CloudClipQuotaDto,
    DeviceActionPrepareResponse, DeviceInfoDto, HistoryEntryDto, PluginDiagnosticDto,
    PluginDiscoveryReportDto, ReactorPluginStatsDto, SpaceQuotaDto, TrashActionPrepareResponse, TrashItemDto,
    UpgradePrepareResponse, UpgradeStatusResponse,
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
        if is_zh {
            "刚刚".to_string()
        } else {
            "just now".to_string()
        }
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
        "auto" | "watch" => {
            if is_zh {
                "自动"
            } else {
                "Auto"
            }
        }
        "manual" | "push" => {
            if is_zh {
                "手动"
            } else {
                "Manual"
            }
        }
        "ephemeral" | "handoff" => {
            if is_zh {
                "瞬时直推"
            } else {
                "Ephemeral"
            }
        }
        _ => {
            if is_zh {
                "同步"
            } else {
                "Synced"
            }
        }
    }
}

pub use crate::plugin_catalog::*;

mod clipboard;
mod devices;
mod devices_upgrade;
mod history;
mod plugins;
mod trash;

pub use devices_upgrade::desktop_fallback_upgrade_command;

pub use clipboard::*;
pub use devices::*;
pub use history::*;
pub use plugins::*;
pub use trash::*;

#[derive(Default)]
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
        ActiveDrawer::History => Some(render_history_panel(200, history, HistoryPanelActions::default())),
        ActiveDrawer::Trash => Some(render_trash_panel(300, trash, TrashPanelActions::default())),
        ActiveDrawer::DevicesAndSpace => {
            Some(render_devices_panel(400, devices, DevicesPanelActions::default()))
        }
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

pub fn render_trash_panel(id_seed: u64, state: &TrashPanelState, actions: TrashPanelActions) -> AnyElement {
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

/// Build an imperative `AlertDialog` confirming an explicit verified out-of-process upgrade.
pub fn build_upgrade_confirm_alert_dialog(
    prep: UpgradePrepareResponse,
    locale: crate::prefs::Locale,
    actions: DevicesPanelActions,
    cx: &mut App,
) -> AlertDialog {
    let s = t(locale);
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    let commit_cb = actions.on_commit_upgrade.clone();
    let cancel_cb = actions.on_cancel_upgrade_confirm.clone();
    let verify_label = if prep.verification_mode == "ed25519_sha256" {
        s.sync_upgrade_verify_ed25519
    } else {
        s.sync_upgrade_verify_sha256
    };
    let description = if is_zh {
        format!(
            "将从 v{} 升级至 v{}（目录：{}，校验：{}）。\n\
             确认后会先保存未落盘草稿并自动锁定保险库，随后启动独立进程完成校验安装并重启后台服务与桌面端。",
            prep.current_version, prep.target_version, prep.bin_dir, verify_label
        )
    } else {
        format!(
            "Upgrade from v{} to v{} (dir: {}, verification: {}).\n\
             Confirming flushes drafts, locks the Vault, launches a detached verified installer, and restarts daemon and desktop.",
            prep.current_version, prep.target_version, prep.bin_dir, verify_label
        )
    };
    let payload = prep;
    AlertDialog::new(cx)
        .confirm()
        .centered()
        .title(s.sync_upgrade_confirm_title)
        .description(description)
        .ok_text(s.sync_upgrade_confirm_ok)
        .ok_variant(ButtonVariant::Primary)
        .cancel_text(s.common_cancel)
        .on_ok(move |_, window, cx| {
            if let Some(ref cb) = commit_cb {
                cb(payload.clone(), window, cx);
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
mod tests;
