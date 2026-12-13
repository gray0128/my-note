//! Full-workbench Stage D drawer & modal state models and GPUI renderers:
//! - Physically isolated Clipboard drawer (pagination, search, strict bitmap MIME whitelist,
//!   push, apply, undo, promote, watch toggles)
//! - Single-block History timeline with inline word-level diff & Tier 1 / Tier 2 revert
//! - Trash restore & two-phase `prepare` -> `confirm_nonce` -> `commit` shred confirmation
//! - Space & Devices management (`prepare` -> `confirm_nonce` -> `commit`, invite create,
//!   pairing claim, 24-word recovery with `Zeroizing`)

use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div, px, rgb};
use zeroize::{Zeroize, Zeroizing};

use crate::protocol::{
    ClipItemDto, ClipListResponse, ClipWatchConfigDto, DeviceActionPrepareResponse,
    HistoryEntryDto, TrashActionPrepareResponse, TrashItemDto,
};
use crate::vault_biometric::{BiometricAvailability, BiometricPassKeyRecord};
use crate::word_diff::{DiffKind, InlineWordDiff, compute_inline_word_diff};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveDrawer {
    None,
    Clipboard,
    History,
    Trash,
    DevicesAndSpace,
}

#[derive(Clone, Debug, Default)]
pub struct ClipboardDrawerState {
    pub items: Vec<ClipItemDto>,
    pub has_more: bool,
    pub total_count: usize,
    pub filter_kind: Option<String>,
    pub search_query: String,
    pub has_undo: bool,
    pub watch: ClipWatchConfigDto,
    pub rejected_svg_count: u64,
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
            self.items = safe_items;
        }
        self.has_more = page.has_more;
        self.total_count = page.total_count;
        self.has_undo = page.has_undo;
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

#[derive(Clone, Debug, Default)]
pub struct HistoryPanelState {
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

#[derive(Clone, Debug)]
pub struct PendingTrashConfirmation {
    pub action: String,
    pub confirm_nonce: String,
    pub key_count: usize,
    pub target_block_ids: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TrashPanelState {
    pub items: Vec<TrashItemDto>,
    pub pending_confirm: Option<PendingTrashConfirmation>,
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

#[derive(Clone, Debug)]
pub struct PendingDeviceConfirmation {
    pub action: String,
    pub confirm_nonce: String,
    pub summary: serde_json::Value,
}

#[derive(Clone, Debug, Default)]
pub struct SpaceDevicePanelState {
    pub devices_json: Option<serde_json::Value>,
    pub unclaimed_fresh: bool,
    pub space_id: Option<String>,
    pub space_locator: Option<String>,
    pub pending_confirm: Option<PendingDeviceConfirmation>,
    pub transient_recovery_words: Option<Zeroizing<String>>,
}

impl SpaceDevicePanelState {
    pub fn set_prepared(&mut self, action: String, resp: DeviceActionPrepareResponse) {
        self.pending_confirm = Some(PendingDeviceConfirmation {
            action,
            confirm_nonce: resp.confirm_nonce,
            summary: resp.summary,
        });
    }

    pub fn clear_sensitive(&mut self) {
        if let Some(mut words) = self.transient_recovery_words.take() {
            words.zeroize();
        }
    }
}

impl Drop for SpaceDevicePanelState {
    fn drop(&mut self) {
        self.clear_sensitive();
    }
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

/// Render the active Stage D side drawer in GPUI.
pub fn render_active_drawer(
    active: ActiveDrawer,
    clipboard: &ClipboardDrawerState,
    history: &HistoryPanelState,
    trash: &TrashPanelState,
    devices: &SpaceDevicePanelState,
) -> Option<AnyElement> {
    match active {
        ActiveDrawer::None => None,
        ActiveDrawer::Clipboard => Some(render_clipboard_drawer(clipboard)),
        ActiveDrawer::History => Some(render_history_drawer(history)),
        ActiveDrawer::Trash => Some(render_trash_drawer(trash)),
        ActiveDrawer::DevicesAndSpace => Some(render_devices_drawer(devices)),
    }
}

fn render_clipboard_drawer(state: &ClipboardDrawerState) -> AnyElement {
    div()
        .w(px(340.0))
        .h_full()
        .flex()
        .flex_col()
        .bg(rgb(0xf8fafc))
        .border_l_1()
        .border_color(rgb(0xe2e8f0))
        .p_3()
        .gap_2()
        .child(
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(rgb(0x0f172a))
                .child(format!(
                    "剪贴板抽屉（{} 项 · 监听:{}）",
                    state.total_count,
                    if state.watch.watch_enabled && !state.watch.watch_paused {
                        "开"
                    } else {
                        "关"
                    }
                )),
        )
        .children(state.items.iter().take(20).map(|item| {
            let preview = item
                .text_preview
                .as_deref()
                .unwrap_or(if item.kind == "image" { "[位图]" } else { "" });
            div()
                .p_2()
                .rounded(px(6.0))
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xe2e8f0))
                .text_xs()
                .text_color(rgb(0x334155))
                .child(format!("[{}] {}", item.mime, preview))
        }))
        .into_any_element()
}

fn render_history_drawer(state: &HistoryPanelState) -> AnyElement {
    let mut panel = div()
        .w(px(380.0))
        .h_full()
        .flex()
        .flex_col()
        .bg(rgb(0xf8fafc))
        .border_l_1()
        .border_color(rgb(0xe2e8f0))
        .p_3()
        .gap_2()
        .child(
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(rgb(0x0f172a))
                .child(format!(
                    "块历史时间线（{} 条）",
                    state.entries.len()
                )),
        );

    if let Some(diff) = &state.word_diff {
        panel = panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .p_2()
                .rounded(px(6.0))
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xcbd5e1))
                .text_xs()
                .children(diff.segments.iter().map(|seg| match seg.kind {
                    DiffKind::Equal => div()
                        .text_color(rgb(0x334155))
                        .child(seg.text.clone()),
                    DiffKind::Removed => div()
                        .bg(rgb(0xfee2e2))
                        .text_color(rgb(0x991b1b))
                        .child(format!("-{}", seg.text)),
                    DiffKind::Added => div()
                        .bg(rgb(0xdcfce7))
                        .text_color(rgb(0x166534))
                        .child(format!("+{}", seg.text)),
                })),
        );
    }

    panel.into_any_element()
}

fn render_trash_drawer(state: &TrashPanelState) -> AnyElement {
    let mut panel = div()
        .w(px(340.0))
        .h_full()
        .flex()
        .flex_col()
        .bg(rgb(0xf8fafc))
        .border_l_1()
        .border_color(rgb(0xe2e8f0))
        .p_3()
        .gap_2()
        .child(
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(rgb(0x0f172a))
                .child(format!("回收站与碎纸确认（{} 项）", state.items.len())),
        );

    if let Some(confirm) = &state.pending_confirm {
        panel = panel.child(
            div()
                .p_2()
                .rounded(px(6.0))
                .bg(rgb(0xfef3c7))
                .border_1()
                .border_color(rgb(0xf59e0b))
                .text_xs()
                .text_color(rgb(0x92400e))
                .child(format!(
                    "待确认操作 {}（影响 {} 个密钥，nonce 已绑定当前会话）",
                    confirm.action, confirm.key_count
                )),
        );
    }

    panel
        .children(state.items.iter().take(20).map(|item| {
            div()
                .p_2()
                .rounded(px(6.0))
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xe2e8f0))
                .text_xs()
                .text_color(rgb(0x334155))
                .child(format!("{} · {}", item.id, item.shred_state))
        }))
        .into_any_element()
}

fn render_devices_drawer(state: &SpaceDevicePanelState) -> AnyElement {
    let mut panel = div()
        .w(px(340.0))
        .h_full()
        .flex()
        .flex_col()
        .bg(rgb(0xf8fafc))
        .border_l_1()
        .border_color(rgb(0xe2e8f0))
        .p_3()
        .gap_2()
        .child(
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(rgb(0x0f172a))
                .child("设备与空间管理"),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(0x475569))
                .child(if state.unclaimed_fresh {
                    "当前空间未认领：支持邀请码建空间、配对码认领或 24 词离线恢复".to_string()
                } else {
                    format!(
                        "空间 ID: {}",
                        state.space_id.as_deref().unwrap_or("本地未绑定")
                    )
                }),
        );

    if let Some(confirm) = &state.pending_confirm {
        panel = panel.child(
            div()
                .p_2()
                .rounded(px(6.0))
                .bg(rgb(0xfef3c7))
                .border_1()
                .border_color(rgb(0xf59e0b))
                .text_xs()
                .text_color(rgb(0x92400e))
                .child(format!("待确认设备操作：{}", confirm.action)),
        );
    }

    panel.into_any_element()
}
