//! Full live GPUI scratchpad & workbench bound to local `mynote` Daemon over IPC + SEC-05 HTTP/WS,
//! hosting the shared `mynote-core` VaultSession and dedicated-thread zero-import `wasmi` Tier 2 plugins.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::base::{Align, POPUP_PRIORITY, Positioner};
use gpui_kit::component::input::{GutterStyle, Input, InputEvent, InputState, Position};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Placement, Sizable as _, TitleBar, VirtualListScrollHandle,
    WindowExt as _, v_virtual_list, window_border,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext, Bounds, ClipboardEntry, ClipboardItem, Context, Entity,
    EntityInputHandler, ExternalPaths, FocusHandle, FontWeight, ImageFormat, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Render,
    ScrollStrategy, SharedString, Size, StatefulInteractiveElement, Styled, Subscription, Window,
    canvas, deferred, div, linear_color_stop, linear_gradient, point, px, relative, size,
    transparent_black,
};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::format::format_snippet;
use mynote_core::plugin::{PluginResult, PluginSlot};
use zeroize::{Zeroize, Zeroizing};

use crate::actions::{
    AddSelectionToDefaultBuffer, CopyFocusedBlock, CycleViewMode, DismissTopOverlay,
    FindNextMatch, FindPrevMatch, FocusNextBlock, FocusPrevBlock, FormatFocusedBlock,
    MoveBlockDown, MoveBlockUp, NewBlockBelow, NewBuffer, NextBuffer, OpenDevicesDialog,
    OpenHistorySheet, OpenLanguagePicker, OpenPluginsDialog, OpenTrashSheet, PrevBuffer, SaveNow,
    SelectAllOrBuffer, SetBlockModePreview, SetBlockModeSource, SetBlockModeSplit,
    SwitchPaletteQuartz, SwitchPaletteWarm, SwitchThemeDark, SwitchThemeLight, SwitchThemeSystem,
    ToggleBlockSplitMode, ToggleBufferSwitcher,
    ToggleClipboardDrawer, ToggleCommandPalette, ToggleFindBar, ToggleLocale, ToggleQuickCapture,
    ToggleReaderMode, ToggleShortcutsDialog, ToggleSidebar, ToggleVaultDialog, ToggleVimMode,
    TriggerSyncNow, format_shortcut,
};
use crate::buffer_match::detect_secret_pattern_fast;
use crate::corpus::{BlockId, BlockRecord, BlockViewMode};
use crate::daemon_bridge::{BgBridge, BgCommand, BgEvent};
use crate::editor_pool::{DEFAULT_EDITOR_LRU_CAPACITY, EditorPool, is_code_language};
use crate::i18n::{format_count, format_placeholders, t};
use crate::markdown::{
    MarkdownSecurityAudit, build_safe_markdown_view_themed_localized,
    build_safe_markdown_view_with_piclist,
};
use crate::mermaid::MermaidTextureCache;
use crate::platform_shell::{
    DesktopPlatformPolicy, GlobalHotkeyBinding, GlobalHotkeyError, GlobalHotkeySlot,
    LifecycleDecision, RecordKeyOutcome, ShellCommand, apply_os_global_hotkey,
    record_hotkey_from_keystroke,
};
use crate::plugin_view::{
    PluginActionCallbacks, render_declarative_plugin_result_interactive, render_inline_word_diff_lines,
};
use crate::prefs::{DesktopPrefs, Locale, ThemePalette, ThemePreference};
use crate::protocol::{
    BlockDto, BlockedTier2OpDto, DeviceActionCommitRequest, DeviceActionPrepareRequest,
    PatchBufferRequest, PatchClipWatchRequest, PutPluginOptionsRequest, ResolveBlockRequest,
    RevertBlockRequest, SpaceClaimRequest, SpaceCreateRequest, SpaceRecoverRequest,
    Tier2RekeyPayload, TrashActionCommitRequest, TrashActionPrepareRequest, UnlockBlockRequest,
};
use crate::sync_engine::{BlockSyncEntry, ConflictState, ExitGuard, SyncEngine};
use crate::theme::{EditorialPalette, apply_desktop_theme, tnum_features};
use crate::tier2_plugin_host::Tier2PluginOutcome;
use crate::ui::{
    ActionTone, R_CARD, R_POPOVER, UiButton, shadow_card_focus, shadow_card_hover,
    shadow_card_rest, shadow_control, shadow_control_active, shadow_control_hover,
    shadow_primary_cta, shadow_primary_cta_active, shadow_primary_cta_hover, shadow_vault_card,
    ui_close_button, ui_keycap, ui_menu_item, ui_modal_surface, ui_popover_surface,
    ui_segmented_item, ui_segmented_track, ui_status_dot,
};
use crate::vault_biometric::{BiometricAvailability, BiometricBackend, default_biometric_backend};
use crate::vault_runtime::{AtomicLockOutcome, VaultRuntime, extract_existing_key_material};
use crate::vim::{VimCommand, VimMode, VimState};
use crate::word_diff::compute_inline_word_diff;
use crate::workbench_overlays::{
    ActiveModal, AppearancePopoverActions, BufferSwitcherActions, BufferSwitcherState,
    COMMAND_TOOLTIP_SHOW_DELAY, CommandPaletteAction, CommandPaletteActions, CommandPaletteState,
    FindBarActions, FindBarState, OnboardingActions, QuickCaptureActions, QuickCaptureHit,
    QuickCaptureState, SUPPORTED_LANGUAGES, VaultDialogActions, VaultDialogTab,
    build_command_description_tooltip, build_command_palette_entries, render_appearance_popover,
    render_buffer_name_modal, render_buffer_switcher_modal, render_command_palette_modal,
    render_confirm_delete_buffer_modal, render_find_bar, render_fresh_onboarding_view,
    render_language_picker_modal, render_floating_hud_pill, render_quick_capture_floating_card,
    render_quick_capture_modal,
    render_shortcuts_modal, render_upgrade_gate_banner, render_vault_dialog,
};
use crate::workbench_panels::{
    ActiveDrawer, ClipboardDrawerState, ClipboardPanelActions, DevicesPanelActions,
    HistoryPanelActions, HistoryPanelState, PluginManagerActions, PluginManagerState,
    SpaceDevicePanelState, TrashPanelActions, TrashPanelState, build_block_plugin_menu_groups,
    build_device_confirm_alert_dialog, build_trash_confirm_alert_dialog,
    filter_block_plugin_menu_groups, format_bytes, render_clipboard_panel, render_devices_panel,
    render_history_panel, render_plugin_manager_panel, render_trash_panel,
};

const VAULT_IDLE_AUTOLOCK_SECS: u64 = 300;
const ALERT_BANNER_AUTO_DISMISS_SECS: u64 = 5;
const DEBOUNCE_NORMAL_MS: u64 = 300;
const DEBOUNCE_PASTE_MS: u64 = 50;
const DEBOUNCE_LARGE_MS: u64 = 3500;
const LARGE_BLOCK_BYTES: usize = 65_536;

/// Exact block body insets in physical/CSS pixels (independent of `rem_size = 14px`).
/// Matches focused `d-ed-host` + `gpui-component` `Editor`'s internal `Size::Medium`
/// paddings (`left = 6px`, `right = 10px`, `top/bottom = 8px`) so focusing/blurring
/// prose blocks produces 0.0px horizontal and vertical shift.
const BLOCK_BODY_PX: f32 = 16.0;
const BLOCK_BODY_PY: f32 = 8.0;
/// Small buffer on focused editor body height so fractional-DPI border rounding
/// (e.g. Hyprland 1.25x/1.5x) never triggers a spurious internal scrollbar.
const FOCUSED_EDITOR_BOTTOM_HEADROOM: f32 = 2.0;

fn measure_focused_editor_body_height(ed: &gpui_kit::component::input::EditorState) -> f32 {
    let rows = ed.display_map().display_row_count();
    let Some(line_height) = ed.line_height() else {
        return 0.0;
    };
    let lh = f32::from(line_height);
    if rows == 0 || !lh.is_finite() || lh <= 0.0 {
        return 0.0;
    }
    (rows as f32) * lh + 2.0 * BLOCK_BODY_PY + FOCUSED_EDITOR_BOTTOM_HEADROOM
}
/// Outer vertical chrome around `row_inner`'s padding-box:
/// outer wrapper `py(4.0)` = 8.0px + `row_inner` `border_1()` = 2.0px.
const CARD_OUTER_CHROME_Y: f32 = 10.0;
/// Sanity ceiling for measured card heights (well above any 65,536-char preview).
const MAX_MEASURED_CARD_HEIGHT: f32 = 200_000.0;
/// Focused block header bar horizontal padding: paired with `Button::xsmall()`'s
/// `px_1()` (`3.5px` at `rem_size = 14px`), the language label sits at exact `16.0px`.
const BLOCK_HEADER_PX: f32 = 12.5;
const EDITOR_HOST_PROSE_PL: f32 = 10.0;
const EDITOR_HOST_CODE_PL: f32 = 6.0;
const EDITOR_HOST_PR: f32 = 6.0;

#[cfg(test)]
thread_local! {
    static TEST_CARD_BOUNDS: std::cell::RefCell<HashMap<String, Bounds<Pixels>>> =
        std::cell::RefCell::new(HashMap::new());
    static TEST_BODY_CONTENT_BOUNDS: std::cell::RefCell<HashMap<String, Bounds<Pixels>>> =
        std::cell::RefCell::new(HashMap::new());
    static TEST_FLOW_BOUNDS: std::cell::RefCell<HashMap<String, Bounds<Pixels>>> =
        std::cell::RefCell::new(HashMap::new());
}

#[cfg(test)]
fn attach_test_content_probe(
    el: gpui_kit::Stateful<gpui_kit::Div>,
    key: &str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let key = key.to_string();
    el.child(
        canvas(
            move |bounds, _, _| {
                TEST_BODY_CONTENT_BOUNDS.with(|m| {
                    m.borrow_mut().insert(key.clone(), bounds);
                });
            },
            |_, _, _, _| {},
        )
        .w_full()
        .h(px(0.0)),
    )
}

#[cfg(not(test))]
#[inline]
fn attach_test_content_probe(
    el: gpui_kit::Stateful<gpui_kit::Div>,
    _key: &str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    el
}

#[cfg(test)]
fn attach_test_card_probe(
    el: gpui_kit::Stateful<gpui_kit::Div>,
    key: &str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let key = key.to_string();
    el.child(
        canvas(
            move |bounds, _, _| {
                TEST_CARD_BOUNDS.with(|m| {
                    m.borrow_mut().insert(key.clone(), bounds);
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    )
}

#[cfg(not(test))]
#[inline]
fn attach_test_card_probe(
    el: gpui_kit::Stateful<gpui_kit::Div>,
    _key: &str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    el
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CardLayoutKey {
    draft_rev: u64,
    draft_len: usize,
    lang_hash: u64,
    view_mode_tag: u8,
    is_focused: bool,
    show_header_bar: bool,
    has_status_strip: bool,
    is_sealed_locked: bool,
    conflict_fp: u64,
    plugin_fp: u64,
    layout_width_px: u32,
    rem_size_x10: u32,
    is_dark: bool,
}

#[derive(Clone, Copy, Debug)]
struct MeasuredCardHeight {
    key: CardLayoutKey,
    height_px: f32,
}

#[derive(Default)]
struct LiveCardMeasure {
    conflict_h: f32,
    plugin_h: f32,
    preview_body_h: f32,
}

fn fnv1a_lower(s: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in s.trim().bytes() {
        hash ^= u64::from(b.to_ascii_lowercase());
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn conflict_fingerprint(conflict: &Option<ConflictState>) -> u64 {
    match conflict {
        None => 0,
        Some(ConflictState::SingleLeafStale { remote_content, .. }) => {
            1u64.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (remote_content.len() as u64)
        }
        Some(ConflictState::MultiLeafFork { versions, .. }) => {
            2u64.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (versions.len() as u64)
        }
        Some(ConflictState::RemoteDeleted) => 3u64.wrapping_mul(0x9e37_79b9_7f4a_7c15),
    }
}

fn queue_measured_card_height(
    block_id: &str,
    key: CardLayoutKey,
    allocated_h: f32,
    measured_h: f32,
    pending: &Rc<std::cell::RefCell<HashMap<String, MeasuredCardHeight>>>,
    notify_queued: &Rc<std::cell::Cell<bool>>,
    weak_self: &gpui_kit::WeakEntity<DaemonWorkbenchView>,
    window: &mut Window,
) {
    if !measured_h.is_finite() || measured_h <= 0.0 {
        return;
    }
    let next_h = measured_h.ceil().min(MAX_MEASURED_CARD_HEIGHT);
    if (next_h - allocated_h).abs() < 1.0 {
        return;
    }
    pending.borrow_mut().insert(
        block_id.to_string(),
        MeasuredCardHeight {
            key,
            height_px: next_h,
        },
    );
    if !notify_queued.replace(true) {
        let weak = weak_self.clone();
        let queued_flag = notify_queued.clone();
        window.on_next_frame(move |_, cx| {
            queued_flag.set(false);
            let _ = weak.update(cx, |this, cx| {
                this.flush_pending_measured_heights(cx);
            });
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AlertBannerSeverity {
    Warn,
    Error,
}

#[derive(Clone, Debug)]
struct AlertBannerState {
    code: String,
    message: SharedString,
    severity: AlertBannerSeverity,
    shown_at: Instant,
    auto_dismiss_after: Option<Duration>,
}

impl AlertBannerState {
    fn from_effect(
        code: String,
        raw_message: String,
        details: Option<serde_json::Value>,
        locale: Locale,
    ) -> Option<Self> {
        if matches!(
            code.as_str(),
            "CLIENT_UPGRADE_REQUIRED" | "SHRED_PENDING_CONFIRM"
        ) {
            return None;
        }
        let s = t(locale);
        let severity = if matches!(
            code.as_str(),
            "DEVICE_REVOKED" | "KEY_MISSING" | "AUTH_REQUIRED"
        ) {
            AlertBannerSeverity::Error
        } else {
            AlertBannerSeverity::Warn
        };
        let auto_dismiss_after = match severity {
            AlertBannerSeverity::Warn => Some(Duration::from_secs(ALERT_BANNER_AUTO_DISMISS_SECS)),
            AlertBannerSeverity::Error => None,
        };
        let formatted = match code.as_str() {
            "CLIP_SECRET_BLOCKED" => {
                let pattern = details
                    .as_ref()
                    .and_then(|d| {
                        d.get("pattern")
                            .or_else(|| d.get("reason"))
                            .and_then(|v| v.as_str())
                    })
                    .filter(|p| !p.trim().is_empty())
                    .map(ToString::to_string)
                    .or_else(|| (!raw_message.trim().is_empty()).then_some(raw_message.clone()))
                    .unwrap_or_else(|| {
                        if locale == Locale::ZhCn {
                            "敏感凭据".to_string()
                        } else {
                            "secret".to_string()
                        }
                    });
                format_placeholders(s.alert_clip_secret_blocked, &[("details", &pattern)])
            }
            "KEY_MISSING" => s.alert_key_missing.to_string(),
            "AUTH_REQUIRED" => s.alert_auth_required.to_string(),
            "DEVICE_REVOKED" => s.devices_revoked_body.to_string(),
            "CLIENT_UPGRADE_REQUIRED" => s.sync_upgrade_required.to_string(),
            "CLOCK_SKEW" => {
                let skew = details
                    .as_ref()
                    .and_then(|d| d.get("clock_skew_ms").and_then(|v| v.as_i64()))
                    .map(|ms| {
                        if ms.abs() >= 1000 {
                            format!("{:+}s", ms / 1000)
                        } else {
                            format!("{ms:+}ms")
                        }
                    })
                    .unwrap_or_else(|| {
                        if !raw_message.trim().is_empty() {
                            raw_message.clone()
                        } else {
                            "skew".to_string()
                        }
                    });
                format_placeholders(s.alert_clock_skew, &[("details", &skew)])
            }
            "RECOVERY_DRILL_DUE" => s.alert_recovery_drill_due.to_string(),
            "NEEDS_VAULT_REKEY" => s.alert_needs_vault_rekey.to_string(),
            _ => {
                let detail_msg = details
                    .as_ref()
                    .and_then(|d| d.get("message").and_then(|v| v.as_str()))
                    .filter(|m| !m.trim().is_empty())
                    .map(ToString::to_string);
                let body = if !raw_message.trim().is_empty() {
                    raw_message
                } else if let Some(m) = detail_msg {
                    m
                } else {
                    s.common_alert_title.to_string()
                };
                format!("[{code}] {body}")
            }
        };
        Some(Self {
            code,
            message: SharedString::from(formatted),
            severity,
            shown_at: Instant::now(),
            auto_dismiss_after,
        })
    }

    fn is_expired(&self) -> bool {
        self.auto_dismiss_after
            .is_some_and(|ttl| self.shown_at.elapsed() >= ttl)
    }
}

/// Live Stage B/C/D GPUI workbench connected to an isolated/local `mynote` Daemon over IPC + SEC-05 HTTP/WS,
/// hosting the shared `mynote-core` VaultSession and dedicated-thread zero-import `wasmi` Tier 2 plugins.
#[derive(Clone, Debug)]
struct PendingPluginInvoke {
    block_id: String,
    plugin_id: String,
    slot: PluginSlot,
    action_id: String,
}

    // Native GPUI workbench view backed by local `mynote` daemon.
pub struct DaemonWorkbenchView {
    data_dir: PathBuf,
    bridge: BgBridge,
    sync: SyncEngine,
    vault: VaultRuntime,
    connected_port: Option<u16>,
    offline_guidance: Option<SharedString>,
    alert_banner: Option<AlertBannerState>,
    status_note: SharedString,
    search_hits: Vec<String>,
    active_drawer: ActiveDrawer,
    clipboard_drawer: ClipboardDrawerState,
    history_panel: HistoryPanelState,
    trash_panel: TrashPanelState,
    devices_panel: SpaceDevicePanelState,
    platform_policy: DesktopPlatformPolicy,
    id_map: HashMap<String, BlockId>,
    reverse_id_map: HashMap<BlockId, String>,
    next_local_id: u64,
    view_modes: HashMap<String, BlockViewMode>,
    focused_block_id: Option<String>,
    overflow_menu_block_id: Option<String>,
    overflow_menu_open_scroll_y: Option<Pixels>,
    overflow_plugins_submenu_open: bool,
    overflow_plugin_filter_query: String,
    overflow_menu_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    overflow_plugins_trigger_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    overflow_plugins_submenu_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    sidebar_menu_buffer_id: Option<String>,
    new_block_menu_open: bool,
    new_block_anchor_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    pending_new_tier2_after_unlock: Option<Option<String>>,
    overflow_anchor_bounds: Rc<std::cell::RefCell<HashMap<String, Bounds<Pixels>>>>,
    sidebar_anchor_bounds: Rc<std::cell::RefCell<HashMap<String, Bounds<Pixels>>>>,
    pending_scroll_reset_buffer_id: Option<String>,
    pending_focus_block_id: Option<String>,
    pending_scroll_caret_into_view: bool,
    stream_canvas_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    pending_offline_since: Option<Instant>,
    pending_offline_notified: bool,
    editor_pool: EditorPool,
    scroll_handle: VirtualListScrollHandle,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    last_viewport_width: f32,
    last_rem_size_x10: u32,
    measured_card_heights: Rc<std::cell::RefCell<HashMap<String, MeasuredCardHeight>>>,
    pending_measured_updates: Rc<std::cell::RefCell<HashMap<String, MeasuredCardHeight>>>,
    measured_height_notify_queued: Rc<std::cell::Cell<bool>>,
    plugin_output_revs: HashMap<String, u64>,
    next_plugin_output_rev: u64,
    autostart_daemon: bool,
    fresh_onboarding: bool,

    // Stage 2 + Stage 3B visual, keyboard, modal, debounce & bug-fix state:
    prefs: DesktopPrefs,
    sidebar_open: bool,
    active_modal: ActiveModal,
    vault_dialog_tab: VaultDialogTab,
    command_palette: CommandPaletteState,
    quick_capture: QuickCaptureState,
    reader_block_id: Option<String>,
    reader_anchor_idx: usize,
    reader_plugin_output: Option<(String, PluginResult)>,
    pending_jump_after_buffer_load: Option<String>,
    recording_hotkey_slot: Option<GlobalHotkeySlot>,
    shell_cmd_tx: Option<tokio::sync::mpsc::UnboundedSender<ShellCommand>>,
    buffer_switcher: BufferSwitcherState,
    find_bar: FindBarState,
    plugin_manager: PluginManagerState,
    blocked_ops: Vec<BlockedTier2OpDto>,
    vim: VimState,
    focus_handle: FocusHandle,
    last_activity_at: Instant,
    pending_debounces: HashMap<String, Instant>,
    last_draft_lens: HashMap<String, usize>,
    pending_resolve_plaintexts: HashMap<String, Zeroizing<String>>,
    tier1_plugin_outputs: HashMap<String, (String, PluginResult)>,
    pending_plugin_invoke: Option<PendingPluginInvoke>,
    secret_nudge_block_id: Option<String>,
    dismissed_secret_blocks: HashSet<String>,
    goal_column: Option<usize>,

    // Shared modal/panel InputState entities (all scrubbed on Vault lock):
    cmd_palette_input: Entity<InputState>,
    quick_capture_input: Entity<InputState>,
    default_buffer_pref_input: Entity<InputState>,
    buffer_switcher_input: Entity<InputState>,
    buffer_name_input: Entity<InputState>,
    find_input: Entity<InputState>,
    replace_input: Entity<InputState>,
    clip_search_input: Entity<InputState>,
    vault_new_pass_input: Entity<InputState>,
    vault_confirm_pass_input: Entity<InputState>,
    vault_recovery_input: Entity<InputState>,
    device_invite_input: Entity<InputState>,
    device_name_input: Entity<InputState>,
    device_pairing_input: Entity<InputState>,
    device_locator_input: Entity<InputState>,
    device_recovery_input: Entity<InputState>,
    plugin_search_input: Entity<InputState>,
    overflow_plugin_filter_input: Entity<InputState>,
    plugin_option_inputs: BTreeMap<String, Entity<InputState>>,
    plugin_secret_inputs: BTreeMap<String, Entity<InputState>>,
    _aux_subs: Vec<Subscription>,
    _poll_task: gpui_kit::Task<()>,
}

impl DaemonWorkbenchView {
    pub fn new(data_dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_inner(data_dir, default_biometric_backend(), false, window, cx)
    }

    pub fn new_desktop(
        data_dir: PathBuf,
        autostart_daemon: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_inner(
            data_dir,
            default_biometric_backend(),
            autostart_daemon,
            window,
            cx,
        )
    }

    pub fn new_with_biometric_backend(
        data_dir: PathBuf,
        biometric_backend: Arc<dyn BiometricBackend>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_inner(data_dir, biometric_backend, false, window, cx)
    }

    fn new_inner(
        data_dir: PathBuf,
        biometric_backend: Arc<dyn BiometricBackend>,
        autostart_daemon: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prefs = DesktopPrefs::load();
        let s = t(prefs.locale);

        let vault_passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(s.vault_pass_placeholder)
        });
        let vault_passphrase_sub = cx.subscribe_in(
            &vault_passphrase_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let pass = Zeroizing::new(input.read(cx).value().to_string());
                    if pass.is_empty() {
                        return;
                    }
                    if !this.vault.has_vault_header() {
                        if let Err(err) = this.initialize_vault_header(&pass, cx) {
                            this.bridge.vault_panel.error_message = Some(err.message().to_string());
                        } else {
                            this.clear_vault_passphrase_input(window, cx);
                            this.close_vault_panel(window, cx);
                        }
                        cx.notify();
                    } else if this.vault.is_locked() {
                        let enable_bio = this.bridge.vault_panel.enroll_on_passphrase_unlock;
                        let _ = this.unlock_vault_with_passphrase_and_biometric(
                            &pass,
                            enable_bio,
                            window,
                            cx,
                        );
                    } else if this.bridge.vault_panel.availability.available
                        && !this.bridge.vault_panel.enrolled
                    {
                        let _ = this.enroll_biometric_with_passphrase(&pass, window, cx);
                    }
                }
            },
        );

        let cmd_palette_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.cmd_filter_placeholder));
        let quick_capture_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.quick_capture_placeholder));
        let initial_default_buf = prefs.effective_default_buffer();
        let default_buffer_pref_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder(s.prefs_default_buffer_placeholder);
            st.set_value(initial_default_buf, window, cx);
            st
        });
        let buffer_switcher_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.sidebar_filter_placeholder));
        let buffer_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.sidebar_new_placeholder));
        let find_input = cx.new(|cx| InputState::new(window, cx).placeholder(s.find_placeholder));
        let replace_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.find_replace_placeholder));
        let clip_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.clip_search_placeholder));
        let vault_new_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(s.vault_new_pass_label)
        });
        let vault_confirm_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(s.vault_confirm_pass_label)
        });
        let vault_recovery_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.vault_words_placeholder));
        let device_invite_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.onboard_invite_placeholder));
        let device_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.devices_name_placeholder));
        let device_pairing_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.onboard_pair_placeholder));
        let device_locator_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.onboard_locator_placeholder));
        let device_recovery_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.onboard_words_placeholder));
        let plugin_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(s.plugins_filter_placeholder)
        });
        let overflow_plugin_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(s.block_plugins_filter_placeholder)
        });

        let mut aux_subs = Vec::new();
        aux_subs.push(cx.subscribe_in(
            &cmd_palette_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                this.note_activity();
                match event {
                    InputEvent::Change => {
                        this.command_palette.query = input.read(cx).value().to_string();
                        this.command_palette.selected_index = 0;
                        this.command_palette.clamp_selection();
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let sel = this.command_palette.selected_index;
                        let action = this
                            .command_palette
                            .filtered_entries()
                            .get(sel)
                            .filter(|(_, e)| e.disabled_reason.is_none())
                            .map(|(_, e)| e.action.clone());
                        if let Some(act) = action {
                            this.execute_command_palette_action(act, window, cx);
                        }
                    }
                    _ => {}
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &buffer_switcher_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                this.note_activity();
                match event {
                    InputEvent::Change => {
                        this.buffer_switcher.query = input.read(cx).value().to_string();
                        this.buffer_switcher.selected_index = 0;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let sel = this.buffer_switcher.selected_index;
                        let ranked_id = this
                            .buffer_switcher
                            .rank_buffers(this.sync.buffers())
                            .get(sel)
                            .map(|(_, b)| b.id.clone());
                        if let Some(bid) = ranked_id {
                            this.active_modal = ActiveModal::None;
                            this.switch_buffer(bid, cx);
                        } else {
                            let q = this.buffer_switcher.query.trim().to_string();
                            if !q.is_empty() {
                                this.active_modal = ActiveModal::None;
                                this.bridge.send(BgCommand::CreateBuffer { name: q });
                            }
                        }
                        let _ = window;
                        cx.notify();
                    }
                    _ => {}
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &buffer_name_input,
            window,
            |this, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_buffer_name_modal(window, cx);
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &find_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                this.note_activity();
                match event {
                    InputEvent::Change => {
                        this.find_bar.query = input.read(cx).value().to_string();
                        this.recompute_find_matches();
                        cx.notify();
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        this.jump_find_match(!shift, window, cx);
                    }
                    _ => {}
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &replace_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.find_bar.replace_text = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &clip_search_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let q = input.read(cx).value().to_string();
                    this.clipboard_drawer.search_query = q.clone();
                    this.bridge.send(BgCommand::LoadClipboard {
                        before_id: None,
                        kind: this.clipboard_drawer.filter_kind.clone(),
                        query: (!q.trim().is_empty()).then_some(q),
                        append: false,
                    });
                    cx.notify();
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &plugin_search_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.plugin_manager.search_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &overflow_plugin_filter_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.overflow_plugin_filter_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &quick_capture_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                this.note_activity();
                match event {
                    InputEvent::Change => {
                        let q = input.read(cx).value().to_string();
                        this.on_quick_capture_query_changed(q, cx);
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        this.submit_quick_capture(*shift, window, cx);
                    }
                    _ => {}
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &default_buffer_pref_input,
            window,
            |this, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_default_buffer_pref(window, cx);
                }
            },
        ));

        let weak_for_hotkey = cx.entity().downgrade();
        aux_subs.push(cx.intercept_keystrokes(move |event, window, app| {
            let ks = event.keystroke.clone();
            let consumed = weak_for_hotkey
                .update(app, |this, cx| {
                    if this.active_modal == ActiveModal::AppearancePopover
                        && this.recording_hotkey_slot.is_some()
                    {
                        this.handle_hotkey_recorder_keystroke(&ks, window, cx);
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if consumed {
                app.stop_propagation();
            }
        }));

        let bridge = BgBridge::spawn_with_biometric(
            data_dir.clone(),
            biometric_backend,
            vault_passphrase_input,
            vault_passphrase_sub,
        );
        bridge.set_locale(prefs.locale);
        let sync = SyncEngine::new();
        bridge.send(BgCommand::ConnectAndBootstrap {
            conn_gen: sync.generation(),
            try_autostart: autostart_daemon,
        });
        bridge.send(BgCommand::BiometricProbe);
        bridge.send(BgCommand::LoadPluginCatalog);

        let poll_task = cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let keep_going = cx.update(|window, app| {
                    weak.update(app, |this, cx| {
                        this.drain_bg_events(window, cx);
                    })
                    .is_ok()
                });
                if !keep_going.unwrap_or(false) {
                    break;
                }
            }
        });

        let sidebar_open = !prefs.sidebar_collapsed;
        let vim = VimState::new(prefs.vim_enabled);
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let init_locale = prefs.locale;
        let mut devices_panel = SpaceDevicePanelState::default();
        devices_panel.locale = init_locale;
        let mut plugin_manager = PluginManagerState::default();
        plugin_manager.locale = init_locale;

        Self {
            data_dir,
            bridge,
            sync,
            vault: VaultRuntime::new(),
            connected_port: None,
            offline_guidance: None,
            alert_banner: None,
            status_note: SharedString::new_static(""),
            search_hits: Vec::new(),
            active_drawer: ActiveDrawer::None,
            clipboard_drawer: ClipboardDrawerState {
                locale: init_locale,
                ..Default::default()
            },
            history_panel: HistoryPanelState {
                locale: init_locale,
                ..Default::default()
            },
            trash_panel: TrashPanelState {
                locale: init_locale,
                ..Default::default()
            },
            devices_panel,
            platform_policy: DesktopPlatformPolicy::detect_current(),
            id_map: HashMap::new(),
            reverse_id_map: HashMap::new(),
            next_local_id: 1,
            view_modes: HashMap::new(),
            focused_block_id: None,
            overflow_menu_block_id: None,
            overflow_menu_open_scroll_y: None,
            overflow_plugins_submenu_open: false,
            overflow_plugin_filter_query: String::new(),
            overflow_menu_bounds: Rc::new(std::cell::RefCell::new(None)),
            overflow_plugins_trigger_bounds: Rc::new(std::cell::RefCell::new(None)),
            overflow_plugins_submenu_bounds: Rc::new(std::cell::RefCell::new(None)),
            sidebar_menu_buffer_id: None,
            new_block_menu_open: false,
            new_block_anchor_bounds: Rc::new(std::cell::RefCell::new(None)),
            pending_new_tier2_after_unlock: None,
            overflow_anchor_bounds: Rc::new(std::cell::RefCell::new(HashMap::new())),
            sidebar_anchor_bounds: Rc::new(std::cell::RefCell::new(HashMap::new())),
            pending_scroll_reset_buffer_id: None,
            pending_focus_block_id: None,
            pending_scroll_caret_into_view: false,
            stream_canvas_bounds: Rc::new(std::cell::RefCell::new(None)),
            pending_offline_since: None,
            pending_offline_notified: false,
            editor_pool: EditorPool::new(DEFAULT_EDITOR_LRU_CAPACITY),
            scroll_handle: VirtualListScrollHandle::new(),
            mermaid_cache: MermaidTextureCache::new(),
            security_audit: MarkdownSecurityAudit::new(),
            last_viewport_width: 1180.0,
            last_rem_size_x10: 140,
            measured_card_heights: Rc::new(std::cell::RefCell::new(HashMap::new())),
            pending_measured_updates: Rc::new(std::cell::RefCell::new(HashMap::new())),
            measured_height_notify_queued: Rc::new(std::cell::Cell::new(false)),
            plugin_output_revs: HashMap::new(),
            next_plugin_output_rev: 1,
            autostart_daemon,
            fresh_onboarding: false,
            prefs,
            sidebar_open,
            active_modal: ActiveModal::None,
            vault_dialog_tab: VaultDialogTab::UnlockOrStatus,
            command_palette: CommandPaletteState::default(),
            quick_capture: QuickCaptureState::default(),
            reader_block_id: None,
            reader_anchor_idx: 0,
            reader_plugin_output: None,
            pending_jump_after_buffer_load: None,
            recording_hotkey_slot: None,
            shell_cmd_tx: None,
            buffer_switcher: BufferSwitcherState::default(),
            find_bar: FindBarState::default(),
            plugin_manager,
            blocked_ops: Vec::new(),
            vim,
            focus_handle,
            last_activity_at: Instant::now(),
            pending_debounces: HashMap::new(),
            last_draft_lens: HashMap::new(),
            pending_resolve_plaintexts: HashMap::new(),
            tier1_plugin_outputs: HashMap::new(),
            pending_plugin_invoke: None,
            secret_nudge_block_id: None,
            dismissed_secret_blocks: HashSet::new(),
            goal_column: None,
            cmd_palette_input,
            quick_capture_input,
            default_buffer_pref_input,
            buffer_switcher_input,
            buffer_name_input,
            find_input,
            replace_input,
            clip_search_input,
            vault_new_pass_input,
            vault_confirm_pass_input,
            vault_recovery_input,
            device_invite_input,
            device_name_input,
            device_pairing_input,
            device_locator_input,
            device_recovery_input,
            plugin_search_input,
            overflow_plugin_filter_input,
            plugin_option_inputs: BTreeMap::new(),
            plugin_secret_inputs: BTreeMap::new(),
            _aux_subs: aux_subs,
            _poll_task: poll_task,
        }
    }

    fn note_activity(&mut self) {
        self.last_activity_at = Instant::now();
    }

    fn push_toast(&mut self, msg: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) {
        let s = msg.into();
        self.status_note = SharedString::from(s.clone());
        if window.root::<gpui_kit::base::Root>().is_some() {
            window.push_notification(Notification::info(s), cx);
        }
    }

    fn push_typed_toast(
        &mut self,
        tone: crate::platform_shell::HudTone,
        msg: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::platform_shell::HudTone;
        let s = msg.into();
        self.status_note = SharedString::from(s.clone());
        if window.root::<gpui_kit::base::Root>().is_some() {
            let note = match tone {
                HudTone::Success => Notification::success(s),
                HudTone::Warning => Notification::warning(s),
                HudTone::Error => Notification::error(s),
            };
            window.push_notification(note, cx);
        }
    }

    fn is_main_window_visible_and_active(window: &Window) -> bool {
        #[cfg(target_os = "macos")]
        {
            crate::macos_shell::is_ns_window_visible_and_active(window)
        }
        #[cfg(not(target_os = "macos"))]
        {
            window.is_window_active()
        }
    }

    fn deliver_excerpt_feedback(
        &mut self,
        tone: crate::platform_shell::HudTone,
        msg: impl Into<String>,
        from_background: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let message = msg.into();
        let win_active = Self::is_main_window_visible_and_active(window);
        if (from_background || !win_active) && self.shell_cmd_tx.is_some() {
            self.status_note = SharedString::from(message.clone());
            if let Some(tx) = self.shell_cmd_tx.as_ref() {
                let _ = tx.send(ShellCommand::ShowFloatingHud { tone, message });
            }
        } else {
            self.push_typed_toast(tone, message, window, cx);
        }
        cx.notify();
    }

    pub fn is_fresh_onboarding(&self) -> bool {
        self.fresh_onboarding
    }

    pub fn ensure_connected_on_activate(&mut self, cx: &mut Context<Self>) {
        if self.connected_port.is_none() {
            self.retry_connect(cx);
        }
    }

    pub fn apply_shell_command_from_bus(
        &mut self,
        cmd: ShellCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        match cmd {
            ShellCommand::ToggleQuickCapture => {
                self.open_quick_capture_from_shell(false, window, cx);
            }
            ShellCommand::QuickExcerpt(raw_text) => {
                self.append_raw_excerpt_to_default_buffer(&raw_text, None, None, window, cx);
            }
            ShellCommand::NewBlock => self.create_new_block(cx),
            ShellCommand::OpenClipboard => {
                if self.active_drawer != ActiveDrawer::Clipboard {
                    self.open_drawer(ActiveDrawer::Clipboard, cx);
                }
            }
            ShellCommand::LockVault => {
                if !self.vault.is_locked() {
                    let _ = self.hide_or_lock_atomic(window, cx);
                }
                cx.notify();
            }
            _ => {}
        }
    }

    pub fn sync_engine(&self) -> &SyncEngine {
        &self.sync
    }

    pub fn sync_engine_mut(&mut self) -> &mut SyncEngine {
        &mut self.sync
    }

    pub fn block_view_mode(&self, block_id: &str) -> BlockViewMode {
        self.view_modes
            .get(block_id)
            .copied()
            .unwrap_or(BlockViewMode::Source)
    }

    pub fn vault_runtime(&self) -> &VaultRuntime {
        &self.vault
    }

    pub fn platform_policy(&self) -> &DesktopPlatformPolicy {
        &self.platform_policy
    }

    pub fn active_drawer(&self) -> ActiveDrawer {
        self.active_drawer
    }

    pub fn clipboard_drawer(&self) -> &ClipboardDrawerState {
        &self.clipboard_drawer
    }

    pub fn clipboard_drawer_mut(&mut self) -> &mut ClipboardDrawerState {
        &mut self.clipboard_drawer
    }

    pub fn history_panel(&self) -> &HistoryPanelState {
        &self.history_panel
    }

    pub fn history_panel_mut(&mut self) -> &mut HistoryPanelState {
        &mut self.history_panel
    }

    pub fn trash_panel(&self) -> &TrashPanelState {
        &self.trash_panel
    }

    pub fn trash_panel_mut(&mut self) -> &mut TrashPanelState {
        &mut self.trash_panel
    }

    pub fn devices_panel(&self) -> &SpaceDevicePanelState {
        &self.devices_panel
    }

    pub fn devices_panel_mut(&mut self) -> &mut SpaceDevicePanelState {
        &mut self.devices_panel
    }

    pub fn active_modal(&self) -> &ActiveModal {
        &self.active_modal
    }

    pub fn open_appearance_popover(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        self.recording_hotkey_slot = None;
        self.active_modal = ActiveModal::AppearancePopover;
        cx.notify();
    }

    pub fn prefs(&self) -> &DesktopPrefs {
        &self.prefs
    }

    pub fn set_shell_command_sender(
        &mut self,
        tx: tokio::sync::mpsc::UnboundedSender<ShellCommand>,
    ) {
        self.shell_cmd_tx = Some(tx);
    }

    pub fn quick_capture_state(&self) -> &QuickCaptureState {
        &self.quick_capture
    }

    pub fn reset_quick_capture_state(&mut self, cx: &mut Context<Self>) {
        self.quick_capture.scrub();
        cx.notify();
    }

    pub fn set_quick_capture_query(&mut self, raw: String, cx: &mut Context<Self>) {
        self.note_activity();
        self.on_quick_capture_query_changed(raw, cx);
    }

    pub fn move_quick_capture_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let parsed = crate::reader_capture::parse_quick_capture_input(&self.quick_capture.query);
        let force_capture = parsed.as_ref().is_some_and(|p| p.force_capture);
        let hits_len = if force_capture {
            0
        } else {
            self.quick_capture.merged_hits().len()
        };
        let total = hits_len + usize::from(parsed.is_some());
        if total == 0 {
            return;
        }
        let next = (self.quick_capture.selected_index as isize + delta)
            .clamp(0, total.saturating_sub(1) as isize) as usize;
        self.quick_capture.selected_index = next;
        cx.notify();
    }

    pub fn execute_quick_capture_from_floating(
        &mut self,
        force_append: bool,
        switch_and_focus: bool,
        cx: &mut Context<Self>,
    ) -> Option<QuickCaptureFloatingOutcome> {
        let query = self.quick_capture.query.clone();
        let payload = crate::reader_capture::parse_quick_capture_input(&query)?;
        let hits = if payload.force_capture {
            Vec::new()
        } else {
            self.quick_capture.merged_hits()
        };
        if !force_append && !payload.force_capture && self.quick_capture.selected_index < hits.len()
        {
            let target = hits[self.quick_capture.selected_index].clone();
            self.quick_capture.scrub();
            cx.notify();
            return Some(QuickCaptureFloatingOutcome::JumpToHit {
                buffer_id: target.buffer_id,
                block_id: target.block_id,
            });
        }

        let target_buf = self.prefs.effective_default_buffer();
        let notice = format_placeholders(
            t(self.prefs.locale).quick_capture_saved_toast,
            &[("buffer", target_buf.as_str())],
        );
        self.bridge.send(BgCommand::AppendTier1ToNamedBuffer {
            buffer_name: target_buf,
            lang: payload.lang,
            content: payload.body,
            switch_and_focus,
            notice: Some(notice),
        });
        self.quick_capture.scrub();
        cx.notify();
        Some(QuickCaptureFloatingOutcome::CapturedToDefaultBuffer)
    }

    pub fn jump_from_quick_capture_public(
        &mut self,
        buffer_id: &str,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jump_from_quick_capture(buffer_id, block_id, window, cx);
    }

    pub fn open_drawer(&mut self, drawer: ActiveDrawer, cx: &mut Context<Self>) {
        self.note_activity();
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        if drawer == ActiveDrawer::DevicesAndSpace {
            // Devices & Sync is a centered Modal (matching Web), not a narrow right drawer.
            if self.active_modal == ActiveModal::DevicesAndSpace {
                self.active_modal = ActiveModal::None;
            } else {
                self.recording_hotkey_slot = None;
                self.active_drawer = ActiveDrawer::None;
                self.devices_panel.loading = true;
                self.devices_panel.load_error = None;
                self.active_modal = ActiveModal::DevicesAndSpace;
                self.bridge.send(BgCommand::LoadDevices);
            }
            cx.notify();
            return;
        }
        self.active_drawer = if self.active_drawer == drawer {
            ActiveDrawer::None
        } else {
            drawer
        };
        match self.active_drawer {
            ActiveDrawer::Clipboard => {
                self.bridge.send(BgCommand::LoadClipboard {
                    before_id: None,
                    kind: self.clipboard_drawer.filter_kind.clone(),
                    query: (!self.clipboard_drawer.search_query.is_empty())
                        .then(|| self.clipboard_drawer.search_query.clone()),
                    append: false,
                });
            }
            ActiveDrawer::History => {
                if let Some(bid) = self
                    .focused_block_id
                    .clone()
                    .or_else(|| self.sync.ordered_blocks().first().map(|e| e.confirmed.id.clone()))
                {
                    let is_locked = self.sync.block(&bid).map(|b| b.is_locked()).unwrap_or(false);
                    self.bridge.send(BgCommand::LoadBlockHistory {
                        block_id: bid,
                        is_locked,
                    });
                }
            }
            ActiveDrawer::Trash => {
                self.bridge.send(BgCommand::LoadTrash);
            }
            ActiveDrawer::DevicesAndSpace | ActiveDrawer::None => {}
        }
        cx.notify();
    }

    /// Evaluate window hide vs. process quit lifecycle transition (`.ael/system.k`).
    pub fn handle_window_close_request(
        &mut self,
        quit_requested: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LifecycleDecision {
        if !quit_requested {
            self.flush_dirty_blocks();
            if !self.vault.is_locked() {
                let _ = self.hide_or_lock_atomic(window, cx);
            }
            return LifecycleDecision::HideWindowAndKeepResident;
        }
        evaluate_window_close_wrapper(true, self.exit_guard(), self.prefs.locale)
    }

    pub fn exit_guard(&self) -> ExitGuard {
        self.sync
            .exit_guard_with_sealed(self.vault.pending_sealed_commits().len())
    }

    pub fn mermaid_cache(&self) -> &MermaidTextureCache {
        &self.mermaid_cache
    }

    pub fn editor_pool(&self) -> &EditorPool {
        &self.editor_pool
    }

    pub fn connected_port(&self) -> Option<u16> {
        self.connected_port
    }

    pub fn offline_guidance(&self) -> Option<&str> {
        self.offline_guidance.as_deref()
    }

    /// Initialize VaultHeaderV1 locally and submit to Daemon (`PUT /v1/local/vault/header`).
    pub fn initialize_vault_header(
        &mut self,
        passphrase: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CoreError> {
        let s = t(self.prefs.locale);
        let recovery_pk = *self.vault.recovery_pk().ok_or_else(|| {
            CoreError::new(
                ErrorCode::NotFound,
                s.err_missing_recovery_pk,
                s.err_wait_connect,
            )
        })?;
        let request = self
            .vault
            .build_init_vault_header(passphrase, &recovery_pk)?;
        self.bridge.send(BgCommand::PutVaultHeader { request });
        cx.notify();
        Ok(())
    }

    /// Change Vault passphrase without changing VKEK and submit updated `VaultHeaderV1`.
    pub fn change_vault_passphrase(
        &mut self,
        new_passphrase: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CoreError> {
        let (request, new_record) = self
            .vault
            .build_change_passphrase_header_with_pass_key(new_passphrase)?;
        if self.bridge.vault_panel.enrolled && self.bridge.vault_panel.availability.available {
            self.bridge.vault_panel.pending_rekey = Some(new_record);
        }
        self.bridge.send(BgCommand::PutVaultHeader { request });
        cx.notify();
        Ok(())
    }

    pub fn biometric_availability(&self) -> &BiometricAvailability {
        &self.bridge.vault_panel.availability
    }

    pub fn biometric_enrolled(&self) -> bool {
        self.bridge.vault_panel.enrolled
    }

    pub fn vault_panel_open(&self) -> bool {
        self.bridge.vault_panel.open
    }

    pub fn vault_panel_error(&self) -> Option<&str> {
        self.bridge.vault_panel.error_message.as_deref()
    }

    pub fn open_vault_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        self.bridge.vault_panel.open = true;
        self.active_modal = ActiveModal::VaultDialog;
        self.vault_dialog_tab = VaultDialogTab::UnlockOrStatus;
        self.bridge.vault_panel.error_message = None;
        self.bridge.vault_panel.info_message = None;
        self.bridge.send(BgCommand::LoadBlockedOps);
        self.bridge
            .vault_passphrase_input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    pub fn close_vault_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bridge.vault_panel.open = false;
        if self.active_modal == ActiveModal::VaultDialog {
            self.active_modal = ActiveModal::None;
        }
        self.bridge.vault_panel.error_message = None;
        self.bridge.vault_panel.info_message = None;
        if self.vault.is_locked() {
            self.pending_new_tier2_after_unlock = None;
        }
        self.clear_vault_passphrase_input(window, cx);
        cx.notify();
    }

    fn clear_vault_passphrase_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bridge
            .vault_passphrase_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.vault_new_pass_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.vault_confirm_pass_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.vault_recovery_input
            .update(cx, |state, cx| state.set_value("", window, cx));
    }

    /// Trigger macOS Touch ID / Owner Authentication unlock if Vault is locked and enrolled.
    pub fn trigger_biometric_unlock(&mut self, cx: &mut Context<Self>) -> bool {
        self.note_activity();
        let dismissed = self.dismiss_menus();
        if !self.vault.is_locked()
            || !self.vault.has_vault_header()
            || !self.bridge.vault_panel.availability.available
            || !self.bridge.vault_panel.enrolled
            || self.bridge.vault_panel.auth_in_flight.is_some()
        {
            if dismissed {
                cx.notify();
            }
            return false;
        }
        let auth_req_id = self.bridge.vault_panel.next_auth_req_id();
        self.bridge.vault_panel.error_message = None;
        self.bridge.vault_panel.info_message = Some(t(self.prefs.locale).vault_unlocking.to_string());
        self.status_note = SharedString::from(t(self.prefs.locale).vault_unlocking);
        self.bridge.send(BgCommand::BiometricUnlock {
            auth_req_id,
            reason: t(self.prefs.locale).vault_touch_id_prompt.to_string(),
        });
        cx.notify();
        true
    }

    /// Unlock the Tier 2 Vault using passphrase and optionally enroll biometric unlock.
    pub fn unlock_vault_with_passphrase_and_biometric(
        &mut self,
        passphrase: &str,
        enable_biometric: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, CoreError> {
        self.note_activity();
        let (vault_gen, record) = match self.vault.unlock_with_passphrase_and_export_pass_key(passphrase)
        {
            Ok(v) => v,
            Err(err) => {
                self.bridge.vault_panel.error_message = Some(err.message().to_string());
                self.bridge.vault_panel.info_message = None;
                self.clear_vault_passphrase_input(window, cx);
                cx.notify();
                return Err(err);
            }
        };
        self.sync.set_vault_unlocked(true);
        self.decrypt_all_loaded_locked_blocks(window, cx);
        self.bridge.vault_panel.invalidate_in_flight_auth();
        self.bridge.vault_panel.error_message = None;
        self.bridge.vault_panel.info_message = None;
        self.bridge.vault_panel.open = false;
        if self.active_modal == ActiveModal::VaultDialog {
            self.active_modal = ActiveModal::None;
        }
        self.clear_vault_passphrase_input(window, cx);
        if enable_biometric && self.bridge.vault_panel.availability.available {
            self.bridge.send(BgCommand::BiometricEnroll { record });
        }
        self.status_note = SharedString::from(t(self.prefs.locale).vault_toast_unlocked);
        self.run_pending_after_vault_unlock(window, cx);
        cx.notify();
        Ok(vault_gen)
    }

    /// Verify `passphrase` while unlocked and enroll biometric unlock in macOS Login Keychain.
    pub fn enroll_biometric_with_passphrase(
        &mut self,
        passphrase: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), CoreError> {
        let record = match self.vault.derive_verified_pass_key(passphrase) {
            Ok(r) => r,
            Err(err) => {
                self.bridge.vault_panel.error_message = Some(err.message().to_string());
                self.bridge.vault_panel.info_message = None;
                cx.notify();
                return Err(err);
            }
        };
        self.bridge.vault_panel.error_message = None;
        self.bridge.vault_panel.info_message = Some(t(self.prefs.locale).vault_touch_id_enabled.to_string());
        self.clear_vault_passphrase_input(window, cx);
        self.bridge.send(BgCommand::BiometricEnroll { record });
        cx.notify();
        Ok(())
    }

    /// Remove stored `pass_key` from Login Keychain and disable biometric unlock.
    pub fn disable_biometric_unlock(&mut self, cx: &mut Context<Self>) {
        self.bridge.vault_panel.invalidate_in_flight_auth();
        self.bridge.vault_panel.pending_rekey = None;
        self.bridge.vault_panel.error_message = None;
        self.bridge.vault_panel.info_message = None;
        self.bridge.send(BgCommand::BiometricUnenroll);
        cx.notify();
    }

    /// Seal and submit a brand-new Tier 2 block inside the currently active buffer.
    pub fn create_tier2_block(
        &mut self,
        content: &str,
        lang: &str,
        public_hint: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<String, CoreError> {
        self.create_tier2_block_after(content, lang, public_hint, None, cx)
    }

    /// Seal and submit a brand-new Tier 2 block optionally inserted after `after_id`.
    pub fn create_tier2_block_after(
        &mut self,
        content: &str,
        lang: &str,
        public_hint: Option<String>,
        after_id: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<String, CoreError> {
        let s = t(self.prefs.locale);
        let buffer_id = self
            .sync
            .active_buffer_id()
            .map(ToOwned::to_owned)
            .ok_or_else(|| CoreError::new(ErrorCode::NotFound, s.err_no_active_notebook, s.err_wait_init))?;
        let valid_after = after_id.filter(|id| self.sync.block(id).is_some());
        let (request, sealed) = self.vault.seal_new_tier2_block(
            &buffer_id,
            content,
            lang,
            public_hint,
            valid_after,
            Some("human".to_string()),
        )?;
        let block_id = sealed.block_id.to_string();
        self.pending_focus_block_id = Some(block_id.clone());
        self.bridge.send(BgCommand::CreateTier2Block { request });
        cx.notify();
        Ok(block_id)
    }

    fn run_pending_after_vault_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(after_id) = self.pending_new_tier2_after_unlock.take() {
            if !self.vault.is_locked() {
                match self.create_tier2_block_after("", "markdown", None, after_id, cx) {
                    Ok(_) => {
                        self.push_toast(t(self.prefs.locale).new_block_kind_vault, window, cx);
                    }
                    Err(err) => {
                        self.push_toast(err.message().to_string(), window, cx);
                    }
                }
            }
        }
    }

    /// Unlock the Tier 2 Vault using passphrase and decrypt all currently loaded locked blocks.
    pub fn unlock_vault_with_passphrase(
        &mut self,
        passphrase: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, CoreError> {
        self.unlock_vault_with_passphrase_and_biometric(passphrase, false, window, cx)
    }

    /// Unlock the Tier 2 Vault offline using the 24-word unified recovery bundle.
    pub fn unlock_vault_with_recovery(
        &mut self,
        recovery_words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, CoreError> {
        self.note_activity();
        let vault_gen = self.vault.unlock_with_recovery_words(recovery_words)?;
        self.sync.set_vault_unlocked(true);
        self.decrypt_all_loaded_locked_blocks(window, cx);
        self.bridge.vault_panel.open = false;
        if self.active_modal == ActiveModal::VaultDialog {
            self.active_modal = ActiveModal::None;
        }
        self.clear_vault_passphrase_input(window, cx);
        self.status_note = SharedString::from(t(self.prefs.locale).vault_toast_unlocked);
        self.run_pending_after_vault_unlock(window, cx);
        cx.notify();
        Ok(vault_gen)
    }

    fn decrypt_all_loaded_locked_blocks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vault.is_locked() {
            return;
        }
        let locked_dtos: Vec<BlockDto> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| e.is_locked())
            .map(|e| e.confirmed.clone())
            .collect();
        for dto in locked_dtos {
            if let Ok(pt) = self.vault.decrypt_block_dto(&dto) {
                let text = pt.as_str().to_string();
                if self.sync.set_unlocked_tier2_plaintext(&dto.id, text.clone()) {
                    if let Some(&lid) = self.id_map.get(&dto.id) {
                        if let Some(editor) = self.editor_pool.get(lid).cloned() {
                            editor.update(cx, |state, cx| {
                                state.set_value(text, window, cx);
                            });
                        }
                    }
                }
            }
        }
    }

    /// Execute the four-step synchronous hide-window / lock-vault atomic sequence (`.ael/system.k`).
    pub fn hide_or_lock_atomic(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AtomicLockOutcome {
        let locked_ids: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| e.is_locked())
            .map(|e| e.confirmed.id.clone())
            .collect();
        for bid in &locked_ids {
            if let Some(&lid) = self.id_map.get(bid) {
                if let Some(editor) = self.editor_pool.get(lid).cloned() {
                    let latest = editor.update(cx, |state, cx| {
                        if state.is_composing() {
                            state.unmark_text(window, cx);
                        }
                        let text = state.value().to_string();
                        cx.notify();
                        text
                    });
                    let _ = self.sync.on_local_edit(bid, latest);
                }
            }
            self.pending_debounces.remove(bid);
            self.tier1_plugin_outputs.remove(bid);
            self.bump_plugin_output_rev(bid);
            self.last_draft_lens.remove(bid);
        }

        let dirty_snapshots = self.sync.collect_dirty_tier2_snapshots();
        let outcome = self.vault.atomic_seal_and_lock(dirty_snapshots);

        let scrubbed_ids = self.sync.scrub_all_locked_blocks_plaintext();
        for bid in scrubbed_ids {
            if let Some(&lid) = self.id_map.get(&bid) {
                self.editor_pool.remove_and_scrub(lid, window, cx);
            }
            if self.focused_block_id.as_deref() == Some(bid.as_str()) {
                self.focused_block_id = None;
            }
            self.view_modes.remove(&bid);
        }
        for (_, mut pt) in self.pending_resolve_plaintexts.drain() {
            pt.zeroize();
        }
        self.pending_debounces.clear();
        self.recording_hotkey_slot = None;
        self.search_hits.clear();
        self.measured_card_heights.borrow_mut().clear();
        self.pending_measured_updates.borrow_mut().clear();
        self.close_reader_mode();
        self.pending_jump_after_buffer_load = None;
        self.quick_capture.scrub();
        self.quick_capture_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.find_bar.scrub_on_vault_lock();
        self.find_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.replace_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        for inp in self.plugin_secret_inputs.values() {
            inp.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.history_panel.scrub_if_locked_block();
        self.devices_panel.clear_sensitive();
        self.bridge.vault_panel.open = false;
        self.active_modal = ActiveModal::None;
        self.clear_overflow_menu_state();
        self.overflow_plugin_filter_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.pending_plugin_invoke = None;
        self.sidebar_menu_buffer_id = None;
        self.secret_nudge_block_id = None;
        self.bridge.vault_panel.clear_sensitive();
        self.clear_vault_passphrase_input(window, cx);
        let _ = self.mermaid_cache.evict_all(Some(window), cx);

        if self.sync.daemon_connected() {
            for commit in &outcome.sealed_commits {
                self.bridge.send(BgCommand::FlushSealedCommit {
                    commit_id: commit.commit_id,
                    block_id: commit.block_id.clone(),
                    request: commit.request.clone(),
                });
            }
        }

        self.status_note = SharedString::from(t(self.prefs.locale).vault_toast_locked);
        cx.notify();
        outcome
    }

    pub fn flush_pending_sealed_commits(&self) {
        if !self.sync.daemon_connected() {
            return;
        }
        for commit in self.vault.pending_sealed_commits() {
            self.bridge.send(BgCommand::FlushSealedCommit {
                commit_id: commit.commit_id,
                block_id: commit.block_id.clone(),
                request: commit.request.clone(),
            });
        }
    }

    /// Format an unlocked Tier 2 block strictly in-memory via `mynote_core::format::format_snippet`.
    pub fn format_tier2_block_in_memory(
        &mut self,
        block_id: &str,
        action: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, CoreError> {
        let s = t(self.prefs.locale);
        let (lang, content) = {
            let entry = self
                .sync
                .block(block_id)
                .ok_or_else(|| CoreError::new(ErrorCode::NotFound, s.err_block_not_found, s.err_refresh_list))?;
            if !entry.is_locked() {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    s.err_not_protected_block,
                    s.err_use_standard_format,
                ));
            }
            (entry.confirmed.lang.clone(), entry.draft_text.clone())
        };
        let formatted = self.vault.format_unlocked_tier2(&content, &lang, action)?;
        if self.sync.on_local_edit(block_id, formatted.clone()) {
            if let Some(&lid) = self.id_map.get(block_id) {
                if let Some(editor) = self.editor_pool.get(lid).cloned() {
                    editor.update(cx, |state, cx| {
                        state.set_value(formatted.clone(), window, cx);
                    });
                }
            }
            self.pending_debounces.remove(block_id);
            self.dispatch_save_for_block(block_id);
        }
        cx.notify();
        Ok(formatted)
    }

    fn format_any_block_in_memory(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.sync.block(block_id).cloned() else {
            return;
        };
        if entry.is_locked() {
            let _ = self.format_tier2_block_in_memory(block_id, None, window, cx);
            return;
        }
        if let Ok(formatted) = format_snippet(&entry.draft_text, &entry.confirmed.lang, None) {
            if self.sync.on_local_edit(block_id, formatted.clone()) {
                if let Some(&lid) = self.id_map.get(block_id) {
                    if let Some(editor) = self.editor_pool.get(lid).cloned() {
                        editor.update(cx, |state, cx| {
                            state.set_value(formatted, window, cx);
                        });
                    }
                }
                self.pending_debounces.remove(block_id);
                self.dispatch_save_for_block(block_id);
            }
            cx.notify();
        }
    }

    /// Dispatch a Tier 2 WASM plugin on an unlocked protected block using the dedicated worker thread.
    pub fn run_tier2_plugin_on_block(
        &mut self,
        block_id: &str,
        plugin_id: &str,
        slot: PluginSlot,
        action: &str,
        cx: &mut Context<Self>,
    ) -> Result<u64, CoreError> {
        let s = t(self.prefs.locale);
        if self.vault.is_locked() {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                s.err_vault_locked,
                s.err_unlock_vault_first,
            ));
        }
        let entry = self
            .sync
            .block(block_id)
            .ok_or_else(|| CoreError::new(ErrorCode::NotFound, s.err_block_not_found, s.err_refresh_list))?;
        let vault_gen = self.vault.generation();
        self.bridge.send(BgCommand::RunTier2Plugin {
            vault_gen,
            block_id: block_id.to_string(),
            plugin_id: plugin_id.to_string(),
            slot,
            action: action.to_string(),
            content: Zeroizing::new(entry.draft_text.clone()),
            lang: entry.confirmed.lang.clone(),
        });
        cx.notify();
        Ok(vault_gen)
    }

    pub fn deliver_async_decrypt_result(
        &mut self,
        vault_gen: u64,
        block_id: &str,
        plaintext: Zeroizing<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let text_copy = plaintext.as_str().to_string();
        if !self.vault.accept_async_decrypt(vault_gen, block_id, plaintext) {
            return false;
        }
        if self.sync.set_unlocked_tier2_plaintext(block_id, text_copy.clone()) {
            if let Some(&lid) = self.id_map.get(block_id) {
                if let Some(editor) = self.editor_pool.get(lid).cloned() {
                    editor.update(cx, |state, cx| {
                        state.set_value(text_copy, window, cx);
                    });
                }
            }
        }
        cx.notify();
        true
    }

    pub fn deliver_async_plugin_outcome(
        &mut self,
        outcome: Tier2PluginOutcome,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(block_id) = outcome.block_id.clone() else {
            return false;
        };
        let accepted = self.vault.accept_async_plugin_result(
            outcome.vault_gen,
            &block_id,
            outcome.plugin_id,
            outcome.result,
            outcome.fuel_consumed,
            outcome.final_memory_bytes,
        );
        if accepted {
            self.bump_plugin_output_rev(&block_id);
            cx.notify();
        }
        accepted
    }

    pub fn set_search_hits(&mut self, hits: Vec<String>) {
        self.search_hits = hits;
    }

    /// Full UI + model canary audit helper (proves zero plaintext retention after lock).
    pub fn contains_canary_in_reachable_state(&self, canary: &str, cx: &App) -> bool {
        self.vault.contains_canary_in_reachable_state(canary)
            || self.sync.contains_canary_in_reachable_state(canary)
            || self.editor_pool.contains_canary(canary, cx)
            || self.history_panel.contains_canary(canary)
            || self.search_hits.iter().any(|h| h.contains(canary))
            || self.find_bar.query.contains(canary)
            || self.find_bar.replace_text.contains(canary)
            || self.find_input.read(cx).value().contains(canary)
            || self.replace_input.read(cx).value().contains(canary)
            || self
                .pending_resolve_plaintexts
                .values()
                .any(|z| z.contains(canary))
            || self
                .bridge
                .vault_passphrase_input
                .read(cx)
                .value()
                .contains(canary)
            || self
                .vault_new_pass_input
                .read(cx)
                .value()
                .contains(canary)
            || self
                .vault_confirm_pass_input
                .read(cx)
                .value()
                .contains(canary)
            || self
                .vault_recovery_input
                .read(cx)
                .value()
                .contains(canary)
            || self
                .bridge
                .vault_panel
                .error_message
                .as_deref()
                .is_some_and(|m| m.contains(canary))
            || self
                .bridge
                .vault_panel
                .info_message
                .as_deref()
                .is_some_and(|m| m.contains(canary))
            || self.status_note.as_str().contains(canary)
            || self
                .alert_banner
                .as_ref()
                .is_some_and(|b| b.message.as_str().contains(canary))
    }

    fn dispatch_save_for_block(&mut self, block_id: &str) {
        self.pending_debounces.remove(block_id);
        let Some(entry) = self.sync.block(block_id) else {
            return;
        };
        if !entry.is_locked() {
            if let Some(dispatch) = self.sync.take_next_save(block_id) {
                self.bridge.send(BgCommand::SaveBlock(dispatch));
            }
            return;
        }
        if self.vault.is_locked() {
            return;
        }
        let existing_key = extract_existing_key_material(&entry.confirmed);
        let lang = entry.confirmed.lang.clone();
        let hint = entry.confirmed.public_hint.clone();
        let Some(dispatch) = self.sync.take_next_save(block_id) else {
            return;
        };
        let sealed_req = match existing_key {
            Some((kid, mnw1)) => self.vault.seal_same_key_update(
                block_id,
                dispatch.expected_heads.clone(),
                &kid,
                &mnw1,
                &dispatch.content,
                Some(lang),
                hint,
                Some("human".to_string()),
            ),
            None => self
                .vault
                .seal_fresh_rekey_payload(block_id, &dispatch.content)
                .map(|rekey| crate::protocol::PatchBlockRequest {
                    expected_heads: dispatch.expected_heads.clone(),
                    content: None,
                    op_id: Some(rekey.op_id),
                    key_id: Some(rekey.key_id),
                    mnb1_b64: Some(rekey.mnb1_b64),
                    mnw1_b64: rekey.mnw1_b64,
                    public_hint: hint,
                    lang: Some(lang),
                    actor: Some("human".to_string()),
                }),
        };
        match sealed_req {
            Ok(request) => {
                self.bridge.send(BgCommand::SaveTier2Block {
                    conn_gen: dispatch.generation,
                    request_id: dispatch.request_id,
                    block_id: dispatch.block_id,
                    request,
                });
            }
            Err(err) => {
                let _ = self.sync.on_save_timeout_or_unknown(
                    dispatch.generation,
                    dispatch.request_id,
                    &dispatch.block_id,
                );
                self.status_note = SharedString::from(err.message().to_string());
            }
        }
    }

    /// Manually drain queued background transport events, flush expired save debounces,
    /// and enforce the 5-minute Vault idle auto-lock.
    pub fn drain_bg_events(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let mut count = 0usize;
        while let Ok(evt) = self.bridge.evt_rx.try_recv() {
            count += 1;
            self.handle_bg_event(evt, window, cx);
        }

        // Flush expired per-block debounces.
        let now = Instant::now();
        let expired: Vec<String> = self
            .pending_debounces
            .iter()
            .filter_map(|(id, deadline)| (*deadline <= now).then_some(id.clone()))
            .collect();
        for bid in expired {
            self.pending_debounces.remove(&bid);
            self.dispatch_save_for_block(&bid);
            count += 1;
        }

        // Idle Vault auto-lock (5 minutes without activity).
        if !self.vault.is_locked()
            && self.last_activity_at.elapsed() >= Duration::from_secs(VAULT_IDLE_AUTOLOCK_SECS)
        {
            let _ = self.hide_or_lock_atomic(window, cx);
            count += 1;
        }

        // Focus pending newly created block after its DTO has landed in SyncEngine.
        if let Some(pending_id) = self.pending_focus_block_id.clone() {
            if self.sync.block(&pending_id).is_some() {
                self.pending_focus_block_id = None;
                self.scroll_to_block(&pending_id);
                let _ = self.focus_block(&pending_id, window, cx);
                self.pending_scroll_caret_into_view = true;
                count += 1;
            }
        }

        // Upgrade transient `pending_offline` (normal post-save push queue) to visible `offline`
        // only if it persists past the 6-second grace window without transitioning to `synced`.
        if let Some(since) = self.pending_offline_since {
            if !self.pending_offline_notified && since.elapsed() >= Duration::from_secs(6) {
                self.pending_offline_notified = true;
                count += 1;
            }
        }

        if self
            .alert_banner
            .as_ref()
            .is_some_and(AlertBannerState::is_expired)
        {
            self.alert_banner = None;
            count += 1;
        }

        if count > 0 {
            cx.notify();
        }
        count
    }

    fn local_id_for(&mut self, block_id: &str) -> BlockId {
        if let Some(id) = self.id_map.get(block_id) {
            return *id;
        }
        let id = BlockId(self.next_local_id);
        self.next_local_id += 1;
        self.id_map.insert(block_id.to_string(), id);
        self.reverse_id_map.insert(id, block_id.to_string());
        id
    }

    fn scroll_to_block(&mut self, block_id: &str) {
        if let Some(idx) = self
            .sync
            .ordered_blocks()
            .iter()
            .position(|e| e.confirmed.id == block_id)
        {
            self.scroll_handle.scroll_to_item(idx, ScrollStrategy::Nearest);
        }
    }

    fn refresh_pending_offline_grace(&mut self, from_bootstrap: bool) {
        let state = self.sync.sync_status().sync_state.as_str();
        if state == "pending_offline" {
            if from_bootstrap {
                self.pending_offline_since = Instant::now().checked_sub(Duration::from_secs(10));
                self.pending_offline_notified = true;
            } else if self.pending_offline_since.is_none() {
                self.pending_offline_since = Some(Instant::now());
                self.pending_offline_notified = false;
            }
        } else {
            self.pending_offline_since = None;
            self.pending_offline_notified = false;
        }
    }

    fn adjust_scroll_for_focused_caret(&mut self, cx: &mut Context<Self>) {
        self.pending_scroll_caret_into_view = false;
        let Some(focused_id) = self.focused_block_id.clone() else {
            return;
        };
        let Some(stream_bounds) = *self.stream_canvas_bounds.borrow() else {
            return;
        };
        if stream_bounds.size.height <= px(64.0) {
            return;
        }
        let caret_bounds = self
            .id_map
            .get(&focused_id)
            .and_then(|&lid| self.editor_pool.get(lid))
            .and_then(|ed| ed.read(cx).prepaint_caret_geometry())
            .map(|g| g.cursor_bounds());

        let Some(caret) = caret_bounds else {
            self.scroll_to_block(&focused_id);
            cx.notify();
            return;
        };

        let safe_top = stream_bounds.top() + px(36.0);
        let safe_bottom = stream_bounds.bottom() - px(44.0);
        if caret.bottom() > safe_bottom {
            let delta = caret.bottom() - safe_bottom;
            let cur = self.scroll_handle.offset();
            self.scroll_handle.set_offset(point(cur.x, cur.y - delta));
            cx.notify();
        } else if caret.top() < safe_top {
            let delta = safe_top - caret.top();
            let cur = self.scroll_handle.offset();
            self.scroll_handle
                .set_offset(point(cur.x, (cur.y + delta).min(px(0.0))));
            cx.notify();
        }
    }

    fn handle_bg_event(&mut self, evt: BgEvent, window: &mut Window, cx: &mut Context<Self>) {
        match evt {
            BgEvent::BootstrapOk {
                conn_gen,
                port,
                resp,
            } => {
                let vh = resp.vault_header.clone();
                let rpk = resp.recovery_pk_b64.clone();
                self.blocked_ops = resp.blocked_tier2_ops.clone();
                if let Ok(effects) = self.sync.apply_bootstrap(conn_gen, resp) {
                    self.vault.update_bootstrap_vault_meta(vh, rpk.as_deref());
                    self.connected_port = Some(port);
                    self.offline_guidance = None;
                    self.fresh_onboarding = false;
                    self.refresh_pending_offline_grace(true);
                    self.status_note = SharedString::new_static("");
                    if !self.vault.is_locked() {
                        self.decrypt_all_loaded_locked_blocks(window, cx);
                    }
                    self.flush_pending_sealed_commits();
                    self.apply_sync_effects(effects, window, cx);
                    self.bridge.send(BgCommand::LoadPiclistConfig);
                    if self.plugin_manager.catalog.is_empty() {
                        self.bridge.send(BgCommand::LoadPluginCatalog);
                    }
                }
            }
            BgEvent::ConnectFailed { conn_gen, message } => {
                if conn_gen == self.sync.generation() {
                    self.sync.on_daemon_disconnected();
                    self.connected_port = None;
                    self.fresh_onboarding = false;
                    self.refresh_pending_offline_grace(true);
                    self.offline_guidance = Some(SharedString::from(message));
                    self.status_note = SharedString::from(t(self.prefs.locale).sync_offline);
                }
            }
            BgEvent::FreshOnboarding { conn_gen } => {
                if conn_gen == self.sync.generation() {
                    self.sync.on_daemon_disconnected();
                    self.connected_port = None;
                    self.fresh_onboarding = true;
                    self.offline_guidance = None;
                    self.status_note = SharedString::from(t(self.prefs.locale).onboard_title);
                }
            }
            BgEvent::UpgradeRequired { min_version } => {
                self.sync.mark_upgrade_required(min_version);
                self.status_note = SharedString::from(t(self.prefs.locale).sync_upgrade_required);
            }
            BgEvent::BufferBlocksOk {
                conn_gen,
                buffer_id,
                req_seq,
                blocks,
            } => {
                if let Ok(effects) = self
                    .sync
                    .apply_buffer_blocks(conn_gen, &buffer_id, req_seq, blocks)
                {
                    self.measured_card_heights.borrow_mut().clear();
                    self.pending_measured_updates.borrow_mut().clear();
                    if self.pending_scroll_reset_buffer_id.as_deref() == Some(buffer_id.as_str()) {
                        self.pending_scroll_reset_buffer_id = None;
                        self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
                        if !self.sync.ordered_blocks().is_empty() {
                            self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                        }
                    }
                    if !self.vault.is_locked() {
                        self.decrypt_all_loaded_locked_blocks(window, cx);
                    }
                    self.apply_sync_effects(effects, window, cx);
                    if let Some(jump_bid) = self.pending_jump_after_buffer_load.take() {
                        self.pending_scroll_reset_buffer_id = None;
                        self.pending_focus_block_id = Some(jump_bid);
                    }
                }
            }
            BgEvent::BufferCreatedQuiet { buffer } => {
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![buffer],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::BlockCreatedInBuffer {
                dto,
                switch_and_focus,
            } => {
                let bid = dto.id.clone();
                let target_buf_id = dto.buffer_id.clone();
                let in_active = self.sync.active_buffer_id() == Some(target_buf_id.as_str());
                if in_active {
                    let fx = self.sync.on_ws_frame(
                        self.sync.generation(),
                        crate::protocol::LocalWsFrame::BlocksChanged {
                            upserted: vec![dto],
                            deleted_ids: vec![],
                        },
                    );
                    self.apply_sync_effects(fx, window, cx);
                    if switch_and_focus {
                        self.pending_focus_block_id = Some(bid);
                    }
                } else if switch_and_focus {
                    self.pending_jump_after_buffer_load = Some(bid);
                    self.switch_buffer(target_buf_id, cx);
                }
            }
            BgEvent::SearchBlocksOk { req_seq, hits } => {
                if self.active_modal == ActiveModal::QuickCapture
                    && req_seq == self.quick_capture.search_req_seq
                {
                    self.quick_capture.remote_hits = hits
                        .into_iter()
                        .filter(|h| !h.is_locked)
                        .map(|h| {
                            let preview = h
                                .preview
                                .unwrap_or_default()
                                .lines()
                                .map(str::trim)
                                .find(|l| !l.is_empty())
                                .unwrap_or("(empty)")
                                .chars()
                                .take(96)
                                .collect::<String>();
                            QuickCaptureHit {
                                block_id: h.id,
                                buffer_id: h.buffer_id,
                                buffer_name: h.buffer_name,
                                lang: h.lang,
                                preview,
                            }
                        })
                        .collect();
                    let total = self.quick_capture.merged_hits().len()
                        + usize::from(
                            crate::reader_capture::parse_quick_capture_input(
                                &self.quick_capture.query,
                            )
                            .is_some(),
                        );
                    if total == 0 {
                        self.quick_capture.selected_index = 0;
                    } else if self.quick_capture.selected_index >= total {
                        self.quick_capture.selected_index = total - 1;
                    }
                }
            }
            BgEvent::BufferCreated { buffer } => {
                let bid = buffer.id.clone();
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![buffer],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
                self.switch_buffer(bid, cx);
            }
            BgEvent::BufferUpdated { buffer } => {
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![buffer],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::BufferDeleted { buffer_id } => {
                if self.sidebar_menu_buffer_id.as_deref() == Some(buffer_id.as_str()) {
                    self.sidebar_menu_buffer_id = None;
                }
                self.sidebar_anchor_bounds.borrow_mut().remove(&buffer_id);
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![],
                        deleted_ids: vec![buffer_id.clone()],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
                if self.sync.active_buffer_id() == Some(buffer_id.as_str()) {
                    if let Some(first) = self.sync.buffers().first().map(|b| b.id.clone()) {
                        self.switch_buffer(first, cx);
                    }
                }
            }
            BgEvent::BlockCreated { dto, focus_after } => {
                let bid = dto.id.clone();
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![dto],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
                if focus_after {
                    self.pending_focus_block_id = Some(bid);
                }
            }
            BgEvent::BlockUpdated { dto } => {
                let bid = dto.id.clone();
                if !supports_rich_view_mode(&dto.lang) {
                    self.view_modes.remove(&bid);
                }
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![dto],
                        deleted_ids: vec![],
                    },
                );
                // Re-sync EditorState if language changed so line numbers update dynamically.
                if let Some(&lid) = self.id_map.get(&bid) {
                    self.editor_pool.remove_and_scrub(lid, window, cx);
                }
                self.apply_sync_effects(fx, window, cx);
                if self.focused_block_id.as_deref() == Some(bid.as_str()) {
                    let _ = self.focus_block(&bid, window, cx);
                }
            }
            BgEvent::BlockDeleted { block_id } => {
                if let Some(&lid) = self.id_map.get(&block_id) {
                    self.editor_pool.remove_and_scrub(lid, window, cx);
                }
                if self.focused_block_id.as_deref() == Some(block_id.as_str()) {
                    self.focused_block_id = None;
                }
                if self.overflow_menu_block_id.as_deref() == Some(block_id.as_str()) {
                    self.clear_overflow_menu_state();
                }
                if self
                    .pending_plugin_invoke
                    .as_ref()
                    .is_some_and(|p| p.block_id == block_id)
                {
                    self.pending_plugin_invoke = None;
                }
                self.overflow_anchor_bounds.borrow_mut().remove(&block_id);
                self.view_modes.remove(&block_id);
                self.measured_card_heights.borrow_mut().remove(&block_id);
                self.pending_measured_updates.borrow_mut().remove(&block_id);
                self.plugin_output_revs.remove(&block_id);
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![],
                        deleted_ids: vec![block_id],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::SaveOk {
                conn_gen,
                request_id,
                updated,
            } => {
                let updated_id = updated.id.clone();
                let updated_content = updated.content.clone();
                let updated_lang = updated.lang.clone();
                let updated_heads = updated.head_op_ids.clone();
                let fx = self.sync.on_save_ok(conn_gen, request_id, updated);
                self.status_note = SharedString::new_static("");
                self.apply_sync_effects(fx, window, cx);
                if self
                    .pending_plugin_invoke
                    .as_ref()
                    .is_some_and(|p| p.block_id == updated_id)
                {
                    if let Some(pending) = self.pending_plugin_invoke.take() {
                        let content = self
                            .sync
                            .block(&updated_id)
                            .map(|e| e.draft_text.clone())
                            .or(updated_content);
                        let heads = self
                            .sync
                            .block(&updated_id)
                            .map(|e| e.confirmed.head_op_ids.clone())
                            .unwrap_or(updated_heads);
                        self.bridge.send(BgCommand::InvokeTier1Plugin {
                            plugin_id: pending.plugin_id,
                            block_id: Some(pending.block_id),
                            slot: pending.slot,
                            action: pending.action_id,
                            content,
                            lang: Some(updated_lang),
                            expected_heads: heads,
                        });
                    }
                }
            }
            BgEvent::SaveHeadMismatch {
                conn_gen,
                request_id,
                block_id,
            } => {
                if self
                    .pending_plugin_invoke
                    .as_ref()
                    .is_some_and(|p| p.block_id == block_id)
                {
                    self.pending_plugin_invoke = None;
                }
                if let Some(buf_id) = self.sync.active_buffer_id().map(ToOwned::to_owned) {
                    self.bridge.send(BgCommand::RefreshBlockForMismatch {
                        conn_gen,
                        request_id,
                        buffer_id: buf_id,
                        block_id,
                    });
                }
            }
            BgEvent::MismatchLatestBlock {
                conn_gen,
                request_id,
                latest,
            } => {
                let fx = self
                    .sync
                    .on_save_head_mismatch(conn_gen, request_id, latest);
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::SaveUnknownOutcome {
                conn_gen,
                request_id,
                block_id,
                message,
            } => {
                if self
                    .pending_plugin_invoke
                    .as_ref()
                    .is_some_and(|p| p.block_id == block_id)
                {
                    self.pending_plugin_invoke = None;
                }
                let fx = self
                    .sync
                    .on_save_timeout_or_unknown(conn_gen, request_id, &block_id);
                self.status_note = SharedString::from(message);
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::SealedCommitOk { commit_id, updated } => {
                self.vault.ack_sealed_commit(commit_id);
                let _ = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![updated],
                        deleted_ids: vec![],
                    },
                );
            }
            BgEvent::SealedCommitFailed {
                commit_id,
                block_id,
                message,
            } => {
                self.status_note = SharedString::from(if self.prefs.locale == Locale::ZhCn {
                    format!("密文草稿 #{commit_id} ({block_id}) 暂未送达：{message}")
                } else {
                    format!("Encrypted draft #{commit_id} ({block_id}) pending delivery: {message}")
                });
            }
            BgEvent::VaultHeaderPutOk { header } => {
                self.vault.update_vault_header(header);
                if let Some(record) = self.bridge.vault_panel.pending_rekey.take() {
                    self.bridge.send(BgCommand::BiometricEnroll { record });
                }
                self.status_note = SharedString::from(t(self.prefs.locale).vault_toast_pass_updated);
            }
            BgEvent::Tier2PluginDone { outcome } => {
                let accepted = self.deliver_async_plugin_outcome(outcome, cx);
                if !accepted {
                    self.status_note =
                        SharedString::from(t(self.prefs.locale).plugins_toast_stale_result);
                }
            }
            BgEvent::Tier2PluginErr {
                vault_gen,
                block_id,
                plugin_id,
                message,
            } => {
                if !self.vault.is_locked() && vault_gen == self.vault.generation() {
                    self.status_note = SharedString::from(if self.prefs.locale == Locale::ZhCn {
                        format!("插件 {plugin_id} ({block_id}) 失败：{message}")
                    } else {
                        format!("Plugin {plugin_id} ({block_id}) failed: {message}")
                    });
                }
            }
            BgEvent::Tier1PluginDone {
                block_id,
                plugin_id,
                result,
            } => {
                if let Some(bid) = block_id {
                    self.bump_plugin_output_rev(&bid);
                    self.tier1_plugin_outputs.insert(bid, (plugin_id, result));
                } else {
                    let msg = match &result {
                        PluginResult::Toast { message, .. } => message.clone(),
                        PluginResult::View { title, .. } => title.clone(),
                        _ => {
                            if self.prefs.locale == Locale::ZhCn {
                                format!("插件 {plugin_id} 执行完成")
                            } else {
                                format!("Plugin {plugin_id} finished")
                            }
                        }
                    };
                    if self.is_reader_open() && matches!(result, PluginResult::View { .. }) {
                        self.reader_plugin_output = Some((plugin_id.clone(), result));
                    }
                    self.status_note = SharedString::from(msg);
                }
            }
            BgEvent::QuickExcerptFinished {
                tone,
                message,
                from_background,
            } => {
                self.deliver_excerpt_feedback(tone, message, from_background, window, cx);
            }
            BgEvent::ClipboardPageOk { page, append } => {
                self.clipboard_drawer.apply_page(page, append);
            }
            BgEvent::ClipBlobOk {
                clip_id,
                image,
                width,
                height,
            } => {
                self.clipboard_drawer
                    .full_image_cache
                    .insert(clip_id.clone(), image, width, height);
                if self.clipboard_drawer.lightbox_clip_id.as_deref() == Some(clip_id.as_str()) {
                    self.clipboard_drawer.lightbox_loading = false;
                    self.clipboard_drawer.lightbox_error = None;
                }
            }
            BgEvent::ClipBlobErr { clip_id, message } => {
                if self.clipboard_drawer.lightbox_clip_id.as_deref() == Some(clip_id.as_str()) {
                    self.clipboard_drawer.lightbox_loading = false;
                    self.clipboard_drawer.lightbox_error = Some(message);
                }
            }
            BgEvent::ClipboardMutated { notice } => {
                self.push_toast(notice, window, cx);
                self.bridge.send(BgCommand::LoadClipboard {
                    before_id: None,
                    kind: self.clipboard_drawer.filter_kind.clone(),
                    query: (!self.clipboard_drawer.search_query.is_empty())
                        .then(|| self.clipboard_drawer.search_query.clone()),
                    append: false,
                });
            }
            BgEvent::ClipboardWatchUpdated { watch } => {
                self.clipboard_drawer.watch = watch;
            }
            BgEvent::ClipPrunePreviewOk { resp } => {
                self.clipboard_drawer.cleanup_busy = false;
                self.clipboard_drawer.cleanup_error = None;
                if resp.cloud_quota.is_some() {
                    self.clipboard_drawer.cloud_quota = resp.cloud_quota;
                }
                let s = t(self.prefs.locale);
                let preview = if resp.matched_count > 0 {
                    format_placeholders(
                        s.clip_cleanup_preview_result,
                        &[
                            ("count", &resp.matched_count.to_string()),
                            ("bytes", &format_bytes(resp.freed_bytes)),
                        ],
                    )
                } else {
                    s.clip_cleanup_preview_none.to_string()
                };
                self.clipboard_drawer.cleanup_preview_text = Some(preview);
            }
            BgEvent::ClipCleanupDone {
                deleted_count,
                freed_bytes,
                cloud_quota,
                cleared_local,
            } => {
                self.clipboard_drawer.cleanup_busy = false;
                self.clipboard_drawer.cleanup_preview_text = None;
                self.clipboard_drawer.cleanup_error = None;
                if cloud_quota.is_some() {
                    self.clipboard_drawer.cloud_quota = cloud_quota;
                }
                if cleared_local {
                    self.clipboard_drawer.items.clear();
                    self.clipboard_drawer.total_count = 0;
                    self.clipboard_drawer.has_more = false;
                    self.clipboard_drawer.local_blob_bytes = 0;
                    self.clipboard_drawer.local_blob_files = 0;
                    self.clipboard_drawer.uncached_blob_items = 0;
                    self.clipboard_drawer.lightbox_clip_id = None;
                    self.clipboard_drawer.lightbox_loading = false;
                    self.clipboard_drawer.lightbox_error = None;
                    self.clipboard_drawer.thumb_cache.clear();
                    self.clipboard_drawer.full_image_cache.clear();
                }
                let s = t(self.prefs.locale);
                let toast = if cleared_local && deleted_count == 0 && freed_bytes == 0 {
                    s.clip_toast_cleared.to_string()
                } else {
                    format_placeholders(
                        s.clip_toast_pruned,
                        &[
                            ("count", &deleted_count.to_string()),
                            ("bytes", &format_bytes(freed_bytes)),
                        ],
                    )
                };
                self.push_toast(toast, window, cx);
                self.bridge.send(BgCommand::LoadClipboard {
                    before_id: None,
                    kind: self.clipboard_drawer.filter_kind.clone(),
                    query: (!self.clipboard_drawer.search_query.is_empty())
                        .then(|| self.clipboard_drawer.search_query.clone()),
                    append: false,
                });
            }
            BgEvent::ClipCleanupErr { message } => {
                self.clipboard_drawer.cleanup_busy = false;
                self.clipboard_drawer.cleanup_error = Some(message.clone());
                self.push_toast(message, window, cx);
            }
            BgEvent::BlockHistoryOk {
                block_id,
                is_locked,
                entries,
            } => {
                self.history_panel.block_id = Some(block_id.clone());
                self.history_panel.is_locked_block = is_locked;
                self.history_panel.entries = entries.clone();
                if let Some(first) = entries.first() {
                    self.bridge.send(BgCommand::LoadBlockHistoryOp {
                        block_id,
                        op_id: first.op_id.clone(),
                        is_locked,
                    });
                }
            }
            BgEvent::BlockHistoryOpOk { content, is_locked } => {
                if is_locked && self.vault.is_locked() {
                    return;
                }
                let current_text = self
                    .sync
                    .block(&content.block_id)
                    .map(|b| b.draft_text.clone())
                    .unwrap_or_default();
                let historical_text = if content.is_locked {
                    match (content.mnb1_b64.as_deref(), content.mnw1_b64.as_deref()) {
                        (Some(mnb), Some(mnw)) => self
                            .vault
                            .decrypt_raw_b64(
                                &content.block_id,
                                &content.op_id,
                                &content.key_id,
                                mnb,
                                mnw,
                            )
                            .map(|z| z.as_str().to_string())
                            .unwrap_or_else(|_| t(self.prefs.locale).history_shredded.to_string()),
                        _ => t(self.prefs.locale).history_shredded.to_string(),
                    }
                } else {
                    content.content.unwrap_or_default()
                };
                self.history_panel
                    .load_comparison(content.op_id, historical_text, current_text);
            }
            BgEvent::BlockReverted { dto } => {
                let bid = dto.id.clone();
                let fx = self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::BlocksChanged {
                        upserted: vec![dto],
                        deleted_ids: vec![],
                    },
                );
                self.apply_sync_effects(fx, window, cx);
                if !self.vault.is_locked() {
                    self.decrypt_all_loaded_locked_blocks(window, cx);
                }
                self.push_toast(t(self.prefs.locale).history_toast_reverted, window, cx);
                if self.active_drawer == ActiveDrawer::History {
                    let is_locked = self.sync.block(&bid).map(|b| b.is_locked()).unwrap_or(false);
                    self.bridge.send(BgCommand::LoadBlockHistory {
                        block_id: bid,
                        is_locked,
                    });
                }
            }
            BgEvent::TrashListOk { items } => {
                self.trash_panel.items = items;
            }
            BgEvent::TrashPrepared {
                resp,
                target_block_ids,
            } => {
                self.trash_panel.set_prepared(resp, target_block_ids);
                if window.root::<gpui_kit::base::Root>().is_some() {
                    if let Some(confirm) = self.trash_panel.pending_confirm.clone() {
                        let actions = self.build_trash_panel_actions(cx);
                        let locale = self.prefs.locale;
                        window.open_alert_dialog(cx, move |_, _, cx| {
                            build_trash_confirm_alert_dialog(
                                confirm.clone(),
                                locale,
                                actions.clone(),
                                cx,
                            )
                        });
                    }
                }
            }
            BgEvent::TrashMutated { notice } => {
                self.push_toast(notice, window, cx);
                self.bridge.send(BgCommand::LoadTrash);
            }
            BgEvent::DevicesListOk { resp, raw } => {
                self.devices_panel.loading = false;
                self.devices_panel.load_error = None;
                self.devices_panel.devices_json = Some(raw);
                self.devices_panel.unclaimed_fresh = resp.unclaimed_fresh;
                self.devices_panel.space_id =
                    (!resp.space_id.is_empty()).then_some(resp.space_id);
                self.devices_panel.space_locator = resp.space_locator;
                self.devices_panel.sync_url = resp.sync_url;
                self.devices_panel.space_quota = resp.space_quota;
            }
            BgEvent::DevicePrepared { action, resp } => {
                self.devices_panel.set_prepared(action, resp);
                if window.root::<gpui_kit::base::Root>().is_some() {
                    if let Some(confirm) = self.devices_panel.pending_confirm.clone() {
                        let actions = self.build_devices_panel_actions(cx);
                        let locale = self.prefs.locale;
                        window.open_alert_dialog(cx, move |_, _, cx| {
                            build_device_confirm_alert_dialog(
                                confirm.clone(),
                                locale,
                                actions.clone(),
                                cx,
                            )
                        });
                    }
                }
            }
            BgEvent::DeviceMutated { notice } => {
                self.push_toast(notice, window, cx);
                self.bridge.send(BgCommand::LoadDevices);
                self.retry_connect(cx);
            }
            BgEvent::SyncNowOk { resp } => {
                self.sync.on_ws_frame(
                    self.sync.generation(),
                    crate::protocol::LocalWsFrame::SyncStatus {
                        state: resp.sync_state.clone(),
                        last_seq: resp.last_seq,
                        pending_ops: Some(resp.pending_ops),
                        latest_client_version: None,
                        min_client_version: None,
                        update_available: None,
                        upgrade_required: None,
                    },
                );
                self.push_toast(t(self.prefs.locale).sync_synced, window, cx);
            }
            BgEvent::PluginCatalogOk { report } => {
                let has_piclist = report.plugins.iter().any(|p| p.id == "piclist");
                let first_id = report.plugins.first().map(|p| p.id.clone());
                self.plugin_manager.apply_discovery_report(&report);
                self.sync_plugin_option_inputs(window, cx);
                if let Some(pid) = self.plugin_manager.selected_plugin_id.clone().or(first_id) {
                    self.bridge.send(BgCommand::LoadPluginOptions {
                        plugin_id: pid,
                    });
                }
                if has_piclist {
                    self.bridge.send(BgCommand::LoadPiclistConfig);
                } else if self.bridge.piclist.clear() {
                    self.measured_card_heights.borrow_mut().clear();
                }
            }
            BgEvent::PluginOptionsOk { plugin_id, raw } => {
                self.plugin_manager.apply_options_json(&plugin_id, &raw);
                self.sync_plugin_option_inputs(window, cx);
            }
            BgEvent::PluginMutated {
                notice,
                reload_catalog,
            } => {
                self.plugin_manager.saving_options = false;
                self.push_toast(notice, window, cx);
                if reload_catalog {
                    self.bridge.send(BgCommand::LoadPluginCatalog);
                } else if self
                    .plugin_manager
                    .catalog
                    .iter()
                    .any(|c| c.summary.id == "piclist")
                {
                    self.bridge.send(BgCommand::LoadPiclistConfig);
                }
            }
            BgEvent::PiclistConfigOk { config } => {
                if self.bridge.piclist.apply_config(config) {
                    self.measured_card_heights.borrow_mut().clear();
                }
            }
            BgEvent::PiclistImageLoaded {
                url,
                image,
                width,
                height,
            } => {
                self.bridge
                    .piclist
                    .store_loaded_image(url, image, width, height);
                self.measured_card_heights.borrow_mut().clear();
            }
            BgEvent::PiclistImageFailed { url, message } => {
                self.bridge.piclist.store_failed_image(url, message);
                self.measured_card_heights.borrow_mut().clear();
            }
            BgEvent::PiclistUploadFinished {
                block_id,
                placeholder,
                result,
            } => {
                self.apply_piclist_upload_outcome(&block_id, &placeholder, result, window, cx);
            }
            BgEvent::BlockedOpsOk { ops } => {
                self.blocked_ops = ops;
            }
            BgEvent::ResolveOk { conn_gen, resolved } => {
                let id = resolved.id.clone();
                let pt = self
                    .pending_resolve_plaintexts
                    .remove(&id)
                    .map(|z| z.as_str().to_string());
                let fx = self
                    .sync
                    .on_resolve_ok_with_plaintext(conn_gen, resolved, pt.clone());
                if let (Some(text), Some(&lid)) = (pt, self.id_map.get(&id)) {
                    if let Some(editor) = self.editor_pool.get(lid).cloned() {
                        editor.update(cx, |state, cx| {
                            state.set_value(text, window, cx);
                        });
                    }
                }
                self.push_toast(
                    t(self.prefs.locale).block_toast_conflict_resolved,
                    window,
                    cx,
                );
                self.apply_sync_effects(fx, window, cx);
            }
            BgEvent::WsFrame { conn_gen, frame } => {
                let should_reload_clip = self.active_drawer == ActiveDrawer::Clipboard
                    && matches!(frame, crate::protocol::LocalWsFrame::ClipChanged { .. });
                if conn_gen == self.sync.generation() {
                    if let crate::protocol::LocalWsFrame::BlocksChanged { deleted_ids, .. } = &frame {
                        if !deleted_ids.is_empty() {
                            let mut measured = self.measured_card_heights.borrow_mut();
                            let mut pending = self.pending_measured_updates.borrow_mut();
                            for id in deleted_ids {
                                measured.remove(id);
                                pending.remove(id);
                                self.plugin_output_revs.remove(id);
                            }
                        }
                    }
                }
                let fx = self.sync.on_ws_frame(conn_gen, frame);
                self.refresh_pending_offline_grace(false);
                self.apply_sync_effects(fx, window, cx);
                if should_reload_clip {
                    self.bridge.send(BgCommand::LoadClipboard {
                        before_id: None,
                        kind: self.clipboard_drawer.filter_kind.clone(),
                        query: (!self.clipboard_drawer.search_query.is_empty())
                            .then(|| self.clipboard_drawer.search_query.clone()),
                        append: false,
                    });
                }
            }
            BgEvent::WsDisconnected { conn_gen, reason } => {
                if conn_gen == self.sync.generation() {
                    self.sync.on_daemon_disconnected();
                    self.connected_port = None;
                    self.offline_guidance = Some(SharedString::from(reason));
                    self.status_note = SharedString::from(t(self.prefs.locale).sync_disconnected);
                }
            }
            BgEvent::BiometricStatus {
                availability,
                enrolled,
            } => {
                self.bridge.vault_panel.availability = availability;
                self.bridge.vault_panel.enrolled = enrolled;
                if self.bridge.vault_panel.availability.available && !enrolled {
                    self.bridge.vault_panel.enroll_on_passphrase_unlock = true;
                }
            }
            BgEvent::BiometricUnlockResult {
                auth_req_id,
                result,
            } => {
                if self.bridge.vault_panel.auth_in_flight != Some(auth_req_id)
                    || !self.vault.is_locked()
                {
                    return;
                }
                self.bridge.vault_panel.auth_in_flight = None;
                match result {
                    Ok(record) => match self.vault.unlock_with_pass_key(&record) {
                        Ok(_vault_gen) => {
                            self.sync.set_vault_unlocked(true);
                            self.decrypt_all_loaded_locked_blocks(window, cx);
                            self.bridge.vault_panel.open = false;
                            if self.active_modal == ActiveModal::VaultDialog {
                                self.active_modal = ActiveModal::None;
                            }
                            self.bridge.vault_panel.error_message = None;
                            self.bridge.vault_panel.info_message = None;
                            self.clear_vault_passphrase_input(window, cx);
                            self.status_note =
                                SharedString::from(t(self.prefs.locale).vault_toast_unlocked);
                            self.run_pending_after_vault_unlock(window, cx);
                        }
                        Err(err) if err.code() == ErrorCode::AuthRequired => {
                            self.bridge.send(BgCommand::BiometricUnenroll);
                            self.bridge.vault_panel.enrolled = false;
                            self.bridge.vault_panel.open = true;
                            self.active_modal = ActiveModal::VaultDialog;
                            self.bridge.vault_panel.info_message = None;
                            self.bridge.vault_panel.error_message =
                                Some(t(self.prefs.locale).vault_passphrase_changed.to_string());
                        }
                        Err(err) => {
                            self.bridge.vault_panel.open = true;
                            self.active_modal = ActiveModal::VaultDialog;
                            self.bridge.vault_panel.info_message = None;
                            self.bridge.vault_panel.error_message = Some(err.message().to_string());
                        }
                    },
                    Err(err) => {
                        match &err {
                            crate::vault_biometric::BiometricAuthError::CorruptRecord
                            | crate::vault_biometric::BiometricAuthError::NotEnrolled => {
                                self.bridge.send(BgCommand::BiometricUnenroll);
                                self.bridge.vault_panel.enrolled = false;
                            }
                            _ => {}
                        }
                        self.bridge.vault_panel.open = true;
                        self.active_modal = ActiveModal::VaultDialog;
                        self.bridge.vault_panel.info_message = None;
                        self.bridge.vault_panel.error_message =
                            Some(err.localized_message(self.prefs.locale));
                    }
                }
            }
            BgEvent::BiometricEnrollResult { result } => match result {
                Ok(()) => {
                    self.bridge.vault_panel.enrolled = true;
                    self.bridge.vault_panel.error_message = None;
                    self.bridge.vault_panel.info_message =
                        Some(t(self.prefs.locale).vault_touch_id_enabled.to_string());
                }
                Err(err) => {
                    self.bridge.vault_panel.info_message = None;
                    self.bridge.vault_panel.error_message =
                        Some(err.localized_message(self.prefs.locale));
                }
            },
            BgEvent::BiometricUnenrollResult { result } => match result {
                Ok(()) => {
                    self.bridge.vault_panel.enrolled = false;
                    self.bridge.vault_panel.info_message = None;
                }
                Err(err) => {
                    self.bridge.vault_panel.info_message = None;
                    self.bridge.vault_panel.error_message =
                        Some(err.localized_message(self.prefs.locale));
                }
            },
            BgEvent::StatusNotice(msg) => {
                if self.devices_panel.loading
                    && (msg.contains("拉取设备列表失败") || msg.contains("Failed loading devices"))
                {
                    self.devices_panel.loading = false;
                    self.devices_panel.load_error = Some(msg.clone());
                }
                self.status_note = SharedString::from(msg);
            }
        }
    }

    fn apply_sync_effects(
        &mut self,
        effects: Vec<crate::sync_engine::SyncEffect>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::sync_engine::SyncEffect;
        for effect in effects {
            match effect {
                SyncEffect::UpdateCleanEditor { block_id, content } => {
                    if let Some(&lid) = self.id_map.get(&block_id) {
                        if let Some(editor) = self.editor_pool.get(lid).cloned() {
                            editor.update(cx, |state, cx| {
                                state.set_value(content, window, cx);
                            });
                        }
                    }
                }
                SyncEffect::LockedBlockUpdated { block_id } => {
                    if !self.vault.is_locked() {
                        if let Some(dto) = self.sync.block(&block_id).map(|e| e.confirmed.clone()) {
                            if let Ok(pt) = self.vault.decrypt_block_dto(&dto) {
                                let text = pt.as_str().to_string();
                                if self.sync.set_unlocked_tier2_plaintext(&block_id, text.clone()) {
                                    if let Some(&lid) = self.id_map.get(&block_id) {
                                        if let Some(editor) = self.editor_pool.get(lid).cloned() {
                                            editor.update(cx, |state, cx| {
                                                state.set_value(text, window, cx);
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                SyncEffect::VaultHeaderUpdated { header } => {
                    self.vault.update_vault_header(header);
                }
                SyncEffect::ConflictDetected { block_id: _ } => {
                    self.status_note = SharedString::from(t(self.prefs.locale).conflict_title);
                }
                SyncEffect::FetchBlockSnapshot { block_id: _ } => {
                    if let Some(buf_id) = self.sync.active_buffer_id().map(ToOwned::to_owned) {
                        let (conn_gen, req_seq) = self.sync.begin_buffer_load(buf_id.clone());
                        self.bridge.send(BgCommand::LoadBuffer {
                            conn_gen,
                            buffer_id: buf_id,
                            req_seq,
                        });
                    }
                }
                SyncEffect::RefreshActiveBuffer { buffer_id } => {
                    let (conn_gen, req_seq) = self.sync.begin_buffer_load(buffer_id.clone());
                    self.bridge.send(BgCommand::LoadBuffer {
                        conn_gen,
                        buffer_id,
                        req_seq,
                    });
                }
                SyncEffect::ReadyToSave { block_id } => {
                    self.dispatch_save_for_block(&block_id);
                }
                SyncEffect::AlertBanner {
                    code,
                    message,
                    details,
                } => {
                    if code == "CLIENT_UPGRADE_REQUIRED" {
                        self.sync.mark_upgrade_required(None);
                    }
                    if let Some(banner) =
                        AlertBannerState::from_effect(code, message, details, self.prefs.locale)
                    {
                        self.alert_banner = Some(banner);
                    }
                }
            }
        }
        if self.find_bar.open && !self.find_bar.query.is_empty() {
            self.recompute_find_matches();
        }
    }

    pub fn retry_connect(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        let (new_gen, _fx) = self.sync.on_daemon_reconnected();
        self.offline_guidance = None;
        self.fresh_onboarding = false;
        self.bridge.send(BgCommand::ConnectAndBootstrap {
            conn_gen: new_gen,
            try_autostart: self.autostart_daemon,
        });
        self.bridge.send(BgCommand::BiometricProbe);
        self.bridge.send(BgCommand::LoadPluginCatalog);
        cx.notify();
    }

    pub fn switch_buffer(&mut self, buffer_id: String, cx: &mut Context<Self>) {
        self.note_activity();
        self.flush_dirty_blocks();
        let (conn_gen, req_seq) = self.sync.begin_buffer_load(buffer_id.clone());
        self.editor_pool.clear();
        self.focused_block_id = None;
        self.clear_overflow_menu_state();
        self.pending_plugin_invoke = None;
        self.sidebar_menu_buffer_id = None;
        self.overflow_anchor_bounds.borrow_mut().clear();
        self.measured_card_heights.borrow_mut().clear();
        self.pending_measured_updates.borrow_mut().clear();
        self.pending_scroll_reset_buffer_id = Some(buffer_id.clone());
        self.reader_anchor_idx = 0;
        self.reader_plugin_output = None;
        self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.bridge.send(BgCommand::LoadBuffer {
            conn_gen,
            buffer_id,
            req_seq,
        });
        cx.notify();
    }

    pub fn create_new_block(&mut self, cx: &mut Context<Self>) {
        let after_id = self.focused_block_id.clone();
        self.create_new_block_after(after_id, cx);
    }

    pub fn create_new_block_with_lang(&mut self, lang: &str, cx: &mut Context<Self>) {
        let after_id = self.focused_block_id.clone();
        self.note_activity();
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        self.new_block_menu_open = false;
        if let Some(buf_id) = self.sync.active_buffer_id().map(ToOwned::to_owned) {
            self.bridge.send(BgCommand::CreateBlock {
                buffer_id: buf_id,
                lang: lang.to_string(),
                after_id,
                focus_after: true,
            });
            cx.notify();
        }
    }

    pub fn create_new_block_after(&mut self, after_id: Option<String>, cx: &mut Context<Self>) {
        self.note_activity();
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        self.new_block_menu_open = false;
        if let Some(buf_id) = self.sync.active_buffer_id().map(ToOwned::to_owned) {
            self.bridge.send(BgCommand::CreateBlock {
                buffer_id: buf_id,
                lang: "markdown".to_string(),
                after_id,
                focus_after: true,
            });
            cx.notify();
        }
    }

    pub fn blur_focused_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = false;
        if let Some(prev_id) = self.focused_block_id.take() {
            if self.pending_debounces.remove(&prev_id).is_some() {
                self.dispatch_save_for_block(&prev_id);
            }
            changed = true;
        }
        if self.clear_overflow_menu_state() {
            changed = true;
        }
        if self.sidebar_menu_buffer_id.take().is_some() {
            changed = true;
        }
        if changed {
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    pub fn flush_dirty_blocks(&mut self) {
        self.pending_debounces.clear();
        let vault_unlocked = !self.vault.is_locked();
        let ids: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| e.can_auto_save_with_vault(vault_unlocked))
            .map(|e| e.confirmed.id.clone())
            .collect();
        for id in ids {
            self.dispatch_save_for_block(&id);
        }
    }

    fn clear_overflow_menu_state(&mut self) -> bool {
        let was_open = self.overflow_menu_block_id.take().is_some();
        let was_nb_open = std::mem::replace(&mut self.new_block_menu_open, false);
        self.overflow_menu_open_scroll_y = None;
        self.overflow_plugins_submenu_open = false;
        self.overflow_plugin_filter_query.clear();
        *self.overflow_menu_bounds.borrow_mut() = None;
        *self.overflow_plugins_trigger_bounds.borrow_mut() = None;
        *self.overflow_plugins_submenu_bounds.borrow_mut() = None;
        was_open || was_nb_open
    }

    fn dismiss_menus(&mut self) -> bool {
        let mut changed = false;
        if self.clear_overflow_menu_state() {
            changed = true;
        }
        if self.sidebar_menu_buffer_id.take().is_some() {
            changed = true;
        }
        if self.new_block_menu_open {
            self.new_block_menu_open = false;
            changed = true;
        }
        changed
    }

    fn effective_view_mode(&self, entry: &BlockSyncEntry) -> BlockViewMode {
        if entry.is_locked() || !supports_rich_view_mode(&entry.confirmed.lang) {
            return BlockViewMode::Source;
        }
        *self
            .view_modes
            .get(&entry.confirmed.id)
            .unwrap_or(&BlockViewMode::Source)
    }

    pub fn focus_block(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<gpui_kit::component::input::EditorState>> {
        self.note_activity();
        let dismissed = self.dismiss_menus();
        // Flush previously focused dirty block on blur.
        if let Some(prev_id) = self.focused_block_id.clone() {
            if prev_id != block_id && self.pending_debounces.remove(&prev_id).is_some() {
                self.dispatch_save_for_block(&prev_id);
            }
        }
        let (lang, draft_text, is_preview_mode) = {
            let Some(entry) = self.sync.block(block_id) else {
                if dismissed {
                    cx.notify();
                }
                return None;
            };
            if entry.is_locked() && self.vault.is_locked() {
                if dismissed {
                    cx.notify();
                }
                return None;
            }
            (
                leak_or_static_lang(&entry.confirmed.lang),
                entry.draft_text.clone(),
                self.effective_view_mode(entry) == BlockViewMode::Preview,
            )
        };
        if is_preview_mode {
            self.focused_block_id = Some(block_id.to_string());
            self.focus_handle.focus(window, cx);
            cx.notify();
            return None;
        }
        self.last_draft_lens
            .insert(block_id.to_string(), draft_text.chars().count());
        let lid = self.local_id_for(block_id);
        let record = BlockRecord::new(lid, lang, draft_text, BlockViewMode::Source);
        let view_entity = cx.entity().clone();
        let blk_id_owned = block_id.to_string();

        let editor = self.editor_pool.ensure_editor_with_placeholder(
            &record,
            block_editor_placeholder(self.prefs.locale),
            window,
            cx,
            |editor_entity: &Entity<gpui_kit::component::input::EditorState>,
             app: &mut App|
             -> Subscription {
                let target_id = blk_id_owned.clone();
                let weak_view = view_entity.downgrade();
                app.subscribe(editor_entity, move |editor, event: &InputEvent, app| {
                    if matches!(event, InputEvent::Change) {
                        if editor.read(app).is_composing() {
                            let _ = weak_view.update(app, |view, cx| {
                                view.pending_scroll_caret_into_view = true;
                                cx.notify();
                            });
                            return;
                        }
                        let new_text = editor.read(app).value().to_string();
                        let _ = weak_view.update(app, |view, cx| {
                            view.note_activity();
                            view.on_editor_text_changed(&target_id, new_text);
                            cx.notify();
                        });
                    }
                })
            },
        );

        // Enforce capacity-16 LRU eviction without dropping dirty/focused editors.
        let flush_ids: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(Vec::new());
        {
            let reverse_map = &self.reverse_id_map;
            let sync_ref = &self.sync;
            self.editor_pool.evict_lru_with(Some(lid), cx, |cand_lid, _| {
                if let Some(bid) = reverse_map.get(&cand_lid) {
                    if sync_ref.block(bid).is_some_and(|e| e.is_dirty()) {
                        flush_ids.borrow_mut().push(bid.clone());
                        return true;
                    }
                }
                false
            });
        }
        for bid in flush_ids.into_inner() {
            self.dispatch_save_for_block(&bid);
        }

        self.focused_block_id = Some(block_id.to_string());
        editor.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        Some(editor)
    }

    fn on_editor_text_changed(&mut self, block_id: &str, new_text: String) {
        self.pending_scroll_caret_into_view = true;
        let new_chars = new_text.chars().count();
        let prev_chars = self.last_draft_lens.insert(block_id.to_string(), new_chars).unwrap_or(0);
        let delta = new_chars.abs_diff(prev_chars);
        let byte_len = new_text.len();

        let is_tier1 = self
            .sync
            .block(block_id)
            .is_some_and(|b| !b.is_locked());
        if is_tier1
            && delta >= 10
            && !self.dismissed_secret_blocks.contains(block_id)
            && detect_secret_pattern_fast(&new_text).is_some()
        {
            self.secret_nudge_block_id = Some(block_id.to_string());
        }

        if self.sync.on_local_edit(block_id, new_text) {
            let delay_ms = if byte_len > LARGE_BLOCK_BYTES {
                DEBOUNCE_LARGE_MS
            } else if delta >= 12 {
                DEBOUNCE_PASTE_MS
            } else {
                DEBOUNCE_NORMAL_MS
            };
            self.pending_debounces.insert(
                block_id.to_string(),
                Instant::now() + Duration::from_millis(delay_ms),
            );
        }
    }

    fn resolve_conflict_merge(&mut self, block_id: &str, merged: String, cx: &mut Context<Self>) {
        self.note_activity();
        if let Some(entry) = self.sync.block(block_id).cloned() {
            let request = if entry.is_locked() {
                match self
                    .vault
                    .seal_resolve_tier2_fork(block_id, entry.confirmed.head_op_ids.clone(), &merged)
                {
                    Ok(req) => {
                        self.pending_resolve_plaintexts
                            .insert(block_id.to_string(), Zeroizing::new(merged));
                        req
                    }
                    Err(err) => {
                        self.status_note = SharedString::from(err.message().to_string());
                        cx.notify();
                        return;
                    }
                }
            } else {
                ResolveBlockRequest {
                    expected_heads: entry.confirmed.head_op_ids.clone(),
                    content: Some(merged),
                    keep_op_id: None,
                    op_id: None,
                    key_id: None,
                    mnb1_b64: None,
                    mnw1_b64: None,
                }
            };
            self.bridge.send(BgCommand::ResolveBlock {
                conn_gen: self.sync.generation(),
                block_id: block_id.to_string(),
                request,
            });
            cx.notify();
        }
    }

    fn recompute_find_matches(&mut self) {
        let locked_vault = self.vault.is_locked();
        let pairs: Vec<(String, String)> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| !(e.is_locked() && locked_vault))
            .map(|e| (e.confirmed.id.clone(), e.draft_text.clone()))
            .collect();
        self.find_bar
            .recompute(pairs.iter().map(|(id, t)| (id.as_str(), t.as_str())));
    }

    fn jump_find_match(&mut self, forward: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if self.find_bar.matches.is_empty() {
            self.recompute_find_matches();
        }
        let target = if forward {
            self.find_bar.step_next().cloned()
        } else {
            self.find_bar.step_prev().cloned()
        };
        if let Some(m) = target {
            // If the hit block is in pure Preview mode, switch to Split so the match is visible
            // without losing the preview context, while NEVER stealing focus away from find_input.
            if self.view_modes.get(&m.block_id).copied() == Some(BlockViewMode::Preview) {
                self.view_modes.insert(m.block_id.clone(), BlockViewMode::Split);
            }
            self.scroll_to_block(&m.block_id);
            if let Some(&lid) = self.id_map.get(&m.block_id) {
                if let Some(editor) = self.editor_pool.get(lid).cloned() {
                    editor.update(cx, |state, cx| {
                        state.set_selections(vec![(m.byte_start..m.byte_end, false)], cx);
                    });
                }
            }
        }
        cx.notify();
    }

    fn replace_all_find_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_bar.query.is_empty() {
            return;
        }
        let query = self.find_bar.query.clone();
        let rep = self.find_bar.replace_text.clone();
        let case_sensitive = self.find_bar.case_sensitive;
        let locked_vault = self.vault.is_locked();
        let candidates: Vec<(String, String)> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| !(e.is_locked() && locked_vault))
            .map(|e| (e.confirmed.id.clone(), e.draft_text.clone()))
            .collect();

        let mut total_replaced = 0usize;
        for (bid, text) in candidates {
            let (new_text, count) = replace_occurrences(&text, &query, &rep, case_sensitive);
            if count > 0 {
                total_replaced += count;
                if self.sync.on_local_edit(&bid, new_text.clone()) {
                    if let Some(&lid) = self.id_map.get(&bid) {
                        if let Some(editor) = self.editor_pool.get(lid).cloned() {
                            editor.update(cx, |state, cx| {
                                state.set_value(new_text, window, cx);
                            });
                        }
                    }
                    self.dispatch_save_for_block(&bid);
                }
            }
        }
        self.recompute_find_matches();
        self.push_toast(
            format_count(t(self.prefs.locale).find_toast_replaced, total_replaced),
            window,
            cx,
        );
        cx.notify();
    }

    fn lock_block_by_id(&mut self, block_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.sync.block(block_id).cloned() else {
            return;
        };
        if entry.is_locked() {
            return;
        }
        if !self.vault.has_vault_header() || self.vault.is_locked() {
            self.open_vault_panel(window, cx);
            return;
        }
        match self.vault.seal_lock_tier1_block(
            block_id,
            entry.confirmed.head_op_ids.clone(),
            &entry.draft_text,
            None,
        ) {
            Ok(req) => {
                self.dismissed_secret_blocks.insert(block_id.to_string());
                if self.secret_nudge_block_id.as_deref() == Some(block_id) {
                    self.secret_nudge_block_id = None;
                }
                self.bridge.send(BgCommand::LockBlock {
                    block_id: block_id.to_string(),
                    request: req,
                });
            }
            Err(err) => self.push_toast(err.message().to_string(), window, cx),
        }
    }

    fn unlock_block_to_tier1(&mut self, block_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.sync.block(block_id).cloned() else {
            return;
        };
        if !entry.is_locked() {
            return;
        }
        if self.vault.is_locked() {
            self.open_vault_panel(window, cx);
            return;
        }
        let req = UnlockBlockRequest {
            expected_heads: entry.confirmed.head_op_ids.clone(),
            content: entry.draft_text,
            lang: Some(entry.confirmed.lang),
            shred_old_key: false,
        };
        self.bridge.send(BgCommand::UnlockBlock {
            block_id: block_id.to_string(),
            request: req,
        });
    }

    fn focus_adjacent_block(&mut self, dir: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ordered: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .map(|e| e.confirmed.id.clone())
            .collect();
        if ordered.is_empty() {
            return;
        }
        let target_idx = match self
            .focused_block_id
            .as_deref()
            .and_then(|id| ordered.iter().position(|x| x == id))
        {
            Some(cur) => {
                let next = (cur as isize + dir).clamp(0, (ordered.len() - 1) as isize) as usize;
                next
            }
            None => 0,
        };
        let target_id = ordered[target_idx].clone();
        self.scroll_to_block(&target_id);
        let _ = self.focus_block(&target_id, window, cx);
    }

    fn move_block_relative(&mut self, block_id: &str, dir: isize) {
        let ordered: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .map(|e| e.confirmed.id.clone())
            .collect();
        let Some(idx) = ordered.iter().position(|id| id == block_id) else {
            return;
        };
        if dir < 0 && idx > 0 {
            let before_id = Some(ordered[idx - 1].clone());
            self.bridge.send(BgCommand::MoveBlock {
                block_id: block_id.to_string(),
                after_id: None,
                before_id,
            });
        } else if dir > 0 && idx + 1 < ordered.len() {
            let after_id = Some(ordered[idx + 1].clone());
            self.bridge.send(BgCommand::MoveBlock {
                block_id: block_id.to_string(),
                after_id,
                before_id: None,
            });
        }
    }

    fn target_block_for_palette(&self) -> Option<&BlockSyncEntry> {
        self.focused_block_id
            .as_deref()
            .and_then(|id| self.sync.block(id))
            .or_else(|| self.sync.ordered_blocks().first().copied())
    }

    fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.recording_hotkey_slot = None;
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        let target_entry = self.target_block_for_palette();
        let focused_lang = target_entry.map(|e| e.confirmed.lang.as_str());
        let focused_locked = target_entry.is_some_and(|e| e.is_locked());
        self.command_palette.entries = build_command_palette_entries(
            self.prefs.locale,
            focused_lang,
            focused_locked,
            !self.vault.is_locked(),
            &self.plugin_manager.catalog,
        );
        self.command_palette.query.clear();
        self.command_palette.selected_index = 0;
        self.command_palette.clamp_selection();
        self.cmd_palette_input
            .update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        self.active_modal = ActiveModal::CommandPalette;
        cx.notify();
    }

    fn open_buffer_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.recording_hotkey_slot = None;
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        self.buffer_switcher.query.clear();
        let active_id = self.sync.active_buffer_id().map(str::to_string);
        let ranked = self.buffer_switcher.rank_buffers(self.sync.buffers());
        self.buffer_switcher.selected_index = active_id
            .as_deref()
            .and_then(|aid| ranked.iter().position(|(_, b)| b.id == aid))
            .unwrap_or(0);
        self.buffer_switcher_input
            .update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        self.active_modal = ActiveModal::BufferSwitcher;
        cx.notify();
    }

    fn restore_editor_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bid) = self.focused_block_id.clone() {
            if self
                .sync
                .block(&bid)
                .is_some_and(|e| self.effective_view_mode(e) == BlockViewMode::Preview)
            {
                self.focus_handle.focus(window, cx);
                return;
            }
            if let Some(&lid) = self.id_map.get(&bid) {
                if let Some(ed) = self.editor_pool.get(lid).cloned() {
                    ed.update(cx, |st, cx| st.focus(window, cx));
                    return;
                }
            }
        }
        self.focus_handle.focus(window, cx);
    }

    fn sync_plugin_option_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.plugin_option_inputs.clear();
        self.plugin_secret_inputs.clear();
        let Some(item) = self.plugin_manager.selected_plugin().cloned() else {
            return;
        };
        let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
        for opt in &item.options {
            match opt.kind {
                crate::workbench_panels::PluginOptionKind::String
                | crate::workbench_panels::PluginOptionKind::Number => {
                    let initial = self
                        .plugin_manager
                        .draft_values
                        .get(&opt.key)
                        .or_else(|| item.effective_values.get(&opt.key))
                        .or(opt.default_value.as_ref())
                        .map(|v| match v {
                            serde_json::Value::String(s) => s.clone(),
                            serde_json::Value::Null => String::new(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default();
                    let (_, _, placeholder) = crate::workbench_panels::localized_plugin_option_meta(
                        &item.summary.id,
                        opt,
                        is_zh,
                    );
                    let inp = cx.new(|cx| {
                        let mut st = InputState::new(window, cx).placeholder(placeholder);
                        if !initial.is_empty() {
                            st.set_value(initial, window, cx);
                        }
                        st
                    });
                    self.plugin_option_inputs.insert(opt.key.clone(), inp);
                }
                crate::workbench_panels::PluginOptionKind::Secret => {
                    let placeholder = t(self.prefs.locale).plugins_secret_placeholder;
                    let inp = cx.new(|cx| {
                        InputState::new(window, cx)
                            .masked(true)
                            .placeholder(placeholder)
                    });
                    self.plugin_secret_inputs.insert(opt.key.clone(), inp);
                }
                crate::workbench_panels::PluginOptionKind::Boolean => {}
            }
        }
    }

    fn execute_command_palette_action(
        &mut self,
        act: CommandPaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_modal = ActiveModal::None;
        match act {
            CommandPaletteAction::NewBlock => self.create_new_block(cx),
            CommandPaletteAction::NewBuffer => self.open_new_buffer_modal(window, cx),
            CommandPaletteAction::OpenBufferSwitcher => self.open_buffer_switcher(window, cx),
            CommandPaletteAction::ToggleFindBar => self.toggle_find_bar_action(window, cx),
            CommandPaletteAction::ToggleSidebar => {
                self.sidebar_open = !self.sidebar_open;
                self.prefs.sidebar_collapsed = !self.sidebar_open;
                self.prefs.save();
            }
            CommandPaletteAction::ToggleClipboard => self.open_drawer(ActiveDrawer::Clipboard, cx),
            CommandPaletteAction::OpenHistory => self.open_drawer(ActiveDrawer::History, cx),
            CommandPaletteAction::OpenTrash => self.open_drawer(ActiveDrawer::Trash, cx),
            CommandPaletteAction::OpenDevices => self.open_drawer(ActiveDrawer::DevicesAndSpace, cx),
            CommandPaletteAction::OpenPlugins => self.open_plugins_modal(cx),
            CommandPaletteAction::OpenShortcuts => {
                self.active_modal = ActiveModal::Shortcuts;
            }
            CommandPaletteAction::ToggleVault => {
                if !self.vault.is_locked() {
                    let _ = self.hide_or_lock_atomic(window, cx);
                } else {
                    self.open_vault_panel(window, cx);
                }
            }
            CommandPaletteAction::FormatFocusedBlock => {
                if let Some(bid) = self.focused_block_id.clone() {
                    self.format_any_block_in_memory(&bid, window, cx);
                }
            }
            CommandPaletteAction::CopyFocusedBlock => {
                if let Some(bid) = self.focused_block_id.clone() {
                    if let Some(entry) = self.sync.block(&bid) {
                        if !(entry.is_locked() && self.vault.is_locked()) {
                            cx.write_to_clipboard(ClipboardItem::new_string(entry.draft_text.clone()));
                            self.push_toast(t(self.prefs.locale).block_toast_copied, window, cx);
                        }
                    }
                }
            }
            CommandPaletteAction::CycleViewMode => {
                self.set_or_cycle_focused_block_view_mode(None, false, window, cx);
            }
            CommandPaletteAction::ToggleBlockSplitMode => {
                self.set_or_cycle_focused_block_view_mode(None, true, window, cx);
            }
            CommandPaletteAction::SetBlockModeSource => {
                self.set_or_cycle_focused_block_view_mode(
                    Some(BlockViewMode::Source),
                    false,
                    window,
                    cx,
                );
            }
            CommandPaletteAction::SetBlockModeSplit => {
                self.set_or_cycle_focused_block_view_mode(
                    Some(BlockViewMode::Split),
                    false,
                    window,
                    cx,
                );
            }
            CommandPaletteAction::SetBlockModePreview => {
                self.set_or_cycle_focused_block_view_mode(
                    Some(BlockViewMode::Preview),
                    false,
                    window,
                    cx,
                );
            }
            CommandPaletteAction::ToggleReaderMode => {
                self.toggle_reader_mode(window, cx);
            }
            CommandPaletteAction::ToggleQuickCapture => {
                if let Some(ref tx) = self.shell_cmd_tx {
                    let _ = tx.send(ShellCommand::ToggleQuickCapture);
                } else {
                    self.open_quick_capture_from_shell(false, window, cx);
                }
            }
            CommandPaletteAction::AddSelectionToDefaultBuffer => {
                self.add_selection_to_default_buffer(window, cx);
            }
            CommandPaletteAction::OpenLanguagePicker => {
                if let Some(bid) = self.focused_block_id.clone() {
                    self.active_modal = ActiveModal::LanguagePicker { block_id: bid };
                }
            }
            CommandPaletteAction::TriggerSyncNow => {
                self.bridge.send(BgCommand::SyncNow);
            }
            CommandPaletteAction::SwitchTheme(pref) => {
                self.apply_theme_pref(pref, window, cx);
            }
            CommandPaletteAction::SwitchPalette(palette) => {
                self.apply_palette_pref(palette, window, cx);
            }
            CommandPaletteAction::ToggleLocale => {
                let next = match self.prefs.locale {
                    Locale::ZhCn => Locale::En,
                    Locale::En => Locale::ZhCn,
                };
                self.apply_locale_pref(next, window, cx);
            }
            CommandPaletteAction::ToggleVimMode => {
                let next = !self.prefs.vim_enabled;
                self.prefs.vim_enabled = next;
                self.prefs.save();
                self.vim.set_enabled(next);
            }
            CommandPaletteAction::InvokePlugin {
                plugin_id,
                slot,
                action_id,
                requires_vault,
            } => {
                let target_bid = self
                    .target_block_for_palette()
                    .map(|e| e.confirmed.id.clone());
                if let Some(bid) = target_bid {
                    self.invoke_plugin_for_block(
                        &bid,
                        &plugin_id,
                        slot,
                        &action_id,
                        requires_vault,
                        window,
                        cx,
                    );
                } else if slot == PluginSlot::Command && !requires_vault {
                    self.bridge.send(BgCommand::InvokeTier1Plugin {
                        plugin_id,
                        block_id: None,
                        slot,
                        action: action_id,
                        content: None,
                        lang: None,
                        expected_heads: Vec::new(),
                    });
                }
            }
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn invoke_plugin_for_block(
        &mut self,
        block_id: &str,
        plugin_id: &str,
        slot: PluginSlot,
        action_id: &str,
        _requires_vault: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.sync.block(block_id).cloned() else {
            return;
        };
        if entry.is_locked() {
            if self.vault.is_locked() {
                self.open_vault_panel(window, cx);
                return;
            }
            let _ = self.run_tier2_plugin_on_block(block_id, plugin_id, slot, action_id, cx);
        } else {
            if entry.is_dirty() && entry.in_flight.is_none() {
                self.pending_debounces.remove(block_id);
                self.dispatch_save_for_block(block_id);
            }
            let after_flush = self.sync.block(block_id).cloned().unwrap_or(entry);
            if after_flush.in_flight.is_some() {
                self.pending_plugin_invoke = Some(PendingPluginInvoke {
                    block_id: block_id.to_string(),
                    plugin_id: plugin_id.to_string(),
                    slot,
                    action_id: action_id.to_string(),
                });
                return;
            }
            self.bridge.send(BgCommand::InvokeTier1Plugin {
                plugin_id: plugin_id.to_string(),
                block_id: Some(block_id.to_string()),
                slot,
                action: action_id.to_string(),
                content: Some(after_flush.draft_text),
                lang: Some(after_flush.confirmed.lang),
                expected_heads: after_flush.confirmed.head_op_ids,
            });
        }
    }

    fn apply_theme_pref(&mut self, pref: ThemePreference, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.theme = pref;
        self.prefs.save();
        apply_desktop_theme(pref, self.prefs.palette, Some(window), cx);
        cx.notify();
    }

    fn apply_palette_pref(&mut self, palette: ThemePalette, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.palette = palette;
        self.prefs.save();
        apply_desktop_theme(self.prefs.theme, palette, Some(window), cx);
        cx.notify();
    }

    fn apply_locale_pref(&mut self, locale: Locale, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.locale = locale;
        self.prefs.save();
        self.bridge.set_locale(locale);
        #[cfg(target_os = "macos")]
        crate::macos_shell::set_tray_locale(locale);
        self.clipboard_drawer.locale = locale;
        self.history_panel.locale = locale;
        self.trash_panel.locale = locale;
        self.devices_panel.locale = locale;
        self.plugin_manager.locale = locale;
        let s = t(locale);
        self.bridge
            .vault_passphrase_input
            .update(cx, |st, cx| st.set_placeholder(s.vault_pass_placeholder, window, cx));
        self.cmd_palette_input
            .update(cx, |st, cx| st.set_placeholder(s.cmd_filter_placeholder, window, cx));
        self.quick_capture_input
            .update(cx, |st, cx| st.set_placeholder(s.quick_capture_placeholder, window, cx));
        self.default_buffer_pref_input.update(cx, |st, cx| {
            st.set_placeholder(s.prefs_default_buffer_placeholder, window, cx)
        });
        self.buffer_switcher_input
            .update(cx, |st, cx| st.set_placeholder(s.sidebar_filter_placeholder, window, cx));
        self.buffer_name_input
            .update(cx, |st, cx| st.set_placeholder(s.sidebar_new_placeholder, window, cx));
        self.find_input
            .update(cx, |st, cx| st.set_placeholder(s.find_placeholder, window, cx));
        self.replace_input
            .update(cx, |st, cx| st.set_placeholder(s.find_replace_placeholder, window, cx));
        self.clip_search_input
            .update(cx, |st, cx| st.set_placeholder(s.clip_search_placeholder, window, cx));
        self.vault_new_pass_input
            .update(cx, |st, cx| st.set_placeholder(s.vault_new_pass_label, window, cx));
        self.vault_confirm_pass_input
            .update(cx, |st, cx| st.set_placeholder(s.vault_confirm_pass_label, window, cx));
        self.vault_recovery_input
            .update(cx, |st, cx| st.set_placeholder(s.vault_words_placeholder, window, cx));
        self.device_invite_input
            .update(cx, |st, cx| st.set_placeholder(s.onboard_invite_placeholder, window, cx));
        self.device_name_input
            .update(cx, |st, cx| st.set_placeholder(s.devices_name_placeholder, window, cx));
        self.device_pairing_input
            .update(cx, |st, cx| st.set_placeholder(s.onboard_pair_placeholder, window, cx));
        self.device_locator_input
            .update(cx, |st, cx| st.set_placeholder(s.onboard_locator_placeholder, window, cx));
        self.device_recovery_input
            .update(cx, |st, cx| st.set_placeholder(s.onboard_words_placeholder, window, cx));
        self.plugin_search_input
            .update(cx, |st, cx| st.set_placeholder(s.plugins_filter_placeholder, window, cx));
        self.overflow_plugin_filter_input
            .update(cx, |st, cx| {
                st.set_placeholder(s.block_plugins_filter_placeholder, window, cx)
            });
        self.sync_plugin_option_inputs(window, cx);
        self.editor_pool
            .set_all_placeholders(block_editor_placeholder(locale), window, cx);
        cx.notify();
    }

    fn toggle_find_bar_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        if !self.find_bar.open {
            self.find_bar.open = true;
            self.recompute_find_matches();
        }
        self.find_input.update(cx, |state, cx| {
            state.focus(window, cx);
            let len = state.value().len();
            if len > 0 {
                state.set_selections(vec![(0..len, false)], cx);
            }
        });
        cx.notify();
    }

    fn open_new_buffer_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        self.buffer_name_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        self.active_modal = ActiveModal::NewBuffer;
        cx.notify();
    }

    fn submit_buffer_name_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let val = self.buffer_name_input.read(cx).value().trim().to_string();
        if val.is_empty() {
            return;
        }
        match &self.active_modal {
            ActiveModal::NewBuffer => {
                self.bridge.send(BgCommand::CreateBuffer { name: val });
            }
            ActiveModal::RenameBuffer { buffer_id, .. } => {
                self.bridge.send(BgCommand::PatchBuffer {
                    buffer_id: buffer_id.clone(),
                    request: PatchBufferRequest {
                        name: Some(val),
                        before_id: None,
                        after_id: None,
                    },
                });
            }
            _ => {}
        }
        self.active_modal = ActiveModal::None;
        let _ = window;
        cx.notify();
    }

    fn open_plugins_modal(&mut self, cx: &mut Context<Self>) {
        self.recording_hotkey_slot = None;
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        self.active_modal = ActiveModal::PluginsManager;
        self.bridge.send(BgCommand::LoadPluginCatalog);
        cx.notify();
    }

    pub fn recording_hotkey_slot(&self) -> Option<GlobalHotkeySlot> {
        self.recording_hotkey_slot
    }

    pub fn begin_or_toggle_hotkey_recording(
        &mut self,
        slot: GlobalHotkeySlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        if self.recording_hotkey_slot == Some(slot) {
            self.recording_hotkey_slot = None;
        } else {
            self.recording_hotkey_slot = Some(slot);
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub fn set_global_hotkey_binding(
        &mut self,
        slot: GlobalHotkeySlot,
        binding: GlobalHotkeyBinding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), GlobalHotkeyError> {
        let s = t(self.prefs.locale);
        for other_slot in GlobalHotkeySlot::all() {
            if other_slot != slot
                && !binding.is_disabled()
                && self.prefs.effective_hotkey(other_slot) == binding
            {
                self.push_toast(s.prefs_hotkey_duplicate_toast.to_string(), window, cx);
                cx.notify();
                return Err(GlobalHotkeyError::DuplicateInApp(other_slot));
            }
        }

        if let Err(err) = apply_os_global_hotkey(slot, binding) {
            let label = binding.display_label(crate::platform_shell::DesktopOs::current(), self.prefs.locale);
            let msg = match err {
                GlobalHotkeyError::InvalidChord => s.prefs_hotkey_needs_modifier_toast.to_string(),
                GlobalHotkeyError::DuplicateInApp(_) => s.prefs_hotkey_duplicate_toast.to_string(),
                GlobalHotkeyError::OsConflictOrRejected { .. } => {
                    format_placeholders(s.prefs_hotkey_conflict_toast, &[("chord", &label)])
                }
            };
            self.push_toast(msg, window, cx);
            cx.notify();
            return Err(err);
        }

        self.prefs.set_hotkey(slot, binding);
        self.prefs.save();
        self.recording_hotkey_slot = None;
        let toast = if binding.is_disabled() {
            s.prefs_hotkey_disabled_toast.to_string()
        } else {
            let label = binding.display_label(crate::platform_shell::DesktopOs::current(), self.prefs.locale);
            format_placeholders(s.prefs_hotkey_saved_toast, &[("chord", &label)])
        };
        self.push_toast(toast, window, cx);
        cx.notify();
        Ok(())
    }

    pub fn handle_hotkey_recorder_keystroke(
        &mut self,
        ks: &gpui_kit::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.recording_hotkey_slot else {
            return;
        };
        let s = t(self.prefs.locale);
        match record_hotkey_from_keystroke(ks) {
            RecordKeyOutcome::IgnoreModifierOnly => {}
            RecordKeyOutcome::Cancel => {
                self.recording_hotkey_slot = None;
                cx.notify();
            }
            RecordKeyOutcome::RejectedNeedsModifier => {
                self.push_toast(s.prefs_hotkey_needs_modifier_toast.to_string(), window, cx);
                cx.notify();
            }
            RecordKeyOutcome::UnsupportedKey => {
                self.push_toast(s.prefs_hotkey_unsupported_key_toast.to_string(), window, cx);
                cx.notify();
            }
            RecordKeyOutcome::ClearToDisabled => {
                let _ = self.set_global_hotkey_binding(
                    slot,
                    GlobalHotkeyBinding::Disabled,
                    window,
                    cx,
                );
            }
            RecordKeyOutcome::Recorded(binding) => {
                let _ = self.set_global_hotkey_binding(slot, binding, window, cx);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Features 1-4: Tier-1 View Modes, Focus Reader, Quick Capture & Excerpt
    // -----------------------------------------------------------------------

    fn set_or_cycle_focused_block_view_mode(
        &mut self,
        explicit_mode: Option<BlockViewMode>,
        toggle_split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dismissed = self.dismiss_menus();
        let Some(bid) = self.focused_block_id.clone().or_else(|| {
            let first = self
                .sync
                .ordered_blocks()
                .into_iter()
                .find(|e| !e.is_locked() && supports_rich_view_mode(&e.confirmed.lang))
                .map(|e| e.confirmed.id.clone());
            if let Some(ref id) = first {
                self.focused_block_id = Some(id.clone());
            }
            first
        }) else {
            if dismissed {
                cx.notify();
            }
            return;
        };

        // Guard active IME preedit composition so switching view modes never corrupts CJK input.
        if let Some(&lid) = self.id_map.get(&bid) {
            if let Some(editor) = self.editor_pool.get(lid) {
                if editor.read(cx).is_composing() {
                    return;
                }
            }
        }

        let Some(entry) = self.sync.block(&bid) else {
            if dismissed {
                cx.notify();
            }
            return;
        };

        // Hard Tier-1-only constraint: refuse Vault blocks (locked or unlocked in memory).
        if entry.is_locked() {
            self.push_toast(
                t(self.prefs.locale).block_mode_standard_only_toast,
                window,
                cx,
            );
            cx.notify();
            return;
        }

        if !supports_rich_view_mode(&entry.confirmed.lang) {
            if explicit_mode.is_some() || toggle_split {
                self.push_toast(t(self.prefs.locale).block_mode_rich_only_toast, window, cx);
            }
            if dismissed {
                cx.notify();
            }
            return;
        }

        let cur = *self.view_modes.get(&bid).unwrap_or(&BlockViewMode::Source);
        let next = if let Some(mode) = explicit_mode {
            mode
        } else if toggle_split {
            match cur {
                BlockViewMode::Split => BlockViewMode::Source,
                BlockViewMode::Source | BlockViewMode::Preview => BlockViewMode::Split,
            }
        } else {
            cur.next()
        };

        if self.pending_debounces.remove(&bid).is_some() {
            self.dispatch_save_for_block(&bid);
        }

        self.view_modes.insert(bid.clone(), next);
        match next {
            BlockViewMode::Preview => {
                // Keep focused_block_id intact while moving keyboard focus to root shell so
                // pressing Cmd/Ctrl+E again immediately returns to Split/Source!
                self.focus_handle.focus(window, cx);
            }
            BlockViewMode::Source | BlockViewMode::Split => {
                let _ = self.focus_block(&bid, window, cx);
            }
        }
        cx.notify();
    }

    pub fn reader_block_id(&self) -> Option<&str> {
        self.reader_block_id.as_deref()
    }

    fn is_reader_open(&self) -> bool {
        self.reader_block_id.is_some()
    }

    fn close_reader_mode(&mut self) {
        self.reader_block_id = None;
        self.reader_anchor_idx = 0;
        self.reader_plugin_output = None;
    }

    pub fn open_reader_for_block(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_menus();
        let Some(entry) = self.sync.block(block_id) else {
            return;
        };
        if entry.is_locked() {
            self.push_toast(t(self.prefs.locale).reader_vault_redacted_card, window, cx);
            return;
        }
        self.flush_dirty_blocks();
        self.find_bar.open = false;
        self.focused_block_id = Some(block_id.to_string());
        self.reader_block_id = Some(block_id.to_string());
        self.reader_anchor_idx = 0;
        self.reader_plugin_output = None;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub fn toggle_reader_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menus();
        if let Some(prev_bid) = self.reader_block_id.take() {
            self.reader_anchor_idx = 0;
            self.reader_plugin_output = None;
            self.focused_block_id = Some(prev_bid);
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        if let Some(bid) = self.focused_block_id.clone() {
            if let Some(entry) = self.sync.block(&bid) {
                if entry.is_locked() {
                    self.push_toast(t(self.prefs.locale).reader_vault_redacted_card, window, cx);
                    return;
                }
                self.open_reader_for_block(&bid, window, cx);
                return;
            }
        }
        let fallback_bid = self
            .sync
            .ordered_blocks()
            .into_iter()
            .find(|e| !e.is_locked())
            .map(|e| e.confirmed.id.clone());
        if let Some(bid) = fallback_bid {
            self.open_reader_for_block(&bid, window, cx);
        } else {
            self.push_toast(t(self.prefs.locale).reader_empty_standard, window, cx);
        }
    }

    fn exit_reader_and_edit_block(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_reader_mode();
        if self.view_modes.get(block_id) == Some(&BlockViewMode::Preview) {
            self.view_modes.remove(block_id);
        }
        self.scroll_to_block(block_id);
        let _ = self.focus_block(block_id, window, cx);
        cx.notify();
    }

    fn render_focus_reader_surface(
        &self,
        notebook_title: &str,
        entry: &BlockSyncEntry,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = t(self.prefs.locale);
        // SECURITY HARD INVARIANT: never read `draft_text` for Tier 2 (`entry.is_locked()`) blocks!
        let input = if entry.is_locked() {
            crate::reader_capture::ReaderBlockInput {
                block_id: entry.confirmed.id.as_str(),
                lang: entry.confirmed.lang.as_str(),
                is_tier2: true,
                content: "",
            }
        } else {
            crate::reader_capture::ReaderBlockInput {
                block_id: entry.confirmed.id.as_str(),
                lang: entry.confirmed.lang.as_str(),
                is_tier2: false,
                content: entry.draft_text.as_str(),
            }
        };
        let projection = crate::reader_capture::reader_mode_helpers::project_single_block(input);
        let block_id = entry.confirmed.id.clone();
        let block_title = projection
            .toc
            .first()
            .map(|item| item.clean_title.as_str())
            .unwrap_or_else(|| lang_display_name(&entry.confirmed.lang));

        let html_capsule_installed = self
            .plugin_manager
            .catalog
            .iter()
            .any(|p| p.summary.id == "html-capsule");
        let can_export_html =
            html_capsule_installed && !projection.has_tier2_blocks && !projection.segments.is_empty();
        let export_markdown = can_export_html.then(|| {
            projection
                .segments
                .iter()
                .filter_map(|seg| match seg {
                    crate::reader_capture::ReaderSegment::Markdown { markdown, .. } => {
                        Some(markdown.as_str())
                    }
                    crate::reader_capture::ReaderSegment::CodeBlock {
                        fenced_markdown, ..
                    } => Some(fenced_markdown.as_str()),
                    crate::reader_capture::ReaderSegment::Tier2Placeholder { .. } => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        });

        let bid_edit_hdr = block_id.clone();
        // Top reader toolbar (notebook · block title + badge + HTML brief trigger + Edit + Exit Reader button)
        let header_bar = div()
            .w_full()
            .px_6()
            .py_2p5()
            .bg(pal.bg_elev)
            .border_b_1()
            .border_color(pal.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(pal.text_muted)
                            .child(notebook_title.to_string()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(pal.text_muted)
                            .child("·"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(block_title.to_string()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(pal.bg_inset)
                            .text_xs()
                            .text_color(pal.accent)
                            .child(s.reader_header_badge),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.text_muted)
                            .child(s.reader_double_click_hint),
                    )
                    .when(can_export_html, |el| {
                        let combined_md = export_markdown.clone().unwrap_or_default();
                        el.child(
                            UiButton::new("reader-export-html")
                                .secondary()
                                .compact()
                                .label(s.reader_export_html)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.flush_dirty_blocks();
                                    this.reader_plugin_output = None;
                                    this.bridge.send(BgCommand::InvokeTier1Plugin {
                                        plugin_id: "html-capsule".to_string(),
                                        block_id: None,
                                        slot: PluginSlot::Command,
                                        action: "export-html".to_string(),
                                        content: Some(combined_md.clone()),
                                        lang: Some("markdown".to_string()),
                                        expected_heads: Vec::new(),
                                    });
                                    cx.notify();
                                })),
                        )
                    })
                    .when(!projection.has_tier2_blocks, |el| {
                        el.child(
                            UiButton::new("reader-edit-btn")
                                .secondary()
                                .compact()
                                .icon(IconName::SquarePen)
                                .label(s.reader_edit_block)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.exit_reader_and_edit_block(&bid_edit_hdr, window, cx);
                                })),
                        )
                    })
                    .child(
                        UiButton::new("reader-exit-btn")
                            .ghost()
                            .compact()
                            .icon(IconName::X)
                            .label(s.topbar_reader_exit)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_reader_mode(window, cx);
                            })),
                    ),
            );

        let mut page = div()
            .id("focus-reader-root")
            .flex_1()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(pal.bg)
            .child(header_bar);

        // Compact horizontal intra-block TOC jump bar when the block has 2+ headings
        if projection.toc.len() >= 2 {
            let mut toc_row = div()
                .w_full()
                .px_6()
                .py_2()
                .bg(pal.bg_card)
                .border_b_1()
                .border_color(pal.border_subtle)
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .pr_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_muted)
                        .child(s.reader_toc_label),
                );
            if self.reader_anchor_idx > 0 {
                toc_row = toc_row.child(
                    UiButton::new("reader-toc-reset")
                        .secondary()
                        .compact()
                        .pill()
                        .icon(IconName::ArrowUp)
                        .label(s.reader_toc_top)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reader_anchor_idx = 0;
                            cx.notify();
                        })),
                );
            }
            for (t_ix, item) in projection.toc.iter().take(18).enumerate() {
                let target_idx = item.block_idx;
                let is_active = self.reader_anchor_idx == target_idx;
                let prefix = match item.level {
                    1 => "",
                    2 => "· ",
                    _ => "  · ",
                };
                toc_row = toc_row.child(
                    UiButton::new(("reader-toc-item", t_ix))
                        .tone(if is_active {
                            ActionTone::SoftAccent
                        } else {
                            ActionTone::Ghost
                        })
                        .compact()
                        .pill()
                        .label(format!("{prefix}{}", item.clean_title))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.reader_anchor_idx = target_idx;
                            cx.notify();
                        })),
                );
            }
            page = page.child(toc_row);
        }

        let mut article = div()
            .w_full()
            .max_w(px(720.0))
            .mx_auto()
            .px_6()
            .py_6()
            .flex()
            .flex_col()
            .gap_5();

        if let Some((ref plugin_id, ref result)) = self.reader_plugin_output {
            let e_dis = cx.entity().clone();
            let e_cpy = cx.entity().clone();
            let callbacks = PluginActionCallbacks::default()
                .with_dismiss(move |_win, cx| {
                    e_dis.update(cx, |this, cx| {
                        this.reader_plugin_output = None;
                        cx.notify();
                    });
                })
                .with_copied(move |_text, window, cx| {
                    e_cpy.update(cx, |this, cx| {
                        this.push_toast(t(this.prefs.locale).common_copied, window, cx);
                    });
                });
            article = article.child(render_declarative_plugin_result_interactive(
                0x5245_4144_4552_0001u64,
                plugin_id,
                result,
                self.mermaid_cache.clone(),
                self.security_audit.clone(),
                callbacks,
                self.prefs.locale,
            ));
        }

        if projection.segments.is_empty() {
            article = article.child(
                div()
                    .py_8()
                    .text_sm()
                    .text_color(pal.text_muted)
                    .child(s.reader_empty_standard),
            );
        } else {
            let start = self
                .reader_anchor_idx
                .min(projection.segments.len().saturating_sub(1));
            for seg in projection.segments.iter().skip(start) {
                match seg {
                    crate::reader_capture::ReaderSegment::Tier2Placeholder { block_idx, .. } => {
                        article = article.child(
                            div()
                                .id(("reader-vault-redacted", *block_idx))
                                .w_full()
                                .px_4()
                                .py_3()
                                .rounded(px(8.0))
                                .bg(pal.bg_inset)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .child(IconName::Lock)
                                .child(s.reader_vault_redacted_card),
                        );
                    }
                    crate::reader_capture::ReaderSegment::Markdown {
                        block_id,
                        block_idx,
                        markdown,
                    } => {
                        let piclist_resolver = self
                            .bridge
                            .piclist
                            .markdown_resolver(self.bridge.cmd_tx.clone());
                        let md_view = build_safe_markdown_view_with_piclist(
                            ("reader-md", *block_idx as u64),
                            markdown,
                            self.mermaid_cache.clone(),
                            self.security_audit.clone(),
                            pal.is_dark,
                            self.prefs.locale,
                            piclist_resolver,
                        )
                        .selectable(true);
                        let bid_dbl = block_id.clone();
                        article = article.child(
                            div()
                                .id(("reader-seg-md", *block_idx))
                                .w_full()
                                .rounded(px(10.0))
                                .px_3()
                                .py_2()
                                .line_height(relative(1.75))
                                .cursor_pointer()
                                .hover(|h| h.bg(pal.bg_card))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                        if ev.click_count >= 2 {
                                            this.exit_reader_and_edit_block(&bid_dbl, window, cx);
                                        }
                                    }),
                                )
                                .child(md_view),
                        );
                    }
                    crate::reader_capture::ReaderSegment::CodeBlock {
                        block_id,
                        block_idx,
                        lang,
                        fenced_markdown,
                    } => {
                        let md_view = build_safe_markdown_view_themed_localized(
                            ("reader-code", *block_idx as u64),
                            fenced_markdown,
                            self.mermaid_cache.clone(),
                            self.security_audit.clone(),
                            pal.is_dark,
                            self.prefs.locale,
                        )
                        .selectable(true);
                        let bid_dbl = block_id.clone();
                        article = article.child(
                            div()
                                .id(("reader-seg-code", *block_idx))
                                .w_full()
                                .rounded(px(10.0))
                                .px_3()
                                .py_2()
                                .cursor_pointer()
                                .hover(|h| h.bg(pal.bg_card))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                        if ev.click_count >= 2 {
                                            this.exit_reader_and_edit_block(&bid_dbl, window, cx);
                                        }
                                    }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .pb_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(pal.text_muted)
                                                .child(lang.clone()),
                                        ),
                                )
                                .child(md_view),
                        );
                    }
                }
            }
        }

        page.child(
            div()
                .id(("focus-reader-scroll", self.reader_anchor_idx))
                .flex_1()
                .w_full()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(article),
        )
        .into_any_element()
    }

    pub fn open_quick_capture_from_shell(
        &mut self,
        summoned_from_hidden: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording_hotkey_slot = None;
        self.clear_overflow_menu_state();
        self.sidebar_menu_buffer_id = None;
        self.quick_capture.scrub();
        self.quick_capture.summoned_from_hidden = summoned_from_hidden;
        self.quick_capture_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });
        self.active_modal = ActiveModal::QuickCapture;
        cx.notify();
    }

    fn close_quick_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hide_after = self.quick_capture.summoned_from_hidden;
        self.quick_capture.scrub();
        self.quick_capture_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.active_modal = ActiveModal::None;
        if hide_after {
            let _ = self.handle_window_close_request(false, window, cx);
            #[cfg(target_os = "macos")]
            {
                crate::macos_shell::hide_ns_window_and_restore_focus(window);
                crate::macos_shell::sync_menu_state(false, self.prefs.hide_dock_icon);
            }
            #[cfg(not(target_os = "macos"))]
            {
                window.minimize_window();
            }
        } else {
            self.restore_editor_focus(window, cx);
        }
        cx.notify();
    }

    fn on_quick_capture_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        self.quick_capture.query = query.clone();
        self.quick_capture.selected_index = 0;
        self.quick_capture.local_hits.clear();
        self.quick_capture.remote_hits.clear();

        let trimmed = query.trim();
        let parsed = crate::reader_capture::parse_quick_capture_input(&query);
        if trimmed.is_empty()
            || parsed.as_ref().is_some_and(|p| p.force_capture)
            || trimmed.contains('\n')
            || trimmed.len() > 256
        {
            cx.notify();
            return;
        }

        // 1. Instant local in-memory search strictly over Tier 1 (`!entry.is_locked()`) blocks.
        let needle = trimmed.to_lowercase();
        let active_buf_id = self.sync.active_buffer_id().unwrap_or("").to_string();
        let active_buf_name = self
            .sync
            .buffers()
            .iter()
            .find(|b| b.id == active_buf_id)
            .map(|b| b.name.clone())
            .unwrap_or_else(|| "notebook".to_string());
        for entry in self.sync.ordered_blocks() {
            if entry.is_locked() {
                continue;
            }
            if entry.draft_text.to_lowercase().contains(&needle) {
                let preview = entry
                    .draft_text
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("(empty)")
                    .chars()
                    .take(96)
                    .collect::<String>();
                self.quick_capture.local_hits.push(QuickCaptureHit {
                    block_id: entry.confirmed.id.clone(),
                    buffer_id: entry.confirmed.buffer_id.clone(),
                    buffer_name: active_buf_name.clone(),
                    lang: entry.confirmed.lang.clone(),
                    preview,
                });
                if self.quick_capture.local_hits.len() >= 8 {
                    break;
                }
            }
        }

        // 2. Cross-notebook Tier-1 FTS5 query via Daemon `/v1/local/search`.
        self.quick_capture.search_req_seq = self.quick_capture.search_req_seq.wrapping_add(1);
        self.bridge.send(BgCommand::SearchBlocks {
            req_seq: self.quick_capture.search_req_seq,
            query: trimmed.to_string(),
            limit: 12,
        });
        cx.notify();
    }

    fn jump_from_quick_capture(
        &mut self,
        buffer_id: &str,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.quick_capture.scrub();
        self.quick_capture_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.active_modal = ActiveModal::None;
        self.close_reader_mode();
        if self.view_modes.get(block_id) == Some(&BlockViewMode::Preview) {
            self.view_modes.remove(block_id);
        }

        if self.sync.active_buffer_id() == Some(buffer_id) {
            self.scroll_to_block(block_id);
            let _ = self.focus_block(block_id, window, cx);
        } else {
            self.pending_jump_after_buffer_load = Some(block_id.to_string());
            self.switch_buffer(buffer_id.to_string(), cx);
        }
        cx.notify();
    }

    fn submit_quick_capture(
        &mut self,
        force_append: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.quick_capture.query.clone();
        let Some(payload) = crate::reader_capture::parse_quick_capture_input(&query) else {
            return;
        };
        let hits = if payload.force_capture {
            Vec::new()
        } else {
            self.quick_capture.merged_hits()
        };

        if !force_append && !payload.force_capture && self.quick_capture.selected_index < hits.len()
        {
            let target = hits[self.quick_capture.selected_index].clone();
            self.jump_from_quick_capture(&target.buffer_id, &target.block_id, window, cx);
            return;
        }

        let target_buf = self.prefs.effective_default_buffer();
        let notice = format_placeholders(
            t(self.prefs.locale).quick_capture_saved_toast,
            &[("buffer", target_buf.as_str())],
        );
        let hide_after = self.quick_capture.summoned_from_hidden;
        self.bridge.send(BgCommand::AppendTier1ToNamedBuffer {
            buffer_name: target_buf,
            lang: payload.lang,
            content: payload.body,
            switch_and_focus: !hide_after,
            notice: Some(notice),
        });
        self.close_quick_capture(window, cx);
    }

    fn save_default_buffer_pref(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.default_buffer_pref_input.read(cx).value().to_string();
        let clean = DesktopPrefs::sanitize_default_buffer_name(&raw);
        self.prefs.default_buffer = clean.clone();
        self.prefs.save();
        self.default_buffer_pref_input
            .update(cx, |st, cx| st.set_value(clean.clone(), window, cx));
        let msg = format_placeholders(
            t(self.prefs.locale).prefs_default_buffer_saved,
            &[("buffer", clean.as_str())],
        );
        self.push_toast(msg, window, cx);
        cx.notify();
    }

    /// Return currently selected text inside the focused standard (Tier-1) editor, if any.
    /// Never falls back to full block content; refuses locked Vault blocks.
    pub fn selected_tier1_text_if_any(&self, cx: &App) -> Result<Option<String>, &'static str> {
        let Some(bid) = self.focused_block_id.as_ref() else {
            return Ok(None);
        };
        let Some(entry) = self.sync.block(bid) else {
            return Ok(None);
        };
        let selected_slice: Option<String> = self
            .id_map
            .get(bid)
            .and_then(|&lid| self.editor_pool.get(lid))
            .and_then(|editor| {
                editor.read_with(cx, |st, _| {
                    let val = st.value();
                    let range = st.selected_range();
                    if range.start < range.end
                        && range.end <= val.len()
                        && val.is_char_boundary(range.start)
                        && val.is_char_boundary(range.end)
                    {
                        let slice = val[range].to_string();
                        (!slice.trim().is_empty()).then_some(slice)
                    } else {
                        None
                    }
                })
            });
        if let Some(slice) = selected_slice {
            if entry.is_locked() {
                return Err(t(self.prefs.locale).excerpt_refused_vault_toast);
            }
            return Ok(Some(slice));
        }
        Ok(None)
    }

    pub fn add_selection_to_default_buffer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_menus();
        let s = t(self.prefs.locale);
        let Some(bid) = self.focused_block_id.clone() else {
            self.deliver_excerpt_feedback(
                crate::platform_shell::HudTone::Warning,
                s.excerpt_empty_toast,
                false,
                window,
                cx,
            );
            return;
        };
        let Some(entry) = self.sync.block(&bid).cloned() else {
            self.deliver_excerpt_feedback(
                crate::platform_shell::HudTone::Warning,
                s.excerpt_empty_toast,
                false,
                window,
                cx,
            );
            return;
        };

        // Hard Tier-1-only boundary: strictly refuse any Vault block (`is_locked == true`).
        if entry.is_locked() {
            self.deliver_excerpt_feedback(
                crate::platform_shell::HudTone::Error,
                s.excerpt_refused_vault_toast,
                false,
                window,
                cx,
            );
            return;
        }

        let selected_slice: Option<String> = self
            .id_map
            .get(&bid)
            .and_then(|&lid| self.editor_pool.get(lid))
            .and_then(|editor| {
                editor.read_with(cx, |st, _| {
                    let val = st.value();
                    let range = st.selected_range();
                    if range.start < range.end
                        && range.end <= val.len()
                        && val.is_char_boundary(range.start)
                        && val.is_char_boundary(range.end)
                    {
                        let slice = val[range].to_string();
                        (!slice.trim().is_empty()).then_some(slice)
                    } else {
                        None
                    }
                })
            });

        let raw_excerpt = selected_slice.unwrap_or_else(|| entry.draft_text.clone());
        if raw_excerpt.trim().is_empty() {
            self.deliver_excerpt_feedback(
                crate::platform_shell::HudTone::Warning,
                s.excerpt_empty_toast,
                false,
                window,
                cx,
            );
            return;
        }

        let src_buf_name = self
            .sync
            .active_buffer_id()
            .and_then(|id| self.sync.buffers().iter().find(|b| b.id == id))
            .map(|b| b.name.clone());
        self.append_raw_excerpt_to_default_buffer(
            &raw_excerpt,
            Some(entry.confirmed.lang.as_str()),
            src_buf_name.as_deref(),
            window,
            cx,
        );
    }

    fn append_raw_excerpt_to_default_buffer(
        &mut self,
        raw_text: &str,
        source_lang: Option<&str>,
        source_buffer_name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::platform_shell::HudTone;
        let s = t(self.prefs.locale);
        let bg = !Self::is_main_window_visible_and_active(window);
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            self.deliver_excerpt_feedback(
                HudTone::Warning,
                if bg {
                    s.excerpt_no_selection_hud
                } else {
                    s.excerpt_empty_toast
                },
                bg,
                window,
                cx,
            );
            return;
        }

        if self.fresh_onboarding {
            self.deliver_excerpt_feedback(
                HudTone::Error,
                s.excerpt_not_initialized_toast,
                bg,
                window,
                cx,
            );
            return;
        }

        self.bridge.send(BgCommand::RunQuickExcerpt {
            raw_text: raw_text.to_string(),
            source_lang: source_lang.map(ToString::to_string),
            source_buffer_name: source_buffer_name.map(ToString::to_string),
            fallback_default_buffer: self.prefs.effective_default_buffer(),
            from_background: bg,
        });
        cx.notify();
    }

    fn handle_dismiss_top_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        // 9-layer Escape dismissal stack:
        // 1) Vim Visual/Insert -> Normal
        if self.vim.enabled && !matches!(self.vim.mode, VimMode::Normal) {
            self.vim.mode = VimMode::Normal;
            cx.notify();
            return;
        }
        // 2a) Block overflow Plugins submenu -> primary overflow menu
        if self.overflow_plugins_submenu_open {
            self.overflow_plugins_submenu_open = false;
            self.overflow_plugin_filter_query.clear();
            self.overflow_plugin_filter_input
                .update(cx, |st, cx| st.set_value("", window, cx));
            *self.overflow_plugins_submenu_bounds.borrow_mut() = None;
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        // 2b) Inline block overflow menu, sidebar buffer menu & new-block type menu
        if self.clear_overflow_menu_state()
            || self.sidebar_menu_buffer_id.take().is_some()
            || std::mem::take(&mut self.new_block_menu_open)
        {
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        // 3) Clipboard image lightbox
        if self.clipboard_drawer.lightbox_clip_id.take().is_some() {
            self.clipboard_drawer.lightbox_loading = false;
            self.clipboard_drawer.lightbox_error = None;
            cx.notify();
            return;
        }
        // 4) Trash / Device pending confirmations
        if self.trash_panel.pending_confirm.take().is_some()
            || self.devices_panel.pending_confirm.take().is_some()
        {
            cx.notify();
            return;
        }
        // 5) Active modal (CommandPalette, QuickCapture, BufferSwitcher, Shortcuts, Plugins, Vault, Appearance, etc.)
        if self.active_modal != ActiveModal::None {
            if self.active_modal == ActiveModal::QuickCapture {
                self.close_quick_capture(window, cx);
                return;
            }
            if self.active_modal == ActiveModal::VaultDialog {
                self.close_vault_panel(window, cx);
            } else {
                self.recording_hotkey_slot = None;
                self.active_modal = ActiveModal::None;
            }
            if let Some(bid) = self.focused_block_id.clone() {
                if let Some(&lid) = self.id_map.get(&bid) {
                    if let Some(ed) = self.editor_pool.get(lid).cloned() {
                        ed.update(cx, |st, cx| st.focus(window, cx));
                    }
                }
            } else {
                self.focus_handle.focus(window, cx);
            }
            cx.notify();
            return;
        }
        // 6) Vault inline panel fallback
        if self.bridge.vault_panel.open {
            self.close_vault_panel(window, cx);
            return;
        }
        // 7) Find bar
        if self.find_bar.open {
            self.find_bar.open = false;
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        // 8) Active right drawer
        if self.active_drawer != ActiveDrawer::None {
            self.active_drawer = ActiveDrawer::None;
            cx.notify();
            return;
        }
        // 8b) Focus Reader Mode -> return to editing that block
        if let Some(prev_bid) = self.reader_block_id.take() {
            self.reader_anchor_idx = 0;
            self.reader_plugin_output = None;
            self.focused_block_id = Some(prev_bid);
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        // 9) Clear block focus
        if self.focused_block_id.take().is_some() {
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    fn handle_root_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        let ks = &event.keystroke;
        let key = ks.key.as_str();
        let m = &ks.modifiers;

        // Quick Capture arrow navigation
        if self.active_modal == ActiveModal::QuickCapture {
            let parsed = crate::reader_capture::parse_quick_capture_input(&self.quick_capture.query);
            let hit_len = if parsed.as_ref().is_some_and(|p| p.force_capture) {
                0
            } else {
                self.quick_capture.merged_hits().len()
            };
            let total_rows = hit_len + usize::from(parsed.is_some());
            if total_rows > 0 && key == "down" {
                self.quick_capture.selected_index = (self.quick_capture.selected_index + 1) % total_rows;
                cx.stop_propagation();
                cx.notify();
                return;
            } else if total_rows > 0 && key == "up" {
                self.quick_capture.selected_index = if self.quick_capture.selected_index == 0 {
                    total_rows - 1
                } else {
                    self.quick_capture.selected_index - 1
                };
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        // Command palette arrow / Enter navigation (auto-skipping disabled items)
        if self.active_modal == ActiveModal::CommandPalette {
            if key == "down" {
                self.command_palette.step_selection(1);
                cx.stop_propagation();
                cx.notify();
                return;
            } else if key == "up" {
                self.command_palette.step_selection(-1);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        // Buffer switcher navigation + Alt+Up/Down reorder + F2 rename + keyboard-selectable create row
        if self.active_modal == ActiveModal::BufferSwitcher {
            let buffers = self.sync.buffers();
            let ranked = self.buffer_switcher.rank_buffers(buffers);
            let q_trimmed = self.buffer_switcher.query.trim();
            let has_create = !q_trimmed.is_empty()
                && !buffers.iter().any(|b| b.name.eq_ignore_ascii_case(q_trimmed));
            let total_rows = ranked.len() + usize::from(has_create);
            if m.alt && (key == "up" || key == "down") && q_trimmed.is_empty() {
                if let Some((_, buf)) = ranked.get(self.buffer_switcher.selected_index) {
                    let dir = if key == "up" { -1 } else { 1 };
                    let bid = buf.id.clone();
                    if let Some(ix) = buffers.iter().position(|b| b.id == bid) {
                        let req = if dir < 0 && ix > 0 {
                            Some(PatchBufferRequest {
                                name: None,
                                before_id: Some(buffers[ix - 1].id.clone()),
                                after_id: None,
                            })
                        } else if dir > 0 && ix + 1 < buffers.len() {
                            Some(PatchBufferRequest {
                                name: None,
                                before_id: None,
                                after_id: Some(buffers[ix + 1].id.clone()),
                            })
                        } else {
                            None
                        };
                        if let Some(request) = req {
                            self.buffer_switcher.selected_index =
                                (self.buffer_switcher.selected_index as isize + dir)
                                    .clamp(0, (ranked.len().saturating_sub(1)) as isize)
                                    as usize;
                            self.bridge.send(BgCommand::PatchBuffer {
                                buffer_id: bid,
                                request,
                            });
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                    }
                }
            } else if key == "down" && total_rows > 0 {
                self.buffer_switcher.selected_index =
                    (self.buffer_switcher.selected_index + 1) % total_rows;
                cx.stop_propagation();
                cx.notify();
                return;
            } else if key == "up" && total_rows > 0 {
                self.buffer_switcher.selected_index = if self.buffer_switcher.selected_index == 0 {
                    total_rows - 1
                } else {
                    self.buffer_switcher.selected_index - 1
                };
                cx.stop_propagation();
                cx.notify();
                return;
            } else if key == "f2" {
                if let Some((_, buf)) = ranked.get(self.buffer_switcher.selected_index) {
                    let bid = buf.id.clone();
                    let bname = buf.name.clone();
                    self.buffer_name_input.update(cx, |state, cx| {
                        state.set_value(bname.clone(), window, cx);
                        state.focus(window, cx);
                    });
                    self.active_modal = ActiveModal::RenameBuffer {
                        buffer_id: bid,
                        current_name: bname,
                    };
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
            }
        }

        // Soft-wrap cross-block Up/Down + Vim modal routing when a block editor is focused
        if self.active_modal == ActiveModal::None {
            if let Some(focused_id) = self.focused_block_id.clone() {
                if let Some(&lid) = self.id_map.get(&focused_id) {
                    if let Some(editor) = self.editor_pool.get(lid).cloned() {
                        let (is_composing, cursor, pos, total_lines, text_val) = editor.read_with(cx, |s, _| {
                            let val = s.value().to_string();
                            let lines = val.split('\n').count().max(1);
                            (s.is_composing(), s.cursor(), s.cursor_position(), lines, val)
                        });
                        if is_composing {
                            return;
                        }
                        let at_top = pos.line == 0;
                        let at_bottom = (pos.line as usize) + 1 >= total_lines;

                        if self.vim.enabled {
                            let cmd = self.vim.handle_key(
                                key,
                                m.shift,
                                m.control,
                                m.platform,
                                m.alt,
                                false,
                                cursor,
                                at_top,
                                at_bottom,
                            );
                            if self.apply_vim_command(
                                cmd,
                                &focused_id,
                                &editor,
                                &text_val,
                                cursor,
                                window,
                                cx,
                            ) {
                                cx.stop_propagation();
                                cx.notify();
                                return;
                            }
                        } else if !m.platform && !m.control && !m.alt && !m.shift {
                            if key == "up" && at_top {
                                self.goal_column = Some(pos.character as usize);
                                self.focus_adjacent_block(-1, window, cx);
                                cx.stop_propagation();
                                return;
                            } else if key == "down" && at_bottom {
                                self.goal_column = Some(pos.character as usize);
                                self.focus_adjacent_block(1, window, cx);
                                cx.stop_propagation();
                                return;
                            }
                        }
                    }
                }
            }
        }
    }

    fn handle_capture_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_modal != ActiveModal::None || self.find_bar.open {
            return;
        }
        let Some(focused_id) = self.focused_block_id.clone() else {
            return;
        };
        let Some(&lid) = self.id_map.get(&focused_id) else {
            return;
        };
        let Some(editor) = self.editor_pool.get(lid).cloned() else {
            return;
        };
        let (is_composing, cursor, pos, total_lines, text_val) = editor.read_with(cx, |s, _| {
            let val = s.value().to_string();
            let lines = val.split('\n').count().max(1);
            (s.is_composing(), s.cursor(), s.cursor_position(), lines, val)
        });
        if is_composing {
            return;
        }
        let ks = &event.keystroke;
        let key = ks.key.as_str();
        let m = &ks.modifiers;
        let at_top = pos.line == 0;
        let at_bottom = (pos.line as usize) + 1 >= total_lines;

        if self.vim.enabled && !matches!(self.vim.mode, VimMode::Insert) {
            if !m.platform && !m.control && !m.alt {
                let cmd = self.vim.handle_key(
                    key, m.shift, m.control, m.platform, m.alt, false, cursor, at_top, at_bottom,
                );
                if self.apply_vim_command(
                    cmd,
                    &focused_id,
                    &editor,
                    &text_val,
                    cursor,
                    window,
                    cx,
                ) {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
            }
        } else if !m.platform && !m.control && !m.alt && !m.shift {
            if key == "up" && at_top {
                self.goal_column = Some(pos.character as usize);
                self.focus_adjacent_block(-1, window, cx);
                cx.stop_propagation();
                return;
            } else if key == "down" && at_bottom {
                self.goal_column = Some(pos.character as usize);
                self.focus_adjacent_block(1, window, cx);
                cx.stop_propagation();
                return;
            }
        }
    }

    fn handle_block_editor_paste(
        &mut self,
        block_id: &str,
        editor: &Entity<gpui_kit::component::input::EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if editor.read(cx).is_composing() {
            return false;
        }
        let clip = cx.read_from_clipboard();
        let probe = current_macos_pasteboard_probe();
        let Some(payload) = classify_clipboard_for_piclist(clip.as_ref(), probe) else {
            return false;
        };
        if !self.bridge.piclist.config().installed {
            return false;
        }
        self.dispatch_piclist_payload(block_id, Some(editor), payload, window, cx)
    }

    fn handle_block_external_paths_drop(
        &mut self,
        block_id: &str,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(payload) = classify_paths_for_piclist(&paths.0) else {
            return false;
        };
        if !self.bridge.piclist.config().installed {
            let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
            self.push_toast(
                if is_zh {
                    "请先安装 PicList 插件以支持拖入图片自动上传".to_string()
                } else {
                    "Install the PicList plugin to upload dropped images".to_string()
                },
                window,
                cx,
            );
            return true;
        }
        let live_editor = self
            .id_map
            .get(block_id)
            .and_then(|&lid| self.editor_pool.get(lid).cloned())
            .filter(|_| self.focused_block_id.as_deref() == Some(block_id));
        self.dispatch_piclist_payload(block_id, live_editor.as_ref(), payload, window, cx)
    }

    fn dispatch_piclist_payload(
        &mut self,
        block_id: &str,
        editor: Option<&Entity<gpui_kit::component::input::EditorState>>,
        payload: PastedImagePayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
        if matches!(payload, PastedImagePayload::SvgBlocked) {
            self.push_toast(
                if is_zh {
                    "安全限制：禁止直接上传 SVG 图片，请转为 PNG/WebP 或使用 mermaid 代码块。"
                        .to_string()
                } else {
                    "Blocked: SVG images cannot be uploaded directly. Convert to PNG/WebP or use a mermaid block.".to_string()
                },
                window,
                cx,
            );
            return true;
        }
        let Some(entry) = self.sync.block(block_id).cloned() else {
            return false;
        };
        if let Some(reason) = self.piclist_block_eligibility_error(&entry) {
            self.push_toast(reason, window, cx);
            return true;
        }

        let lang = entry.confirmed.lang;
        let mut placeholders = Vec::new();
        let mut commands = Vec::new();

        match payload {
            PastedImagePayload::SvgBlocked => unreachable!(),
            PastedImagePayload::RasterBytes {
                mime,
                filename,
                bytes,
            } => {
                let placeholder = self.bridge.piclist.next_upload_placeholder();
                placeholders.push(placeholder.clone());
                commands.push(BgCommand::UploadImageBytesToPiclist {
                    block_id: block_id.to_string(),
                    lang,
                    placeholder,
                    filename: Some(filename.to_string()),
                    mime: mime.to_string(),
                    bytes,
                });
            }
            PastedImagePayload::RasterFiles(paths) => {
                for path in paths {
                    let placeholder = self.bridge.piclist.next_upload_placeholder();
                    placeholders.push(placeholder.clone());
                    commands.push(BgCommand::UploadImageFileToPiclist {
                        block_id: block_id.to_string(),
                        lang: lang.clone(),
                        placeholder,
                        path,
                    });
                }
            }
            PastedImagePayload::SystemClipboardImage => {
                let placeholder = self.bridge.piclist.next_upload_placeholder();
                placeholders.push(placeholder.clone());
                commands.push(BgCommand::UploadClipboardImageToPiclist {
                    block_id: block_id.to_string(),
                    lang,
                    placeholder,
                });
            }
        }

        let joined_placeholders = placeholders.join("\n");
        let updated = if let Some(ed) = editor {
            let (current_text, range, cursor) =
                ed.read_with(cx, |s, _| (s.value().to_string(), s.selected_range(), s.cursor()));
            let mut buf = current_text;
            if range.start <= range.end
                && range.end <= buf.len()
                && buf.is_char_boundary(range.start)
                && buf.is_char_boundary(range.end)
            {
                buf.replace_range(range, &joined_placeholders);
            } else {
                let mut insert_at = cursor.min(buf.len());
                while insert_at > 0 && !buf.is_char_boundary(insert_at) {
                    insert_at -= 1;
                }
                buf.insert_str(insert_at, &joined_placeholders);
            }
            ed.update(cx, |state, cx| {
                state.set_value(buf.clone(), window, cx);
            });
            buf
        } else {
            let mut buf = entry.draft_text.clone();
            if !buf.is_empty() && !buf.ends_with('\n') {
                buf.push('\n');
            }
            buf.push_str(&joined_placeholders);
            if let Some(&lid) = self.id_map.get(block_id) {
                if let Some(ed) = self.editor_pool.get(lid).cloned() {
                    ed.update(cx, |state, cx| {
                        state.set_value(buf.clone(), window, cx);
                    });
                }
            }
            buf
        };

        self.on_editor_text_changed(block_id, updated);
        self.measured_card_heights.borrow_mut().clear();
        self.status_note = SharedString::from(if is_zh {
            "正在上传图片至 PicList…"
        } else {
            "Uploading image to PicList…"
        });
        for cmd in commands {
            self.bridge.send(cmd);
        }
        true
    }

    fn piclist_block_eligibility_error(&self, entry: &BlockSyncEntry) -> Option<String> {
        let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
        if !self.bridge.piclist.config().auto_upload_paste {
            return Some(if is_zh {
                "PicList 自动上传已关闭，可在「插件管理 -> PicList」中开启。".to_string()
            } else {
                "PicList auto-upload is disabled. Enable it in Plugins -> PicList.".to_string()
            });
        }
        if entry.is_locked() {
            return Some(if is_zh {
                "安全限制：保险库加密块禁止向 PicList 上传外部图片。".to_string()
            } else {
                "Blocked: Vault-locked blocks cannot upload images to PicList.".to_string()
            });
        }
        if entry.conflict.is_some() {
            return Some(if is_zh {
                "当前块存在待解决冲突，请先解决冲突后再上传图片。".to_string()
            } else {
                "Resolve the block conflict before uploading images.".to_string()
            });
        }
        if !matches!(
            entry.confirmed.lang.trim().to_ascii_lowercase().as_str(),
            "markdown" | "md"
        ) {
            return Some(if is_zh {
                format!(
                    "PicList 图片上传仅支持 Markdown 块（当前语言：{}），请先切换块语言为 Markdown。",
                    entry.confirmed.lang
                )
            } else {
                format!(
                    "PicList image upload only supports Markdown blocks (current: {}). Switch block language to Markdown first.",
                    entry.confirmed.lang
                )
            });
        }
        None
    }

    fn apply_piclist_upload_outcome(
        &mut self,
        block_id: &str,
        placeholder: &str,
        result: Result<crate::protocol::PiclistUploadResponse, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.sync.block(block_id).cloned() else {
            return;
        };
        if entry.is_locked() {
            return;
        }
        let live_editor = self
            .id_map
            .get(block_id)
            .and_then(|&lid| self.editor_pool.get(lid).cloned());
        let current_text = live_editor
            .as_ref()
            .map(|ed| ed.read(cx).value().to_string())
            .unwrap_or_else(|| entry.draft_text.clone());

        let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
        let (replacement, toast_msg) = match result {
            Ok(uploaded) => {
                if !uploaded.host.is_empty() {
                    self.bridge.piclist.record_trusted_host(&uploaded.host);
                }
                (
                    format!("![image]({})", uploaded.url),
                    if is_zh {
                        "图片已上传至 PicList 图床".to_string()
                    } else {
                        "Image uploaded to PicList".to_string()
                    },
                )
            }
            Err(err_msg) => (
                String::new(),
                if is_zh {
                    format!("PicList 图片上传失败：{err_msg}")
                } else {
                    format!("PicList image upload failed: {err_msg}")
                },
            ),
        };

        if let Some(idx) = current_text.find(placeholder) {
            let mut updated =
                String::with_capacity(current_text.len() - placeholder.len() + replacement.len());
            updated.push_str(&current_text[..idx]);
            updated.push_str(&replacement);
            updated.push_str(&current_text[idx + placeholder.len()..]);

            if let Some(ed) = live_editor {
                ed.update(cx, |state, cx| {
                    state.set_value(updated.clone(), window, cx);
                });
            }
            self.on_editor_text_changed(block_id, updated);
            self.pending_debounces.remove(block_id);
            self.dispatch_save_for_block(block_id);
            self.measured_card_heights.borrow_mut().clear();
        }
        self.push_toast(toast_msg, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_vim_command(
        &mut self,
        cmd: VimCommand,
        block_id: &str,
        editor: &Entity<gpui_kit::component::input::EditorState>,
        text: &str,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match cmd {
            VimCommand::PassThrough => false,
            VimCommand::ConsumePending => true,
            VimCommand::MoveLeft => {
                editor.update(cx, |state, cx| {
                    let pos = state.cursor_position();
                    if pos.character > 0 {
                        state.set_cursor_position(Position::new(pos.line, pos.character - 1), window, cx);
                    }
                });
                true
            }
            VimCommand::MoveRight => {
                editor.update(cx, |state, cx| {
                    let pos = state.cursor_position();
                    state.set_cursor_position(Position::new(pos.line, pos.character + 1), window, cx);
                });
                true
            }
            VimCommand::MoveUp { cross_block } => {
                if cross_block {
                    self.focus_adjacent_block(-1, window, cx);
                } else {
                    editor.update(cx, |state, cx| {
                        let pos = state.cursor_position();
                        if pos.line > 0 {
                            state.set_cursor_position(Position::new(pos.line - 1, pos.character), window, cx);
                        }
                    });
                }
                true
            }
            VimCommand::MoveDown { cross_block } => {
                if cross_block {
                    self.focus_adjacent_block(1, window, cx);
                } else {
                    editor.update(cx, |state, cx| {
                        let pos = state.cursor_position();
                        state.set_cursor_position(Position::new(pos.line + 1, pos.character), window, cx);
                    });
                }
                true
            }
            VimCommand::MoveLineStart => {
                editor.update(cx, |state, cx| {
                    let pos = state.cursor_position();
                    state.set_cursor_position(Position::new(pos.line, 0), window, cx);
                });
                true
            }
            VimCommand::MoveLineEnd => {
                editor.update(cx, |state, cx| {
                    let pos = state.cursor_position();
                    let line_len = text
                        .split('\n')
                        .nth(pos.line as usize)
                        .map(|l| l.chars().count() as u32)
                        .unwrap_or(0);
                    state.set_cursor_position(Position::new(pos.line, line_len), window, cx);
                });
                true
            }
            VimCommand::MoveDocStart => {
                editor.update(cx, |state, cx| {
                    state.set_cursor_position(Position::new(0, 0), window, cx);
                });
                true
            }
            VimCommand::MoveDocEnd => {
                let last_line = text.split('\n').count().saturating_sub(1) as u32;
                editor.update(cx, |state, cx| {
                    state.set_cursor_position(Position::new(last_line, 0), window, cx);
                });
                true
            }
            VimCommand::YankSelection | VimCommand::DeleteSelection => {
                let range = editor.read(cx).selected_range();
                if range.end <= text.len() && range.start <= range.end {
                    let slice = text[range.clone()].to_string();
                    self.vim.yank_register = slice.clone();
                    cx.write_to_clipboard(ClipboardItem::new_string(slice));
                    if cmd == VimCommand::DeleteSelection {
                        let mut updated = text.to_string();
                        updated.replace_range(range.clone(), "");
                        editor.update(cx, |state, cx| state.set_value(updated.clone(), window, cx));
                        self.on_editor_text_changed(block_id, updated);
                    }
                }
                true
            }
            VimCommand::YankLine | VimCommand::DeleteLine => {
                let pos = editor.read(cx).cursor_position();
                let mut lines: Vec<String> = text.split('\n').map(ToOwned::to_owned).collect();
                let idx = pos.line as usize;
                if let Some(line) = lines.get(idx).cloned() {
                    self.vim.yank_register = line.clone();
                    cx.write_to_clipboard(ClipboardItem::new_string(line));
                    if cmd == VimCommand::DeleteLine {
                        lines.remove(idx);
                        let updated = lines.join("\n");
                        editor.update(cx, |state, cx| state.set_value(updated.clone(), window, cx));
                        self.on_editor_text_changed(block_id, updated);
                    }
                }
                true
            }
            VimCommand::PasteAfter => {
                if !self.vim.yank_register.is_empty() {
                    let mut updated = text.to_string();
                    let insert_at = cursor.min(updated.len());
                    updated.insert_str(insert_at, &self.vim.yank_register);
                    editor.update(cx, |state, cx| state.set_value(updated.clone(), window, cx));
                    self.on_editor_text_changed(block_id, updated);
                }
                true
            }
            VimCommand::EnterInsertBefore
            | VimCommand::EnterInsertAfter
            | VimCommand::OpenLineBelow
            | VimCommand::OpenLineAbove
            | VimCommand::EnterVisual
            | VimCommand::ExitToNormal
            | VimCommand::DeleteChar
            | VimCommand::MoveWordForward
            | VimCommand::MoveWordBackward
            | VimCommand::Undo
            | VimCommand::Redo => true,
        }
    }

    fn build_clipboard_panel_actions(&self, cx: &mut Context<Self>) -> ClipboardPanelActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e5 = cx.entity().clone();
        let e6 = cx.entity().clone();
        let e7 = cx.entity().clone();
        let e8 = cx.entity().clone();
        let e9 = cx.entity().clone();
        let e10 = cx.entity().clone();
        let e11 = cx.entity().clone();
        let e12 = cx.entity().clone();
        let e13 = cx.entity().clone();
        let e14 = cx.entity().clone();
        let e15 = cx.entity().clone();
        let e16 = cx.entity().clone();

        ClipboardPanelActions {
            search_input: Some(self.clip_search_input.clone()),
            on_filter_kind: Some(Rc::new(move |kind, _win, cx| {
                e1.update(cx, |this, cx| {
                    this.clipboard_drawer.filter_kind = kind.clone();
                    this.bridge.send(BgCommand::LoadClipboard {
                        before_id: None,
                        kind,
                        query: (!this.clipboard_drawer.search_query.is_empty())
                            .then(|| this.clipboard_drawer.search_query.clone()),
                        append: false,
                    });
                    cx.notify();
                });
            })),
            on_load_more: Some(Rc::new(move |cursor, _win, cx| {
                e2.update(cx, |this, _| {
                    this.bridge.send(BgCommand::LoadClipboard {
                        before_id: Some(cursor),
                        kind: this.clipboard_drawer.filter_kind.clone(),
                        query: (!this.clipboard_drawer.search_query.is_empty())
                            .then(|| this.clipboard_drawer.search_query.clone()),
                        append: true,
                    });
                });
            })),
            on_promote: Some(Rc::new(move |clip_id, _win, cx| {
                e3.update(cx, |this, _| {
                    let active = this.sync.active_buffer_id().map(ToOwned::to_owned);
                    this.bridge.send(BgCommand::ClipPromote {
                        clip_id,
                        buffer_id: active,
                    });
                });
            })),
            on_apply_copy: Some(Rc::new(move |clip_id, _win, cx| {
                e4.update(cx, |this, cx| {
                    if let Some(item) = this
                        .clipboard_drawer
                        .items
                        .iter()
                        .find(|i| i.clip_id == clip_id)
                    {
                        if let Some(ref txt) = item.text_preview {
                            cx.write_to_clipboard(ClipboardItem::new_string(txt.clone()));
                        }
                    }
                    this.bridge.send(BgCommand::ClipApply { clip_id });
                });
            })),
            on_delete: Some(Rc::new(move |clip_id, _win, cx| {
                e5.update(cx, |this, _| {
                    this.bridge.send(BgCommand::ClipDelete { clip_id });
                });
            })),
            on_undo: Some(Rc::new(move |_win, cx| {
                e6.update(cx, |this, _| {
                    this.bridge.send(BgCommand::ClipUndo);
                });
            })),
            on_toggle_watch_enabled: Some(Rc::new(move |enabled, _win, cx| {
                e7.update(cx, |this, _| {
                    this.bridge.send(BgCommand::ClipPatchWatch {
                        request: PatchClipWatchRequest {
                            enabled: Some(enabled),
                            paused: None,
                            auto_apply_mirror: None,
                        },
                    });
                });
            })),
            on_toggle_watch_paused: Some(Rc::new(move |paused, _win, cx| {
                e8.update(cx, |this, _| {
                    this.bridge.send(BgCommand::ClipPatchWatch {
                        request: PatchClipWatchRequest {
                            enabled: None,
                            paused: Some(paused),
                            auto_apply_mirror: None,
                        },
                    });
                });
            })),
            on_open_lightbox: Some(Rc::new(move |clip_id, _win, cx| {
                e9.update(cx, |this, cx| {
                    this.clipboard_drawer.lightbox_clip_id = clip_id.clone();
                    this.clipboard_drawer.lightbox_error = None;
                    if let Some(cid) = clip_id {
                        if this.clipboard_drawer.full_image_cache.get(&cid).is_some() {
                            this.clipboard_drawer.lightbox_loading = false;
                        } else {
                            this.clipboard_drawer.lightbox_loading = true;
                            this.bridge.send(BgCommand::LoadClipBlob { clip_id: cid });
                        }
                    } else {
                        this.clipboard_drawer.lightbox_loading = false;
                    }
                    cx.notify();
                });
            })),
            on_toggle_cleanup: Some(Rc::new(move |_win, cx| {
                e12.update(cx, |this, cx| {
                    this.clipboard_drawer.cleanup_open = !this.clipboard_drawer.cleanup_open;
                    this.clipboard_drawer.cleanup_preview_text = None;
                    this.clipboard_drawer.cleanup_error = None;
                    cx.notify();
                });
            })),
            on_select_cleanup_scope: Some(Rc::new(move |scope, _win, cx| {
                e13.update(cx, |this, cx| {
                    this.clipboard_drawer.cleanup_scope = scope;
                    this.clipboard_drawer.cleanup_preview_text = None;
                    this.clipboard_drawer.cleanup_error = None;
                    cx.notify();
                });
            })),
            on_select_cleanup_rule: Some(Rc::new(move |rule, _win, cx| {
                e14.update(cx, |this, cx| {
                    this.clipboard_drawer.cleanup_rule = rule;
                    this.clipboard_drawer.cleanup_preview_text = None;
                    this.clipboard_drawer.cleanup_error = None;
                    cx.notify();
                });
            })),
            on_cleanup_preview: Some(Rc::new(move |_win, cx| {
                e15.update(cx, |this, cx| {
                    if this.clipboard_drawer.cleanup_busy {
                        return;
                    }
                    if let Some(request) = this
                        .clipboard_drawer
                        .cleanup_rule
                        .build_prune_request(this.clipboard_drawer.cleanup_scope, true)
                    {
                        this.clipboard_drawer.cleanup_busy = true;
                        this.clipboard_drawer.cleanup_error = None;
                        this.bridge.send(BgCommand::ClipPrune { request });
                        cx.notify();
                    }
                });
            })),
            on_cleanup_execute: Some(Rc::new(move |_win, cx| {
                e16.update(cx, |this, cx| {
                    if this.clipboard_drawer.cleanup_busy {
                        return;
                    }
                    this.clipboard_drawer.cleanup_busy = true;
                    this.clipboard_drawer.cleanup_error = None;
                    this.clipboard_drawer.cleanup_preview_text = None;
                    let scope = this.clipboard_drawer.cleanup_scope;
                    if let Some(request) =
                        this.clipboard_drawer.cleanup_rule.build_prune_request(scope, false)
                    {
                        this.bridge.send(BgCommand::ClipPrune { request });
                    } else {
                        this.bridge.send(BgCommand::ClipClear { scope });
                    }
                    cx.notify();
                });
            })),
            on_refresh: Some(Rc::new(move |_win, cx| {
                e10.update(cx, |this, _| {
                    this.bridge.send(BgCommand::LoadClipboard {
                        before_id: None,
                        kind: this.clipboard_drawer.filter_kind.clone(),
                        query: None,
                        append: false,
                    });
                });
            })),
            on_close: Some(Rc::new(move |_win, cx| {
                e11.update(cx, |this, cx| {
                    this.active_drawer = ActiveDrawer::None;
                    cx.notify();
                });
            })),
            ..Default::default()
        }
    }

    fn build_history_panel_actions(&self, cx: &mut Context<Self>) -> HistoryPanelActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        HistoryPanelActions {
            on_select_op: Some(Rc::new(move |op_id, _win, cx| {
                e1.update(cx, |this, _| {
                    if let Some(bid) = this.history_panel.block_id.clone() {
                        let is_locked = this.history_panel.is_locked_block;
                        this.bridge.send(BgCommand::LoadBlockHistoryOp {
                            block_id: bid,
                            op_id,
                            is_locked,
                        });
                    }
                });
            })),
            on_revert_to_op: Some(Rc::new(move |op_id, _win, cx| {
                e2.update(cx, |this, _| {
                    if let Some(bid) = this.history_panel.block_id.clone() {
                        if let Some(entry) = this.sync.block(&bid).cloned() {
                            if entry.is_locked() {
                                if let Some(target_text) =
                                    this.history_panel.selected_snapshot_text.as_deref()
                                {
                                    if let Ok(rekey) =
                                        this.vault.seal_fresh_rekey_payload(&bid, target_text)
                                    {
                                        let req = RevertBlockRequest {
                                            to_op_id: Some(op_id),
                                            undo_actor: Some("human".to_string()),
                                            expected_heads: Some(entry.confirmed.head_op_ids),
                                            op_id: Some(rekey.op_id),
                                            key_id: Some(rekey.key_id),
                                            mnb1_b64: Some(rekey.mnb1_b64),
                                            mnw1_b64: rekey.mnw1_b64,
                                        };
                                        this.bridge.send(BgCommand::RevertBlock {
                                            block_id: bid,
                                            request: req,
                                        });
                                    }
                                }
                            } else {
                                let req = RevertBlockRequest {
                                    to_op_id: Some(op_id),
                                    undo_actor: Some("human".to_string()),
                                    expected_heads: Some(entry.confirmed.head_op_ids),
                                    ..Default::default()
                                };
                                this.bridge.send(BgCommand::RevertBlock {
                                    block_id: bid,
                                    request: req,
                                });
                            }
                        }
                    }
                });
            })),
            on_refresh: Some(Rc::new(move |_win, cx| {
                e3.update(cx, |this, _| {
                    if let Some(bid) = this.history_panel.block_id.clone() {
                        let is_locked = this.history_panel.is_locked_block;
                        this.bridge.send(BgCommand::LoadBlockHistory {
                            block_id: bid,
                            is_locked,
                        });
                    }
                });
            })),
            on_close: Some(Rc::new(move |_win, cx| {
                e4.update(cx, |this, cx| {
                    this.active_drawer = ActiveDrawer::None;
                    cx.notify();
                });
            })),
        }
    }

    fn build_trash_panel_actions(&self, cx: &mut Context<Self>) -> TrashPanelActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e5 = cx.entity().clone();
        let e6 = cx.entity().clone();
        TrashPanelActions {
            on_restore: Some(Rc::new(move |block_id, is_locked, win, cx| {
                e1.update(cx, |this, cx| {
                    if is_locked {
                        this.push_toast(t(this.prefs.locale).vault_protected_restore_hint, win, cx);
                    } else {
                        this.bridge.send(BgCommand::TrashRestoreTier1 { block_id });
                    }
                });
            })),
            on_prepare_shred: Some(Rc::new(move |action, block_ids, _win, cx| {
                e2.update(cx, |this, _| {
                    let ids_opt = (!block_ids.is_empty()).then_some(block_ids.clone());
                    this.bridge.send(BgCommand::TrashPrepare {
                        request: TrashActionPrepareRequest {
                            action,
                            block_ids: ids_opt,
                            grace_ms: None,
                        },
                        target_block_ids: block_ids,
                    });
                });
            })),
            on_commit_pending: Some(Rc::new(move |confirm, _win, cx| {
                e3.update(cx, |this, cx| {
                    let _ = this.trash_panel.take_pending_nonce();
                    this.bridge.send(BgCommand::TrashCommit {
                        request: TrashActionCommitRequest {
                            confirm_nonce: confirm.confirm_nonce,
                            expected_heads: None,
                            tier2: None,
                        },
                    });
                    cx.notify();
                });
            })),
            on_cancel_pending: Some(Rc::new(move |_win, cx| {
                e4.update(cx, |this, cx| {
                    this.trash_panel.pending_confirm = None;
                    cx.notify();
                });
            })),
            on_refresh: Some(Rc::new(move |_win, cx| {
                e5.update(cx, |this, _| {
                    this.bridge.send(BgCommand::LoadTrash);
                });
            })),
            on_close: Some(Rc::new(move |_win, cx| {
                e6.update(cx, |this, cx| {
                    this.active_drawer = ActiveDrawer::None;
                    cx.notify();
                });
            })),
        }
    }

    fn build_devices_panel_actions(&self, cx: &mut Context<Self>) -> DevicesPanelActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e5 = cx.entity().clone();
        let e6 = cx.entity().clone();
        let e7 = cx.entity().clone();
        let e8 = cx.entity().clone();
        let e9 = cx.entity().clone();
        let e10 = cx.entity().clone();
        let e11 = cx.entity().clone();
        let e12 = cx.entity().clone();
        let e13 = cx.entity().clone();
        let e14 = cx.entity().clone();

        DevicesPanelActions {
            invite_code_input: Some(self.device_invite_input.clone()),
            device_name_input: Some(self.device_name_input.clone()),
            pairing_code_input: Some(self.device_pairing_input.clone()),
            space_locator_input: Some(self.device_locator_input.clone()),
            recovery_words_input: Some(self.device_recovery_input.clone()),
            revoke_existing_on_recover: self.devices_panel.revoke_confirm_self,
            on_select_onboard_tab: Some(Rc::new(move |tab, _win, cx| {
                e1.update(cx, |this, cx| {
                    this.devices_panel.active_onboard_tab = tab;
                    cx.notify();
                });
            })),
            on_prepare_space_create: Some(Rc::new(move |invite_code, device_name, _win, cx| {
                e2.update(cx, |this, _| {
                    this.bridge.send(BgCommand::SpaceCreate {
                        request: SpaceCreateRequest {
                            confirm_nonce: "ui-create".to_string(),
                            invite_code,
                            device_name,
                        },
                    });
                });
            })),
            on_prepare_space_claim: Some(Rc::new(move |pairing_code, _win, cx| {
                e3.update(cx, |this, _| {
                    this.bridge.send(BgCommand::SpaceClaim {
                        request: SpaceClaimRequest {
                            confirm_nonce: "ui-claim".to_string(),
                            pairing_code,
                        },
                    });
                });
            })),
            on_prepare_space_recover: Some(Rc::new(
                move |space_locator, recovery_words, device_name, revoke_existing, _win, cx| {
                    e4.update(cx, |this, _| {
                        this.bridge.send(BgCommand::SpaceRecover {
                            request: SpaceRecoverRequest {
                                confirm_nonce: "ui-recover".to_string(),
                                space_locator,
                                recovery_words,
                                device_name,
                                revoke_existing,
                            },
                        });
                    });
                },
            )),
            on_prepare_add_device: Some(Rc::new(move |device_name, scope, _win, cx| {
                e5.update(cx, |this, _| {
                    this.bridge.send(BgCommand::DevicePrepare {
                        request: DeviceActionPrepareRequest {
                            action: "add_device".to_string(),
                            device_id: None,
                            device_name: Some(device_name),
                            scope: Some(scope),
                            reason: None,
                            confirm_self: false,
                        },
                    });
                });
            })),
            on_prepare_revoke_device: Some(Rc::new(
                move |device_id, reason, confirm_self, _win, cx| {
                    e6.update(cx, |this, _| {
                        this.bridge.send(BgCommand::DevicePrepare {
                            request: DeviceActionPrepareRequest {
                                action: "revoke_device".to_string(),
                                device_id: Some(device_id),
                                device_name: None,
                                scope: None,
                                reason: Some(reason),
                                confirm_self,
                            },
                        });
                    });
                },
            )),
            on_commit_pending: Some(Rc::new(move |confirm, _win, cx| {
                e7.update(cx, |this, cx| {
                    this.devices_panel.pending_confirm = None;
                    this.bridge.send(BgCommand::DeviceCommit {
                        request: DeviceActionCommitRequest {
                            confirm_nonce: confirm.confirm_nonce,
                        },
                    });
                    cx.notify();
                });
            })),
            on_cancel_pending: Some(Rc::new(move |_win, cx| {
                e8.update(cx, |this, cx| {
                    this.devices_panel.pending_confirm = None;
                    cx.notify();
                });
            })),
            on_clear_transient_secrets: Some(Rc::new(move |_win, cx| {
                e9.update(cx, |this, cx| {
                    this.devices_panel.clear_sensitive();
                    cx.notify();
                });
            })),
            on_toggle_revoke_existing: Some(Rc::new(move |v, _win, cx| {
                e10.update(cx, |this, cx| {
                    this.devices_panel.revoke_confirm_self = v;
                    cx.notify();
                });
            })),
            on_toggle_revoke_confirm_self: Some(Rc::new(move |v, _win, cx| {
                e11.update(cx, |this, cx| {
                    this.devices_panel.revoke_confirm_self = v;
                    cx.notify();
                });
            })),
            on_toggle_show_revoked: Some(Rc::new({
                let e_rev = cx.entity().clone();
                move |_win, cx| {
                    e_rev.update(cx, |this, cx| {
                        this.devices_panel.show_revoked = !this.devices_panel.show_revoked;
                        cx.notify();
                    });
                }
            })),
            on_sync_now: Some(Rc::new(move |_win, cx| {
                e12.update(cx, |this, _| {
                    this.bridge.send(BgCommand::SyncNow);
                });
            })),
            on_refresh: Some(Rc::new(move |_win, cx| {
                e13.update(cx, |this, cx| {
                    this.devices_panel.loading = true;
                    this.devices_panel.load_error = None;
                    this.bridge.send(BgCommand::LoadDevices);
                    cx.notify();
                });
            })),
            on_close: Some(Rc::new(move |win, cx| {
                e14.update(cx, |this, cx| {
                    this.active_drawer = ActiveDrawer::None;
                    if this.active_modal == ActiveModal::DevicesAndSpace {
                        this.active_modal = ActiveModal::None;
                    }
                    this.restore_editor_focus(win, cx);
                    cx.notify();
                });
            })),
        }
    }

    fn build_plugin_manager_actions(&self, cx: &mut Context<Self>) -> PluginManagerActions {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e5 = cx.entity().clone();
        let e6 = cx.entity().clone();
        let e7 = cx.entity().clone();
        let e8 = cx.entity().clone();
        let e9 = cx.entity().clone();
        PluginManagerActions {
            search_input: Some(self.plugin_search_input.clone()),
            option_inputs: self.plugin_option_inputs.clone(),
            secret_inputs: self.plugin_secret_inputs.clone(),
            on_select_plugin: Some(Rc::new(move |pid, win, cx| {
                e1.update(cx, |this, cx| {
                    this.plugin_manager.select_plugin(&pid);
                    this.sync_plugin_option_inputs(win, cx);
                    this.bridge.send(BgCommand::LoadPluginOptions {
                        plugin_id: pid,
                    });
                    cx.notify();
                });
            })),
            on_refresh_catalog: Some(Rc::new(move |_win, cx| {
                e2.update(cx, |this, _| {
                    this.bridge.send(BgCommand::LoadPluginCatalog);
                });
            })),
            on_toggle_bool_option: Some(Rc::new(move |pid, key, val, _win, cx| {
                e3.update(cx, |this, cx| {
                    this.plugin_manager
                        .draft_values
                        .insert(key, serde_json::Value::Bool(val));
                    this.bridge.send(BgCommand::SavePluginOptions {
                        plugin_id: pid,
                        request: PutPluginOptionsRequest {
                            values: this.plugin_manager.draft_values.clone(),
                            secrets: BTreeMap::new(),
                            unset: vec![],
                        },
                    });
                    cx.notify();
                });
            })),
            on_save_options: Some(Rc::new(move |pid, vals, secrets, unset, win, cx| {
                e4.update(cx, |this, cx| {
                    this.plugin_manager.saving_options = true;
                    this.bridge.send(BgCommand::SavePluginOptions {
                        plugin_id: pid,
                        request: PutPluginOptionsRequest {
                            values: vals,
                            secrets,
                            unset,
                        },
                    });
                    for inp in this.plugin_secret_inputs.values() {
                        inp.update(cx, |st, cx| st.set_value("", win, cx));
                    }
                    cx.notify();
                });
            })),
            on_unset_secret: Some(Rc::new(move |pid, key, _win, cx| {
                e5.update(cx, |this, _| {
                    this.bridge.send(BgCommand::SavePluginOptions {
                        plugin_id: pid,
                        request: PutPluginOptionsRequest {
                            values: BTreeMap::new(),
                            secrets: BTreeMap::new(),
                            unset: vec![key],
                        },
                    });
                });
            })),
            on_execute_action: Some(Rc::new(move |pid, slot, action_id, win, cx| {
                e6.update(cx, |this, cx| {
                    let target = this
                        .focused_block_id
                        .clone()
                        .or_else(|| this.sync.ordered_blocks().first().map(|e| e.confirmed.id.clone()));
                    if let Some(bid) = target {
                        this.active_modal = ActiveModal::None;
                        this.invoke_plugin_for_block(&bid, &pid, slot, &action_id, false, win, cx);
                    }
                });
            })),
            on_scenario_step: Some(Rc::new(move |pid, step_idx, step, win, cx| {
                e8.update(cx, |this, cx| {
                    this.plugin_manager.active_scenario_step = (step_idx + 1).min(2);
                    if step_idx == 0 {
                        // Insert a real sample block into the active buffer so user can try immediately.
                        if let Some(buf_id) = this.sync.active_buffer_id().map(str::to_string) {
                            let req = crate::protocol::CreateBlockRequest::tier1(
                                buf_id,
                                step.sample_lang.clone(),
                                step.sample_content.clone(),
                            );
                            this.bridge.send(BgCommand::CreateTier2Block { request: req });
                            this.push_toast(
                                t(this.prefs.locale).plugins_demo_sample_inserted,
                                win,
                                cx,
                            );
                        }
                    } else {
                        let target = this
                            .focused_block_id
                            .clone()
                            .or_else(|| {
                                this.sync
                                    .ordered_blocks()
                                    .last()
                                    .map(|e| e.confirmed.id.clone())
                            });
                        if let Some(bid) = target {
                            this.active_modal = ActiveModal::None;
                            this.invoke_plugin_for_block(
                                &bid,
                                &pid,
                                step.slot,
                                &step.action_id,
                                false,
                                win,
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
            })),
            on_copy_dir: Some(Rc::new(move |_dir, win, cx| {
                e9.update(cx, |this, cx| {
                    this.push_toast(
                        t(this.prefs.locale).plugins_toast_copied_dir,
                        win,
                        cx,
                    );
                });
            })),
            on_close: Some(Rc::new(move |win, cx| {
                e7.update(cx, |this, cx| {
                    this.active_modal = ActiveModal::None;
                    this.restore_editor_focus(win, cx);
                    cx.notify();
                });
            })),
        }
    }

    fn render_cards(
        &mut self,
        range: std::ops::Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let pal = EditorialPalette::from_cx(cx);
        let s = t(self.prefs.locale);
        let ordered_meta: Vec<(String, bool, bool)> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .map(|e| {
                let is_sealed = e.is_locked() && self.vault.is_locked();
                let is_focused = self.focused_block_id.as_deref() == Some(e.confirmed.id.as_str());
                let is_card = is_sealed
                    || (!is_focused
                        && !e.draft_text.trim().is_empty()
                        && is_code_language(&e.confirmed.lang));
                (e.confirmed.id.clone(), is_sealed, is_card)
            })
            .collect();
        let find_active = self.find_bar.open && !self.find_bar.query.is_empty();
        let active_find_block = find_active
            .then(|| self.find_bar.matches.get(self.find_bar.current_idx))
            .flatten()
            .map(|m| m.block_id.clone());

        let mut out = Vec::with_capacity(range.len());

        for ix in range {
            if ix == ordered_meta.len() {
                out.push(
                    div()
                        .id("stream-add-footer-row")
                        .w_full()
                        .h(px(48.0))
                        .px_6()
                        .pt(px(8.0))
                        .flex()
                        .items_start()
                        .justify_center()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(780.0))
                                .flex()
                                .items_center()
                                .child(
                                    UiButton::new("stream-add-below")
                                        .secondary()
                                        .medium()
                                        .icon(IconName::Plus)
                                        .label(s.block_add_below_stream)
                                        .child_el(
                                            div()
                                                .ml_1()
                                                .child(ui_keycap(format_shortcut("Mod+Enter"), &pal)),
                                        )
                                        .stop_propagation()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let after_last = this
                                                .sync
                                                .ordered_blocks()
                                                .last()
                                                .map(|e| e.confirmed.id.clone());
                                            this.create_new_block_after(after_last, cx);
                                        })),
                                ),
                        )
                        .into_any_element(),
                );
                continue;
            }
            let Some((block_id, _, cur_is_card)) = ordered_meta.get(ix).cloned() else {
                continue;
            };
            let next_is_card = ordered_meta.get(ix + 1).is_some_and(|(_, _, c)| *c);
            let is_last_block = ix + 1 == ordered_meta.len();
            let _draw_bottom_divider = !cur_is_card && !next_is_card && !(is_last_block && cur_is_card);
            let lid = self.local_id_for(&block_id);
            let Some(entry) = self.sync.block(&block_id).cloned() else {
                continue;
            };
            let is_focused = self.focused_block_id.as_deref() == Some(block_id.as_str());
            let is_overflow_open =
                self.overflow_menu_block_id.as_deref() == Some(block_id.as_str());
            let is_sealed_locked = entry.is_locked() && self.vault.is_locked();
            let show_header_bar = (is_focused || is_overflow_open) && !is_sealed_locked;
            let is_find_hit = find_active
                && self
                    .find_bar
                    .matches
                    .iter()
                    .any(|m| m.block_id == block_id);
            let is_find_current = active_find_block.as_deref() == Some(block_id.as_str());

            let view_mode = self.effective_view_mode(&entry);
            let has_plugin_out = !is_sealed_locked
                && (self.vault.plugin_output(&block_id).is_some()
                    || self.tier1_plugin_outputs.contains_key(&block_id));

            let pane_w = self.compute_center_pane_width(self.last_viewport_width);
            let (layout_key, height_px) = self.resolve_card_height(
                &entry,
                view_mode,
                pane_w,
                is_sealed_locked,
                is_focused,
                show_header_bar,
                has_plugin_out,
                pal.is_dark,
            );

            // Quiet status badge (rendered only for non-nominal/locked states, never tied to hover).
            let quiet_status: Option<(&'static str, gpui_kit::Hsla)> = if is_sealed_locked {
                None
            } else if entry.conflict.is_some() {
                Some((s.conflict_badge, pal.red))
            } else if entry.unknown_outcome {
                Some((s.block_dirty_save_failed, pal.red))
            } else if entry.in_flight.is_some() || entry.is_dirty() {
                Some((s.block_dirty_unsaved, pal.text_muted))
            } else if entry.is_locked() {
                Some((s.vault_badge_unlocked, pal.amber))
            } else {
                None
            };

            let b_lang = block_id.clone();
            let b_mode_src = block_id.clone();
            let b_mode_prv = block_id.clone();
            let b_mode_spl = block_id.clone();
            let b_fmt = block_id.clone();
            let b_copy = block_id.clone();
            let b_more = block_id.clone();
            let b_more_measure = block_id.clone();
            let anchor_map = self.overflow_anchor_bounds.clone();
            let weak_for_anchor = cx.entity().downgrade();

            let supports_rich_views =
                !entry.is_locked() && supports_rich_view_mode(&entry.confirmed.lang);
            let block_header_bar = if !show_header_bar {
                None
            } else {
                Some(
                    div()
                        .id(("blk-hdr-bar", lid.0))
                        .w_full()
                        .h(px(32.0))
                        .flex_shrink_0()
                        .px(px(BLOCK_HEADER_PX))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .bg(if pal.is_dark {
                            pal.bg_elev
                        } else {
                            pal.bg_elev.alpha(0.75)
                        })
                        .border_b_1()
                        .border_color(pal.border_subtle)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    UiButton::new(("blk-lang", lid.0))
                                        .ghost()
                                        .compact()
                                        .trailing_icon(IconName::ChevronDown)
                                        .tooltip(s.block_lang_label)
                                        .label(lang_display_name(&entry.confirmed.lang))
                                        .stop_propagation()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.clear_overflow_menu_state();
                                            this.active_modal = ActiveModal::LanguagePicker {
                                                block_id: b_lang.clone(),
                                            };
                                            cx.notify();
                                        })),
                                )
                                .when(supports_rich_views, |el| {
                                    let seg = |id_prefix: &'static str,
                                               label: &'static str,
                                               active: bool,
                                               target: BlockViewMode,
                                               b_target: String| {
                                        ui_segmented_item((id_prefix, lid.0), label, active, true, &pal)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.clear_overflow_menu_state();
                                                this.focused_block_id = Some(b_target.clone());
                                                this.set_or_cycle_focused_block_view_mode(
                                                    Some(target),
                                                    false,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                    };
                                    el.child(
                                        ui_segmented_track(true, &pal)
                                            .child(seg(
                                                "blk-src",
                                                s.block_mode_source,
                                                view_mode == BlockViewMode::Source,
                                                BlockViewMode::Source,
                                                b_mode_src.clone(),
                                            ))
                                            .child(seg(
                                                "blk-spl",
                                                s.block_mode_split,
                                                view_mode == BlockViewMode::Split,
                                                BlockViewMode::Split,
                                                b_mode_spl.clone(),
                                            ))
                                            .child(seg(
                                                "blk-prv",
                                                s.block_mode_preview,
                                                view_mode == BlockViewMode::Preview,
                                                BlockViewMode::Preview,
                                                b_mode_prv.clone(),
                                            )),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .when_some(quiet_status, |el, (label, color)| {
                                    el.child(
                                        div()
                                            .mr_1p5()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_xs()
                                            .whitespace_nowrap()
                                            .text_color(color)
                                            .when(entry.is_locked(), |s| {
                                                s.child(IconName::ShieldCheck)
                                            })
                                            .child(label),
                                    )
                                })
                                .child(
                                    UiButton::new(("blk-fmt", lid.0))
                                        .ghost()
                                        .compact()
                                        .icon(IconName::Code)
                                        .tooltip(s.block_format)
                                        .stop_propagation()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.clear_overflow_menu_state();
                                            this.format_any_block_in_memory(&b_fmt, window, cx);
                                        })),
                                )
                                .child(
                                    UiButton::new(("blk-copy", lid.0))
                                        .ghost()
                                        .compact()
                                        .icon(IconName::Copy)
                                        .tooltip(s.block_copy)
                                        .stop_propagation()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.clear_overflow_menu_state();
                                            if let Some(e) = this.sync.block(&b_copy) {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    e.draft_text.clone(),
                                                ));
                                                this.push_toast(
                                                    t(this.prefs.locale).block_toast_copied,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                                .when(!entry.is_locked(), |el| {
                                    let b_reader = block_id.clone();
                                    el.child(
                                        UiButton::new(("blk-reader", lid.0))
                                            .ghost()
                                            .compact()
                                            .icon(IconName::BookOpen)
                                            .tooltip(s.topbar_reader)
                                            .stop_propagation()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.clear_overflow_menu_state();
                                                this.open_reader_for_block(&b_reader, window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    div()
                                        .relative()
                                        .child(
                                            canvas(
                                                move |bounds, window, _| {
                                                    let mut map = anchor_map.borrow_mut();
                                                    let prev = map.insert(
                                                        b_more_measure.clone(),
                                                        bounds,
                                                    );
                                                    if is_overflow_open {
                                                        let viewport_h =
                                                            window.viewport_size().height;
                                                        let out_of_stream = bounds.bottom()
                                                            < px(44.0)
                                                            || bounds.top()
                                                                > viewport_h - px(28.0);
                                                        let moved = prev.map_or(true, |p| {
                                                            (p.origin.x - bounds.origin.x).abs()
                                                                > px(0.5)
                                                                || (p.origin.y - bounds.origin.y)
                                                                    .abs()
                                                                    > px(0.5)
                                                        });
                                                        if out_of_stream {
                                                            let weak = weak_for_anchor.clone();
                                                            let expected = b_more_measure.clone();
                                                            window.on_next_frame(move |_, cx| {
                                                                let _ = weak.update(cx, |this, cx| {
                                                                    if this
                                                                        .overflow_menu_block_id
                                                                        .as_deref()
                                                                        == Some(expected.as_str())
                                                                    {
                                                                        this.clear_overflow_menu_state();
                                                                        cx.notify();
                                                                    }
                                                                });
                                                            });
                                                        } else if moved {
                                                            window.request_animation_frame();
                                                        }
                                                    }
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .size_full()
                                            .top_0()
                                            .left_0(),
                                        )
                                        .child(
                                            UiButton::new(("blk-more", lid.0))
                                                .ghost()
                                                .compact()
                                                .selected(is_overflow_open)
                                                .icon(IconName::Ellipsis)
                                                .tooltip(s.block_more)
                                                .stop_propagation()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.sidebar_menu_buffer_id = None;
                                                    if this.overflow_menu_block_id.as_deref()
                                                        == Some(b_more.as_str())
                                                    {
                                                        this.clear_overflow_menu_state();
                                                    } else {
                                                        this.clear_overflow_menu_state();
                                                        this.overflow_plugin_filter_input.update(
                                                            cx,
                                                            |st, cx| st.set_value("", window, cx),
                                                        );
                                                        this.overflow_menu_block_id =
                                                            Some(b_more.clone());
                                                        this.overflow_menu_open_scroll_y =
                                                            Some(this.scroll_handle.offset().y);
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        ),
                )
            };

            if is_sealed_locked {
                let bio_ready = self.vault.has_vault_header()
                    && self.bridge.vault_panel.availability.available
                    && self.bridge.vault_panel.enrolled;
                let bio_label = self
                    .bridge
                    .vault_panel
                    .availability
                    .unlock_label_for(self.prefs.locale);
                let bio_loading = self.bridge.vault_panel.auth_in_flight.is_some();
                let hint_title = entry
                    .confirmed
                    .public_hint
                    .as_deref()
                    .filter(|h| !h.trim().is_empty())
                    .unwrap_or(s.vault_badge_locked)
                    .to_string();

                out.push(
                    div()
                        .id(("d-card", lid.0))
                        .w_full()
                        .h(px(height_px))
                        .px_6()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(780.0))
                                .py(px(2.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .px(px(BLOCK_BODY_PX))
                                        .py_3()
                                        .rounded(px(R_CARD))
                                        .bg(pal.vault_card_bg)
                                        .border_1()
                                        .border_color(pal.vault_border)
                                        .shadow(shadow_vault_card(&pal))
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        // Vertical reeded-glass privacy stripes matching HTML/Web locked cards
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(2.0))
                                                .bottom(px(2.0))
                                                .left(px(5.0))
                                                .right(px(5.0))
                                                .flex()
                                                .overflow_hidden()
                                                .children((0..66).map(|_| {
                                                    div()
                                                        .w(px(6.0))
                                                        .h_full()
                                                        .mr(px(6.0))
                                                        .flex_shrink_0()
                                                        .bg(pal.vault_glass_stripe)
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .items_center()
                                                .gap_2p5()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .w(px(28.0))
                                                        .h(px(28.0))
                                                        .rounded(px(999.0))
                                                        .bg(pal.amber_soft)
                                                        .border_1()
                                                        .border_color(pal.vault_border)
                                                        .flex_shrink_0()
                                                        .child(
                                                            Icon::new(IconName::Lock)
                                                                .with_size(px(14.0))
                                                                .text_color(pal.amber),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .whitespace_nowrap()
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text)
                                                        .child(hint_title),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .text_xs()
                                                        .text_color(pal.text_muted)
                                                        .child(format!("· {}", s.block_locked_card)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .flex_shrink_0()
                                                .when(bio_ready, |el| {
                                                    el.child(
                                                        UiButton::new(("blk-bio-unlock", lid.0))
                                                            .soft_amber()
                                                            .medium()
                                                            .pill()
                                                            .icon(IconName::ShieldCheck)
                                                            .label(bio_label)
                                                            .loading(bio_loading)
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                let _ = this.trigger_biometric_unlock(cx);
                                                            })),
                                                    )
                                                })
                                                .child(
                                                    UiButton::new(("blk-pass-unlock", lid.0))
                                                        .tone(if bio_ready {
                                                            ActionTone::Secondary
                                                        } else {
                                                            ActionTone::SoftAmber
                                                        })
                                                        .medium()
                                                        .pill()
                                                        .icon(if bio_ready {
                                                            IconName::Key
                                                        } else {
                                                            IconName::LockOpen
                                                        })
                                                        .label(s.vault_unlock_action)
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.open_vault_panel(window, cx);
                                                        })),
                                                ),
                                        ),
                                ),
                        )
                        .into_any_element(),
                );
                continue;
            }

            let status_strip = if show_header_bar {
                None
            } else {
                quiet_status.map(|(label, color)| {
                    div()
                        .h(px(22.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px(px(BLOCK_BODY_PX))
                        .pt(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(color)
                                .when(entry.is_locked(), |el| el.child(IconName::ShieldCheck))
                                .child(label),
                        )
                })
            };

            let tier2_out = self
                .vault
                .plugin_output(&block_id)
                .map(|p| (p.plugin_id.clone(), p.result.clone()));
            let tier1_out = self.tier1_plugin_outputs.get(&block_id).cloned();
            let active_plugin_out = tier2_out.or(tier1_out);

            let conflict_bar = self.render_conflict_bar(&entry, lid.0, &pal, cx);
            let is_unfocused_code_card = !is_focused
                && view_mode == BlockViewMode::Source
                && !entry.draft_text.trim().is_empty()
                && is_code_language(&entry.confirmed.lang)
                && !entry.confirmed.lang.trim().eq_ignore_ascii_case("mermaid");
            let code_surface_bg = if pal.is_dark { pal.bg_elev } else { pal.bg_inset };

            let live_editor = self
                .editor_pool
                .get(lid)
                .cloned()
                .filter(|ed| is_focused || ed.read(cx).is_composing());
            let has_live_editor = live_editor.is_some() && view_mode != BlockViewMode::Preview;
            let live_measure = has_live_editor.then(|| Rc::new(std::cell::RefCell::new(LiveCardMeasure::default())));

            let body = if view_mode == BlockViewMode::Preview {
                self.render_block_preview(lid.0, &entry, is_focused, true, None, &pal, cx)
            } else if view_mode == BlockViewMode::Split {
                let natural_height = !has_live_editor;
                let editor_pane = self.render_block_editor_or_lightweight(
                    lid,
                    &entry,
                    show_header_bar,
                    natural_height,
                    &pal,
                    cx,
                );
                let preview_pane = self.render_block_preview(
                    lid.0,
                    &entry,
                    is_focused,
                    natural_height,
                    live_measure.clone(),
                    &pal,
                    cx,
                );
                if natural_height {
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_stretch()
                        .child(div().flex_1().min_w_0().child(editor_pane))
                        .child(attach_test_card_probe(
                            div()
                                .id(("d-split-div", lid.0))
                                .relative()
                                .w(px(1.0))
                                .bg(pal.border_subtle),
                            &format!("{block_id}:split-div"),
                        ))
                        .child(div().flex_1().min_w_0().child(preview_pane))
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .child(editor_pane),
                        )
                        .child(attach_test_card_probe(
                            div()
                                .id(("d-split-div", lid.0))
                                .relative()
                                .w(px(1.0))
                                .h_full()
                                .bg(pal.border_subtle),
                            &format!("{block_id}:split-div"),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .child(preview_pane),
                        )
                        .into_any_element()
                }
            } else {
                self.render_block_editor_or_lightweight(
                    lid,
                    &entry,
                    show_header_bar,
                    !has_live_editor,
                    &pal,
                    cx,
                )
            };

            let show_find_bar = is_find_current || is_find_hit;
            let find_border = if is_find_current {
                pal.amber
            } else {
                pal.amber.opacity(0.45)
            };

            let card_rest_border = if is_find_current {
                pal.amber
            } else if is_focused {
                pal.border_focus
            } else if entry.is_locked() {
                pal.vault_border
            } else {
                pal.border_subtle
            };
            let card_hover_border = if is_find_current {
                pal.amber
            } else if entry.is_locked() {
                pal.amber.alpha(0.50)
            } else {
                pal.border_control
            };
            let card_hover_shadow = shadow_card_hover(&pal);

            let mut row_inner = div()
                .id(("row-hov", lid.0))
                .relative()
                .w_full()
                .max_w(px(780.0))
                .h_full()
                .when(has_live_editor, |el| el.flex().flex_col())
                .overflow_hidden()
                .rounded(px(R_CARD))
                .bg(if entry.is_locked() {
                    pal.vault_card_bg
                } else if is_unfocused_code_card {
                    code_surface_bg
                } else {
                    pal.bg_card
                })
                .border_1()
                .border_color(card_rest_border)
                .when(is_focused, |el| el.shadow(shadow_card_focus(&pal)))
                .when(!is_focused, |el| {
                    el.shadow(shadow_card_rest(&pal)).hover(move |h| {
                        h.border_color(card_hover_border)
                            .shadow(card_hover_shadow.clone())
                    })
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .when(show_find_bar, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(0.0))
                            .top(px(6.0))
                            .bottom(px(6.0))
                            .w(px(3.0))
                            .rounded(px(2.0))
                            .bg(find_border),
                    )
                });

            if has_live_editor {
                let acc = live_measure.expect("live_measure exists when has_live_editor");
                if let Some(hdr) = block_header_bar {
                    row_inner = row_inner.child(hdr);
                }
                if let Some(st) = status_strip {
                    row_inner = row_inner.child(st);
                }
                if let Some(bar) = conflict_bar {
                    let acc_c = acc.clone();
                    row_inner = row_inner.child(
                        div()
                            .relative()
                            .w_full()
                            .flex_shrink_0()
                            .child(bar)
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        acc_c.borrow_mut().conflict_h = f32::from(bounds.size.height);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    );
                }
                row_inner = row_inner.child(body);

                if let Some((pid, result)) = active_plugin_out {
                    let callbacks = self.build_plugin_output_callbacks(&block_id, &pid, cx);
                    let acc_p = acc.clone();
                    row_inner = row_inner.child(
                        div()
                            .relative()
                            .px(px(BLOCK_BODY_PX))
                            .pb_3()
                            .flex_shrink_0()
                            .child(render_declarative_plugin_result_interactive(
                                lid.0,
                                &pid,
                                &result,
                                self.mermaid_cache.clone(),
                                self.security_audit.clone(),
                                callbacks,
                                self.prefs.locale,
                            ))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        acc_p.borrow_mut().plugin_h = f32::from(bounds.size.height);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    );
                }

                row_inner = attach_test_card_probe(row_inner, &block_id);
                if let Some(ed_entity) = live_editor {
                    let m_bid = block_id.clone();
                    let m_pending = self.pending_measured_updates.clone();
                    let m_queued = self.measured_height_notify_queued.clone();
                    let m_weak = cx.entity().downgrade();
                    let fixed_top = (if show_header_bar { 32.0 } else { 0.0 })
                        + (if layout_key.has_status_strip { 22.0 } else { 0.0 });
                    let min_card_h = if show_header_bar { 82.0 } else { 48.0 };
                    row_inner = row_inner.child(
                        canvas(
                            move |_, window, cx| {
                                let ed_body_h = measure_focused_editor_body_height(ed_entity.read(cx));
                                let m = acc.borrow();
                                let body_h = ed_body_h.max(m.preview_body_h);
                                if body_h <= 0.0 {
                                    return;
                                }
                                let measured_total = (CARD_OUTER_CHROME_Y
                                    + fixed_top
                                    + m.conflict_h
                                    + body_h
                                    + m.plugin_h)
                                    .ceil()
                                    .max(min_card_h);
                                queue_measured_card_height(
                                    &m_bid,
                                    layout_key,
                                    height_px,
                                    measured_total,
                                    &m_pending,
                                    &m_queued,
                                    &m_weak,
                                    window,
                                );
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );
                }
            } else {
                let mut card_flow = div().relative().w_full().min_w_0().flex().flex_col();
                if let Some(hdr) = block_header_bar {
                    card_flow = card_flow.child(hdr);
                }
                if let Some(st) = status_strip {
                    card_flow = card_flow.child(st);
                }
                if let Some(bar) = conflict_bar {
                    card_flow = card_flow.child(bar);
                }
                card_flow = card_flow.child(body);
                if let Some((pid, result)) = active_plugin_out {
                    let callbacks = self.build_plugin_output_callbacks(&block_id, &pid, cx);
                    card_flow = card_flow.child(
                        div().px(px(BLOCK_BODY_PX)).pb_3().flex_shrink_0().child(
                            render_declarative_plugin_result_interactive(
                                lid.0,
                                &pid,
                                &result,
                                self.mermaid_cache.clone(),
                                self.security_audit.clone(),
                                callbacks,
                                self.prefs.locale,
                            ),
                        ),
                    );
                }

                let lang_lower_for_measure = entry.confirmed.lang.trim().to_ascii_lowercase();
                let is_code_for_measure = is_code_language(&lang_lower_for_measure);
                let is_md_or_mermaid = matches!(
                    lang_lower_for_measure.as_str(),
                    "markdown" | "md" | "mermaid"
                );
                let is_empty_for_measure = entry.draft_text.trim().is_empty();
                let uses_text_view = !is_empty_for_measure
                    && (view_mode != BlockViewMode::Source
                        || is_md_or_mermaid
                        || is_code_for_measure);
                let is_async_text_view = uses_text_view && entry.draft_text.len() > 3800;
                let fixed_chrome_h = (if show_header_bar { 32.0 } else { 0.0 })
                    + (if layout_key.has_status_strip { 22.0 } else { 0.0 })
                    + (if is_unfocused_code_card && !show_header_bar {
                        28.0
                    } else {
                        0.0
                    });
                let min_card_h = if is_code_for_measure {
                    if show_header_bar { 82.0 } else { 56.0 }
                } else if show_header_bar {
                    82.0
                } else {
                    48.0
                };
                let m_bid = block_id.clone();
                let m_pending = self.pending_measured_updates.clone();
                let m_queued = self.measured_height_notify_queued.clone();
                let m_weak = cx.entity().downgrade();
                card_flow = card_flow.child(
                    canvas(
                        move |bounds, window, _| {
                            #[cfg(test)]
                            TEST_FLOW_BOUNDS.with(|m| {
                                m.borrow_mut().insert(m_bid.clone(), bounds);
                            });
                            let flow_w = f32::from(bounds.size.width);
                            let flow_h = f32::from(bounds.size.height);
                            if flow_w <= 1.0 || flow_h <= 0.0 || !flow_h.is_finite() {
                                return;
                            }
                            if is_async_text_view && flow_h < fixed_chrome_h + 20.0 {
                                return;
                            }
                            let measured_total =
                                (flow_h + CARD_OUTER_CHROME_Y).ceil().max(min_card_h);
                            queue_measured_card_height(
                                &m_bid,
                                layout_key,
                                height_px,
                                measured_total,
                                &m_pending,
                                &m_queued,
                                &m_weak,
                                window,
                            );
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );

                row_inner = row_inner.child(card_flow);
                row_inner = attach_test_card_probe(row_inner, &block_id);
            }

            let drop_block_id = block_id.clone();
            row_inner = row_inner.on_drop(cx.listener(
                move |this, paths: &ExternalPaths, window, cx| {
                    if this.handle_block_external_paths_drop(&drop_block_id, paths, window, cx) {
                        cx.notify();
                    }
                },
            ));

            out.push(
                div()
                    .id(("d-card", lid.0))
                    .w_full()
                    .h(px(height_px))
                    .px_6()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(780.0))
                            .h_full()
                            .py(px(4.0))
                            .child(row_inner),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    fn attach_inline_task_toggle(
        &self,
        md_view: gpui_kit::base::text::TextView,
        block_id: String,
        enabled: bool,
        cx: &Context<Self>,
    ) -> gpui_kit::base::text::TextView {
        if !enabled {
            return md_view;
        }
        let weak_self = cx.entity().downgrade();
        md_view.on_task_toggle(move |ev, window, app| {
            let Some(entity) = weak_self.upgrade() else {
                return;
            };
            let marker_range = ev.marker_range();
            let next_checked = ev.checked();
            entity.update(app, |this, cx| {
                let Some(cur) = this.sync.block(&block_id) else {
                    return;
                };
                let text = &cur.draft_text;
                if marker_range.start < marker_range.end
                    && marker_range.end <= text.len()
                    && text.is_char_boundary(marker_range.start)
                    && text.is_char_boundary(marker_range.end)
                    && matches!(
                        &text[marker_range.start..marker_range.end],
                        "[ ]" | "[x]" | "[X]"
                    )
                {
                    let replacement = if next_checked { "[x]" } else { "[ ]" };
                    let mut updated = String::with_capacity(text.len() + 3);
                    updated.push_str(&text[..marker_range.start]);
                    updated.push_str(replacement);
                    updated.push_str(&text[marker_range.end..]);
                    if this.sync.on_local_edit(&block_id, updated.clone()) {
                        if let Some(&eid) = this.id_map.get(&block_id) {
                            if let Some(ed) = this.editor_pool.get(eid).cloned() {
                                ed.update(cx, |st, cx| st.set_value(updated, window, cx));
                            }
                        }
                        this.dispatch_save_for_block(&block_id);
                        cx.notify();
                    }
                }
            });
        })
    }

    fn render_block_editor_or_lightweight(
        &self,
        lid: BlockId,
        entry: &BlockSyncEntry,
        has_header_bar: bool,
        natural_height: bool,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let block_id = entry.confirmed.id.clone();
        let is_focused = self.focused_block_id.as_deref() == Some(block_id.as_str());
        let pooled_active = self.editor_pool.get(lid).cloned().filter(|ed| {
            is_focused || ed.read(cx).is_composing()
        });
        if let Some(editor_state) = pooled_active {
            let focus_id = block_id.clone();
            let paste_block_id = block_id;
            let paste_editor = editor_state.clone();
            let is_code = is_code_language(&entry.confirmed.lang);
            let mut ed = gpui_kit::component::input::Editor::new(&editor_state)
                .appearance(false)
                .bordered(false)
                .h(relative(1.0));
            if !is_code {
                ed = ed
                    .gutter_style(GutterStyle::default().with_gap(px(0.0)))
                    .font_family(cx.theme().font_family.clone())
                    .text_base()
                    .line_height(relative(1.6));
            }
            div()
                .id(("d-ed-host", lid.0))
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .pl(px(if is_code {
                    EDITOR_HOST_CODE_PL
                } else {
                    EDITOR_HOST_PROSE_PL
                }))
                .pr(px(EDITOR_HOST_PR))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.focused_block_id.as_deref() != Some(focus_id.as_str()) {
                            this.focus_block(&focus_id, window, cx);
                        }
                    }),
                )
                .capture_action(cx.listener(
                    move |this, _: &gpui_kit::component::input::Paste, window, cx| {
                        if this.handle_block_editor_paste(&paste_block_id, &paste_editor, window, cx)
                        {
                            cx.stop_propagation();
                            cx.notify();
                        }
                    },
                ))
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if matches!(
                        ev.keystroke.key.as_str(),
                        "up" | "down" | "enter" | "pageup" | "pagedown" | "home" | "end"
                    ) {
                        this.pending_scroll_caret_into_view = true;
                        cx.notify();
                    }
                }))
                .child(ed)
                .into_any_element()
        } else {
            let click_id = block_id.clone();
            let lang_lower = entry.confirmed.lang.trim().to_ascii_lowercase();
            let is_code = is_code_language(&lang_lower);
            let is_markdown_or_mermaid =
                matches!(lang_lower.as_str(), "markdown" | "md" | "mermaid");

            if entry.draft_text.trim().is_empty() {
                attach_test_content_probe(
                    div()
                        .id(("d-light", lid.0))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .cursor_text()
                        .text_base()
                        .line_height(relative(1.6))
                        .text_color(pal.text_muted)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.focus_block(&click_id, window, cx);
                            }),
                        ),
                    &block_id,
                )
                .child(block_editor_placeholder(self.prefs.locale))
                .into_any_element()
            } else if is_markdown_or_mermaid {
                let full_md = if lang_lower == "mermaid" {
                    wrap_fenced_code("mermaid", &excerpt(&entry.draft_text, 65_536))
                } else {
                    excerpt(&entry.draft_text, 65_536)
                };
                let can_toggle_tasks = lang_lower != "mermaid" && entry.draft_text.len() <= 65_536;
                let piclist_resolver =
                    if !entry.is_locked() && matches!(lang_lower.as_str(), "markdown" | "md") {
                        self.bridge
                            .piclist
                            .markdown_resolver(self.bridge.cmd_tx.clone())
                    } else {
                        None
                    };
                let md_view = build_safe_markdown_view_with_piclist(
                    ("d-light-md", lid.0),
                    full_md,
                    self.mermaid_cache.clone(),
                    self.security_audit.clone(),
                    pal.is_dark,
                    self.prefs.locale,
                    piclist_resolver,
                )
                .selectable(false);
                let probe_id = block_id.clone();
                let md_view =
                    self.attach_inline_task_toggle(md_view, block_id, can_toggle_tasks, cx);
                attach_test_content_probe(
                    div()
                        .id(("d-light", lid.0))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .cursor_text()
                        .text_base()
                        .line_height(relative(1.6))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus_block(&click_id, window, cx);
                        })),
                    &probe_id,
                )
                .child(md_view)
                .into_any_element()
            } else if is_code {
                let display_code = excerpt(&entry.draft_text, 65_536);
                let fenced = wrap_fenced_code(&lang_lower, &display_code);
                let code_bg = if pal.is_dark { pal.bg_elev } else { pal.bg_inset };
                let inner_code_style = gpui_kit::StyleRefinement::default()
                    .border_0()
                    .rounded_none()
                    .py(px(BLOCK_BODY_PY))
                    .px(px(BLOCK_BODY_PX))
                    .text_size(cx.theme().mono_font_size)
                    .line_height(relative(1.5));
                let tv_style = gpui_kit::base::text::TextViewStyle::default()
                    .with_foreground(pal.text)
                    .with_muted_foreground(pal.text_muted)
                    .with_code_background(code_bg)
                    .with_border(gpui_kit::transparent_black())
                    .with_dark(pal.is_dark)
                    .with_code_block(inner_code_style);
                let mut code_view = gpui_kit::base::text::TextView::markdown(
                    ("d-light-code", lid.0),
                    fenced,
                )
                .style(tv_style)
                .selectable(false)
                .code_block_actions(|_, _, _| div().into_any_element());
                if lang_lower == "json" {
                    let pal_hl = *pal;
                    code_view = code_view.code_block_highlighter(move |cb| {
                        highlight_json_tokens(cb.code().as_ref(), &pal_hl)
                    });
                }
                let code_hdr_probe = format!("{block_id}:code-hdr");
                div()
                    .id(("d-light", lid.0))
                    .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.focus_block(&click_id, window, cx);
                        }),
                    )
                    .when(!has_header_bar, |el| {
                        el.child(
                            div()
                                .id(("d-light-code-hdr", lid.0))
                                .h(px(28.0))
                                .flex_shrink_0()
                                .px(px(BLOCK_BODY_PX))
                                .flex()
                                .items_center()
                                .justify_between()
                                .border_b_1()
                                .border_color(pal.border_subtle)
                                .child(attach_test_card_probe(
                                    div()
                                        .id(("d-light-code-hdr-lbl", lid.0))
                                        .relative()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(lang_display_name(&entry.confirmed.lang)),
                                    &code_hdr_probe,
                                )),
                        )
                    })
                    .child(
                        div()
                            .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                            .w_full()
                            .min_w_0()
                            .child(code_view),
                    )
                    .into_any_element()
            } else {
                let display_text = excerpt(&entry.draft_text, 65_536);
                attach_test_content_probe(
                    div()
                        .id(("d-light", lid.0))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .cursor_text()
                        .text_base()
                        .line_height(relative(1.6))
                        .text_color(pal.text)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.focus_block(&click_id, window, cx);
                            }),
                        ),
                    &block_id,
                )
                .child(display_text)
                .into_any_element()
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_block_preview(
        &self,
        seed: u64,
        entry: &BlockSyncEntry,
        is_focused: bool,
        natural_height: bool,
        split_measure: Option<Rc<std::cell::RefCell<LiveCardMeasure>>>,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let block_id = entry.confirmed.id.clone();
        let click_id = block_id.clone();
        let lang_lower = entry.confirmed.lang.trim().to_ascii_lowercase();
        let draft = excerpt(&entry.draft_text, 65_536);
        let split_is_empty = entry.draft_text.trim().is_empty();

        let wrap_split_measured =
            |inner: AnyElement, bid: &str, measure: &Option<Rc<std::cell::RefCell<LiveCardMeasure>>>| {
                if measure.is_some() || cfg!(test) {
                    let acc = measure.clone();
                    #[cfg(test)]
                    let test_bid = bid.to_string();
                    #[cfg(not(test))]
                    let _ = bid;
                    div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .child(inner)
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    #[cfg(test)]
                                    TEST_FLOW_BOUNDS.with(|m| {
                                        m.borrow_mut()
                                            .insert(format!("{test_bid}:split-preview"), bounds);
                                    });
                                    if let Some(ref acc) = acc {
                                        let h = f32::from(bounds.size.height);
                                        if split_is_empty || h > 4.0 {
                                            acc.borrow_mut().preview_body_h =
                                                h + 2.0 * BLOCK_BODY_PY;
                                        }
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .into_any_element()
                } else {
                    inner
                }
            };

        let attach_preview_focus =
            |el: gpui_kit::Stateful<gpui_kit::Div>, target_id: String, cx: &mut Context<Self>| {
                el.when(!is_focused, |el| {
                    el.cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus_block(&target_id, window, cx);
                        }))
                })
            };

        if lang_lower == "mermaid" {
            let wrapped = wrap_fenced_code("mermaid", &draft);
            let tv = build_safe_markdown_view_themed_localized(
                ("d-preview", seed),
                wrapped,
                self.mermaid_cache.clone(),
                self.security_audit.clone(),
                pal.is_dark,
                self.prefs.locale,
            )
            .selectable(is_focused)
            .into_any_element();
            return attach_test_content_probe(
                attach_preview_focus(
                    div()
                        .id(("d-prev-wrap", seed))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY))
                        .text_base()
                        .line_height(relative(1.6)),
                    click_id,
                    cx,
                ),
                &block_id,
            )
            .child(wrap_split_measured(tv, &block_id, &split_measure))
            .into_any_element();
        }

        if is_code_language(&lang_lower) {
            let wrapped = wrap_fenced_code(&lang_lower, &draft);
            let inner_code_style = gpui_kit::StyleRefinement::default()
                .border_0()
                .rounded_none()
                .p(px(0.0))
                .text_size(cx.theme().mono_font_size)
                .line_height(relative(1.5));
            let tv_style = gpui_kit::base::text::TextViewStyle::default()
                .with_foreground(pal.text)
                .with_muted_foreground(pal.text_muted)
                .with_code_background(gpui_kit::transparent_black())
                .with_border(gpui_kit::transparent_black())
                .with_dark(pal.is_dark)
                .with_code_block(inner_code_style);
            let tv = gpui_kit::base::text::TextView::markdown(("d-code-prev", seed), wrapped)
                .style(tv_style)
                .selectable(is_focused)
                .code_block_actions(|_, _, _| div().into_any_element())
                .into_any_element();
            return attach_test_content_probe(
                attach_preview_focus(
                    div()
                        .id(("d-prev-wrap", seed))
                        .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                        .w_full()
                        .min_w_0()
                        .px(px(BLOCK_BODY_PX))
                        .py(px(BLOCK_BODY_PY)),
                    click_id,
                    cx,
                ),
                &block_id,
            )
            .child(wrap_split_measured(tv, &block_id, &split_measure))
            .into_any_element();
        }

        let can_toggle_tasks = entry.draft_text.len() <= 65_536;
        let piclist_resolver =
            if !entry.is_locked() && matches!(lang_lower.as_str(), "markdown" | "md") {
                self.bridge
                    .piclist
                    .markdown_resolver(self.bridge.cmd_tx.clone())
            } else {
                None
            };
        let md_view = build_safe_markdown_view_with_piclist(
            ("d-preview", seed),
            draft,
            self.mermaid_cache.clone(),
            self.security_audit.clone(),
            pal.is_dark,
            self.prefs.locale,
            piclist_resolver,
        )
        .selectable(is_focused);
        let probe_id = block_id.clone();
        let md_view = self.attach_inline_task_toggle(md_view, block_id, can_toggle_tasks, cx);

        attach_test_content_probe(
            attach_preview_focus(
                div()
                    .id(("d-prev-wrap", seed))
                    .when(!natural_height, |el| el.flex_1().min_h_0().overflow_hidden())
                    .w_full()
                    .min_w_0()
                    .px(px(BLOCK_BODY_PX))
                    .py(px(BLOCK_BODY_PY))
                    .text_base()
                    .line_height(relative(1.6)),
                click_id,
                cx,
            ),
            &probe_id,
        )
        .child(wrap_split_measured(
            md_view.into_any_element(),
            &probe_id,
            &split_measure,
        ))
        .into_any_element()
    }

    fn render_conflict_bar(
        &mut self,
        entry: &BlockSyncEntry,
        seed: u64,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = t(self.prefs.locale);
        let block_id = entry.confirmed.id.clone();
        match &entry.conflict {
            Some(ConflictState::SingleLeafStale { remote_content, .. }) => {
                let remote_text = if entry.is_locked() {
                    if let Some(leaf) = entry.confirmed.versions.last() {
                        self.vault
                            .decrypt_version(&block_id, leaf)
                            .map(|z| z.as_str().to_string())
                            .unwrap_or_else(|_| remote_content.clone())
                    } else {
                        remote_content.clone()
                    }
                } else {
                    remote_content.clone()
                };
                let b_mine = block_id.clone();
                let b_merge = block_id.clone();
                let b_remote = block_id;
                let merged_payload = format!("{}\n---\n{}", entry.draft_text, remote_text);
                let remote_keep = remote_text.clone();
                let diff = compute_inline_word_diff(&remote_text, &entry.draft_text);

                Some(
                    div()
                        .mx_3()
                        .my_1()
                        .p_3()
                        .rounded(px(8.0))
                        .bg(pal.amber_soft)
                        .border_1()
                        .border_color(pal.amber.opacity(0.45))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.amber)
                                        .child(s.mismatch_notice),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            UiButton::new(("cf-mine", seed))
                                                .secondary()
                                                .compact()
                                                .pill()
                                                .label(s.mismatch_save_over)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this
                                                        .sync
                                                        .confirm_single_leaf_overwrite(&b_mine)
                                                        .is_ok()
                                                    {
                                                        // Route cleanly via dispatch_save_for_block so Tier 2 re-encrypts!
                                                        let _ = this.sync.on_local_edit(
                                                            &b_mine,
                                                            this.sync
                                                                .block(&b_mine)
                                                                .map(|e| e.draft_text.clone())
                                                                .unwrap_or_default(),
                                                        );
                                                        this.dispatch_save_for_block(&b_mine);
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                        .child(
                                            UiButton::new(("cf-remote", seed))
                                                .secondary()
                                                .compact()
                                                .pill()
                                                .label(s.mismatch_discard_reload)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let rk = remote_keep.clone();
                                                    let _ = this.sync.on_local_edit(&b_remote, rk.clone());
                                                    if let Some(&lid) = this.id_map.get(&b_remote) {
                                                        if let Some(ed) = this.editor_pool.get(lid).cloned() {
                                                            ed.update(cx, |st, cx| st.set_value(rk.clone(), window, cx));
                                                        }
                                                    }
                                                    if this
                                                        .sync
                                                        .confirm_single_leaf_overwrite(&b_remote)
                                                        .is_ok()
                                                    {
                                                        this.dispatch_save_for_block(&b_remote);
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            UiButton::new(("cf-merge", seed))
                                                .soft_accent()
                                                .compact()
                                                .pill()
                                                .label(s.conflict_commit_merged)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.resolve_conflict_merge(
                                                        &b_merge,
                                                        merged_payload.clone(),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(render_inline_word_diff_lines(
                            seed + 7,
                            &diff,
                            Some(s.conflict_other_device),
                            Some(s.conflict_shown),
                            cx,
                        ))
                        .into_any_element(),
                )
            }
            Some(ConflictState::MultiLeafFork { versions, .. }) => {
                let mut parts: Vec<String> = Vec::new();
                for v in versions {
                    if v.is_locked {
                        if let Ok(pt) = self.vault.decrypt_version(&block_id, v) {
                            parts.push(pt.as_str().to_string());
                        }
                    } else if let Some(ref text) = v.content {
                        parts.push(text.clone());
                    }
                }
                let combined = if parts.is_empty() {
                    s.conflict_unavailable.to_string()
                } else {
                    parts.join("\n---\n")
                };
                let b_merge = block_id;
                let merged_payload = if entry.draft_text.is_empty() {
                    combined.clone()
                } else {
                    format!("{}\n---\n{}", entry.draft_text, combined)
                };
                let diff = compute_inline_word_diff(&combined, &entry.draft_text);

                Some(
                    div()
                        .mx_3()
                        .my_1()
                        .p_3()
                        .rounded(px(8.0))
                        .bg(pal.red_soft)
                        .border_1()
                        .border_color(pal.red.opacity(0.45))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.red)
                                        .child(format!(
                                            "{} ({})",
                                            s.conflict_title,
                                            versions.len()
                                        )),
                                )
                                .child(
                                    UiButton::new(("fork-resolve", seed))
                                        .primary()
                                        .compact()
                                        .pill()
                                        .label(s.conflict_commit_merged)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.resolve_conflict_merge(
                                                &b_merge,
                                                merged_payload.clone(),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .child(render_inline_word_diff_lines(
                            seed + 13,
                            &diff,
                            Some(s.conflict_other_device),
                            Some(s.conflict_shown),
                            cx,
                        ))
                        .into_any_element(),
                )
            }
            Some(ConflictState::RemoteDeleted) => Some(
                div()
                    .mx_3()
                    .my_1()
                    .px_3()
                    .py_2()
                    .rounded(px(6.0))
                    .bg(pal.red_soft)
                    .text_xs()
                    .text_color(pal.red)
                    .child(t(self.prefs.locale).vault_deleted_by_peer.to_string())
                    .into_any_element(),
            ),
            None => None,
        }
    }

    fn build_plugin_output_callbacks(
        &self,
        block_id: &str,
        _plugin_id: &str,
        cx: &mut Context<Self>,
    ) -> PluginActionCallbacks {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let b_rep = block_id.to_string();
        let b_ins = block_id.to_string();
        let b_dis = block_id.to_string();

        PluginActionCallbacks::default()
            .with_apply_replace(move |new_content, new_lang, window, cx| {
                let target = b_rep.clone();
                e1.update(cx, |this, cx| {
                    if this.sync.on_local_edit(&target, new_content.clone()) {
                        if let Some(&lid) = this.id_map.get(&target) {
                            if let Some(ed) = this.editor_pool.get(lid).cloned() {
                                ed.update(cx, |st, cx| st.set_value(new_content, window, cx));
                            }
                        }
                        this.dispatch_save_for_block(&target);
                    }
                    if let Some(ref lang) = new_lang {
                        this.bridge.send(BgCommand::PatchBlockLang {
                            block_id: target.clone(),
                            lang: lang.clone(),
                        });
                    }
                    cx.notify();
                });
            })
            .with_insert_block(move |_title, lang, content, _pos, _win, cx| {
                let target = b_ins.clone();
                e2.update(cx, |this, _| {
                    if let Some(buf_id) = this.sync.active_buffer_id().map(ToOwned::to_owned) {
                        this.bridge.send(BgCommand::CreateBlock {
                            buffer_id: buf_id,
                            lang: lang.unwrap_or_else(|| "markdown".to_string()),
                            after_id: Some(target.clone()),
                            focus_after: true,
                        });
                        let _ = content;
                    }
                });
            })
            .with_dismiss(move |_win, cx| {
                let target = b_dis.clone();
                e3.update(cx, |this, cx| {
                    this.tier1_plugin_outputs.remove(&target);
                    this.vault.clear_plugin_output(&target);
                    this.bump_plugin_output_rev(&target);
                    cx.notify();
                });
            })
            .with_copied(move |_text, window, cx| {
                e4.update(cx, |this, cx| {
                    this.push_toast(t(this.prefs.locale).common_copied, window, cx);
                });
            })
    }

    fn render_sidebar(
        &self,
        buffers: &[crate::protocol::BufferDto],
        active_buf: Option<&str>,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = t(self.prefs.locale);
        let trash_badge = if self.sync.trash_pending_confirm() > 0 {
            self.sync.trash_pending_confirm()
        } else {
            self.sync.trash_count()
        };

        let sidebar_w = self.prefs.sidebar_width.clamp(180.0, 320.0);
        div()
            .id("editorial-sidebar")
            .w(px(sidebar_w))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(pal.bg_elev)
            .border_r_1()
            .border_color(pal.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(px(18.0))
                    .pr(px(14.0))
                    .py_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child(s.sidebar_title),
                    )
                    .child(
                        UiButton::new("sb-new-buf")
                            .ghost()
                            .compact()
                            .icon(IconName::Plus)
                            .tooltip(s.sidebar_create)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_new_buffer_modal(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("sb-buffers-scroll")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .px_2()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(buffers.iter().enumerate().map(|(ix, buf)| {
                        let is_active = active_buf == Some(buf.id.as_str());
                        let is_menu_open =
                            self.sidebar_menu_buffer_id.as_deref() == Some(buf.id.as_str());
                        let bid = buf.id.clone();
                        let bid_rclick = buf.id.clone();
                        let bid_more = buf.id.clone();
                        let bid_measure = buf.id.clone();
                        let count = buf.block_count.unwrap_or(0);
                        let sb_anchor_map = self.sidebar_anchor_bounds.clone();
                        let weak_sb = cx.entity().downgrade();
                        let group_name = SharedString::from(format!("sb-buf-grp-{ix}"));

                        div()
                            .id(("sb-buf-row", ix))
                            .group(group_name.clone())
                            .relative()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .border_1()
                            .cursor_pointer()
                            .when(is_active, |el| {
                                el.bg(if pal.is_dark {
                                    pal.bg_control
                                } else {
                                    pal.bg_card
                                })
                                .border_color(if pal.is_dark {
                                    pal.glass_rim
                                } else {
                                    pal.border_subtle
                                })
                                .shadow(shadow_control(pal))
                            })
                            .when(!is_active, |el| {
                                el.border_color(transparent_black())
                                    .hover(|h| h.bg(pal.bg_hover))
                                    .active(|a| a.bg(pal.bg_active))
                            })
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.clear_overflow_menu_state();
                                    this.sidebar_menu_buffer_id = Some(bid_rclick.clone());
                                    cx.notify();
                                }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.switch_buffer(bid.clone(), cx);
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_sm()
                                    .font_weight(if is_active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_active {
                                        pal.text
                                    } else {
                                        pal.text_secondary
                                    })
                                    .child(buf.name.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .relative()
                                            .child(
                                                canvas(
                                                    move |bounds, window, _| {
                                                        let mut map = sb_anchor_map.borrow_mut();
                                                        let prev =
                                                            map.insert(bid_measure.clone(), bounds);
                                                        if is_menu_open {
                                                            let scrolled_y = prev.is_some_and(|p| {
                                                                (p.origin.y - bounds.origin.y).abs()
                                                                    > px(2.0)
                                                            });
                                                            let moved_x = prev.map_or(true, |p| {
                                                                (p.origin.x - bounds.origin.x).abs()
                                                                    > px(0.5)
                                                            });
                                                            if scrolled_y {
                                                                let weak = weak_sb.clone();
                                                                let expected = bid_measure.clone();
                                                                window.on_next_frame(move |_, cx| {
                                                                    let _ = weak.update(cx, |this, cx| {
                                                                        if this
                                                                            .sidebar_menu_buffer_id
                                                                            .as_deref()
                                                                            == Some(expected.as_str())
                                                                        {
                                                                            this.sidebar_menu_buffer_id =
                                                                                None;
                                                                            cx.notify();
                                                                        }
                                                                    });
                                                                });
                                                            } else if moved_x {
                                                                window.request_animation_frame();
                                                            }
                                                        }
                                                    },
                                                    |_, _, _, _| {},
                                                )
                                                .absolute()
                                                .size_full()
                                                .top_0()
                                                .left_0(),
                                            )
                                            .child(
                                                div()
                                                    .id(("sb-buf-more", ix))
                                                    .w(px(22.0))
                                                    .h(px(22.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(6.0))
                                                    .cursor_pointer()
                                                    .when(!is_menu_open && !is_active, |el| {
                                                        el.opacity(0.0).group_hover(
                                                            group_name.clone(),
                                                            |s| s.opacity(1.0),
                                                        )
                                                    })
                                                    .hover(|h| h.bg(pal.bg_hover))
                                                    .active(|a| a.bg(pal.bg_active))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| {
                                                            cx.stop_propagation();
                                                        },
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.clear_overflow_menu_state();
                                                            this.sidebar_menu_buffer_id = if this
                                                                .sidebar_menu_buffer_id
                                                                .as_deref()
                                                                == Some(bid_more.as_str())
                                                            {
                                                                None
                                                            } else {
                                                                Some(bid_more.clone())
                                                            };
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(
                                                        Icon::new(IconName::Ellipsis)
                                                            .with_size(px(13.0))
                                                            .text_color(pal.text_secondary),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.text_muted)
                                            .font_features(tnum_features())
                                            .child(count.to_string()),
                                    ),
                            )
                    })),
            )
            .child({
                let trash_label = if trash_badge > 0 {
                    format_count(s.topbar_trash_count, trash_badge)
                } else {
                    s.topbar_trash.to_string()
                };
                let trash_active = self.active_drawer == ActiveDrawer::Trash;
                let plugins_active = self.active_modal == ActiveModal::PluginsManager;
                let devices_active = self.active_modal == ActiveModal::DevicesAndSpace
                    || self.active_drawer == ActiveDrawer::DevicesAndSpace;
                let shortcuts_active = self.active_modal == ActiveModal::Shortcuts;

                let nav_row = |id: &'static str,
                               icon: IconName,
                               label: String,
                               badge: Option<String>,
                               active: bool,
                               badge_warn: bool| {
                    div()
                        .id(id)
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .border_1()
                        .cursor_pointer()
                        .when(active, |el| {
                            el.bg(if pal.is_dark {
                                pal.bg_control
                            } else {
                                pal.bg_card
                            })
                            .border_color(if pal.is_dark {
                                pal.glass_rim
                            } else {
                                pal.border_subtle
                            })
                            .shadow(shadow_control(pal))
                        })
                        .when(!active, |el| {
                            el.border_color(transparent_black())
                                .hover(|h| h.bg(pal.bg_hover))
                                .active(|a| a.bg(pal.bg_active))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(16.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .text_sm()
                                        .text_color(if active {
                                            pal.text
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(icon),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(if active {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if active {
                                            pal.text
                                        } else {
                                            pal.text_secondary
                                        })
                                        .child(label),
                                ),
                        )
                        .when_some(badge, |el, b| {
                            el.child(
                                div()
                                    .text_xs()
                                    .font_features(tnum_features())
                                    .text_color(if badge_warn { pal.amber } else { pal.text_muted })
                                    .child(b),
                            )
                        })
                };

                let _ = trash_label;
                div()
                    .px_2()
                    .pt_2()
                    .pb(px(28.0))
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        nav_row(
                            "sb-nav-trash",
                            IconName::Trash,
                            s.topbar_trash.to_string(),
                            (trash_badge > 0).then(|| trash_badge.to_string()),
                            trash_active,
                            self.sync.trash_pending_confirm() > 0,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_drawer(ActiveDrawer::Trash, cx);
                        })),
                    )
                    .child(
                        nav_row(
                            "sb-nav-plugins",
                            IconName::Puzzle,
                            s.topbar_plugins.to_string(),
                            None,
                            plugins_active,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_plugins_modal(cx);
                        })),
                    )
                    .child(
                        nav_row(
                            "sb-nav-devices",
                            IconName::Laptop,
                            s.devices_title.to_string(),
                            None,
                            devices_active,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                        })),
                    )
                    .child(
                        nav_row(
                            "sb-nav-shortcuts",
                            IconName::Keyboard,
                            s.topbar_shortcuts.to_string(),
                            None,
                            shortcuts_active,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_overflow_menu_state();
                            this.sidebar_menu_buffer_id = None;
                            this.active_modal = ActiveModal::Shortcuts;
                            cx.notify();
                        })),
                    )
            })
            .into_any_element()
    }

    fn render_overflow_menu_overlay(
        &mut self,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(block_id) = self.overflow_menu_block_id.clone() else {
            return Vec::new();
        };
        if let Some(open_y) = self.overflow_menu_open_scroll_y {
            if (self.scroll_handle.offset().y - open_y).abs() > px(2.0) {
                self.clear_overflow_menu_state();
                return Vec::new();
            }
        }
        let Some((is_first_block, is_last_block, is_blk_locked, heads, block_lang)) = ({
            let ordered = self.sync.ordered_blocks();
            ordered
                .iter()
                .position(|entry| entry.confirmed.id == block_id)
                .and_then(|ix| {
                    let entry = ordered[ix];
                    if entry.is_locked() && self.vault.is_locked() {
                        None
                    } else {
                        Some((
                            ix == 0,
                            ix + 1 == ordered.len(),
                            entry.is_locked(),
                            entry.confirmed.head_op_ids.clone(),
                            entry.confirmed.lang.clone(),
                        ))
                    }
                })
        }) else {
            return Vec::new();
        };
        let Some(trigger_bounds) = self
            .overflow_anchor_bounds
            .borrow()
            .get(&block_id)
            .copied()
            .filter(|b| b.size.width > px(0.0) && b.size.height > px(0.0))
        else {
            return Vec::new();
        };

        let s = t(self.prefs.locale);
        let lid = self.local_id_for(&block_id);
        let menu_data = build_block_plugin_menu_groups(
            self.prefs.locale,
            &block_lang,
            is_blk_locked,
            !self.vault.is_locked(),
            &self.plugin_manager.catalog,
        );
        let has_plugin_output = self.tier1_plugin_outputs.contains_key(&block_id)
            || self.vault.plugin_output(&block_id).is_some();
        let show_plugins_row = menu_data.total_actions > 0
            || has_plugin_output
            || !self.plugin_manager.catalog.is_empty();

        let b_hist = block_id.clone();
        let b_lock = block_id.clone();
        let b_up = block_id.clone();
        let b_dn = block_id.clone();
        let b_new = block_id.clone();
        let b_del = block_id.clone();
        let b_out = block_id.clone();
        let b_out_sub = block_id.clone();

        let primary_bounds_cell = self.overflow_menu_bounds.clone();
        let sub_bounds_for_primary = self.overflow_plugins_submenu_bounds.clone();
        let sub_trigger_bounds_cell = self.overflow_plugins_trigger_bounds.clone();
        let primary_bounds_for_sub = self.overflow_menu_bounds.clone();
        let sub_bounds_cell = self.overflow_plugins_submenu_bounds.clone();

        let hover_close_sub = || {
            cx.listener(|this, &hovered, _, cx| {
                if hovered
                    && this.overflow_plugins_submenu_open
                    && this.overflow_plugin_filter_query.trim().is_empty()
                {
                    this.overflow_plugins_submenu_open = false;
                    *this.overflow_plugins_submenu_bounds.borrow_mut() = None;
                    cx.notify();
                }
            })
        };

        let mut menu_panel = ui_popover_surface(("ov-popover", lid.0), R_POPOVER, pal)
            .w(px(218.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(6.0))
            .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                let inside_sub = sub_bounds_for_primary
                    .borrow()
                    .is_some_and(|b| b.contains(&ev.position));
                if !trigger_bounds.contains(&ev.position)
                    && !inside_sub
                    && this.overflow_menu_block_id.as_deref() == Some(b_out.as_str())
                {
                    this.clear_overflow_menu_state();
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        *primary_bounds_cell.borrow_mut() = Some(bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .when(!is_blk_locked, |el| {
                let b_reader_ov = block_id.clone();
                el.child(
                    render_menu_item(
                        ("ov-reader", lid.0),
                        IconName::BookOpen,
                        s.topbar_reader,
                        false,
                        false,
                        pal,
                    )
                    .on_hover(hover_close_sub())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.clear_overflow_menu_state();
                        this.open_reader_for_block(&b_reader_ov, window, cx);
                    })),
                )
            })
            .child(
                render_menu_item(
                    ("ov-hist", lid.0),
                    IconName::Clock,
                    s.block_history,
                    false,
                    false,
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    this.focused_block_id = Some(b_hist.clone());
                    this.active_drawer = ActiveDrawer::History;
                    this.bridge.send(BgCommand::LoadBlockHistory {
                        block_id: b_hist.clone(),
                        is_locked: is_blk_locked,
                    });
                    cx.notify();
                })),
            )
            .child(
                render_menu_item(
                    ("ov-lock", lid.0),
                    if is_blk_locked {
                        IconName::LockOpen
                    } else {
                        IconName::Lock
                    },
                    if is_blk_locked {
                        s.block_unlock_to_standard
                    } else {
                        s.block_lock
                    },
                    false,
                    false,
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    if is_blk_locked {
                        this.unlock_block_to_tier1(&b_lock, window, cx);
                    } else {
                        this.lock_block_by_id(&b_lock, window, cx);
                    }
                })),
            );

        if show_plugins_row {
            let sub_open = self.overflow_plugins_submenu_open;
            let count_badge = (menu_data.total_actions > 0).then(|| menu_data.total_actions.to_string());
            menu_panel = menu_panel
                .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    *sub_trigger_bounds_cell.borrow_mut() = Some(bounds);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(
                            div()
                                .id(("ov-plugins", lid.0))
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_start()
                                .gap_2()
                                .px_2()
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .text_xs()
                                .text_color(pal.text)
                                .cursor_pointer()
                                .when(sub_open, |el| el.bg(pal.bg_active))
                                .hover(|h| h.bg(pal.bg_hover))
                                .on_hover(cx.listener(|this, &hovered, _, cx| {
                                    if hovered && !this.overflow_plugins_submenu_open {
                                        this.overflow_plugins_submenu_open = true;
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    let next = !this.overflow_plugins_submenu_open;
                                    this.overflow_plugins_submenu_open = next;
                                    if !next {
                                        this.overflow_plugin_filter_query.clear();
                                        this.overflow_plugin_filter_input
                                            .update(cx, |st, cx| st.set_value("", window, cx));
                                        *this.overflow_plugins_submenu_bounds.borrow_mut() = None;
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .text_color(if sub_open { pal.accent } else { pal.text_muted })
                                        .child(IconName::Puzzle),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_left()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .font_weight(if sub_open {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(s.block_plugins_submenu),
                                )
                                .when_some(count_badge, |el, badge| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(pal.bg_inset)
                                            .text_xs()
                                            .text_color(pal.text_muted)
                                            .font_features(tnum_features())
                                            .child(badge),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(pal.text_muted)
                                        .child(IconName::ChevronRight),
                                ),
                        ),
                );
        }

        menu_panel = menu_panel
            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
            .child(
                render_menu_item(
                    ("ov-up", lid.0),
                    IconName::ArrowUp,
                    s.block_move_up,
                    false,
                    is_first_block,
                    pal,
                )
                .on_hover(hover_close_sub())
                .when(!is_first_block, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.clear_overflow_menu_state();
                        this.move_block_relative(&b_up, -1);
                        cx.notify();
                    }))
                }),
            )
            .child(
                render_menu_item(
                    ("ov-dn", lid.0),
                    IconName::ArrowDown,
                    s.block_move_down,
                    false,
                    is_last_block,
                    pal,
                )
                .on_hover(hover_close_sub())
                .when(!is_last_block, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.clear_overflow_menu_state();
                        this.move_block_relative(&b_dn, 1);
                        cx.notify();
                    }))
                }),
            )
            .child(
                render_menu_item(
                    ("ov-new", lid.0),
                    IconName::Plus,
                    s.block_new_below,
                    false,
                    false,
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    this.create_new_block_after(Some(b_new.clone()), cx);
                })),
            )
            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
            .child(
                render_menu_item(
                    ("ov-del", lid.0),
                    IconName::Trash,
                    s.block_trash,
                    true,
                    false,
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    this.bridge.send(BgCommand::DeleteBlock {
                        block_id: b_del.clone(),
                        expected_heads: heads.clone(),
                    });
                    cx.notify();
                })),
            );

        let mut layers = vec![
            deferred(
                Positioner::side(trigger_bounds)
                    .placement(Placement::Bottom)
                    .align(Align::End)
                    .offset(px(4.0))
                    .margin(px(8.0))
                    .occlude()
                    .child(menu_panel),
            )
            .with_priority(POPUP_PRIORITY)
            .into_any_element(),
        ];

        if self.overflow_plugins_submenu_open {
            let sub_anchor = self
                .overflow_plugins_trigger_bounds
                .borrow()
                .filter(|b| b.size.width > px(0.0) && b.size.height > px(0.0))
                .unwrap_or(trigger_bounds);
            let filtered_groups =
                filter_block_plugin_menu_groups(&menu_data, &self.overflow_plugin_filter_query);
            let filtered_count: usize = filtered_groups.iter().map(|g| g.items.len()).sum();
            let show_filter = menu_data.total_actions >= 6
                || !self.overflow_plugin_filter_query.trim().is_empty();

            let mut submenu_panel = ui_popover_surface(("ov-plugins-sub", lid.0), R_POPOVER, pal)
                .w(px(308.0))
                .flex()
                .flex_col()
                .on_scroll(|_, _, cx| {
                    cx.stop_propagation();
                })
                .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let inside_primary = primary_bounds_for_sub
                        .borrow()
                        .is_some_and(|b| b.contains(&ev.position));
                    if !trigger_bounds.contains(&ev.position)
                        && !inside_primary
                        && this.overflow_menu_block_id.as_deref() == Some(b_out_sub.as_str())
                    {
                        this.clear_overflow_menu_state();
                        cx.notify();
                    }
                }))
                .child(
                    canvas(
                        move |bounds, _, _| {
                            *sub_bounds_cell.borrow_mut() = Some(bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );

            if show_filter {
                submenu_panel = submenu_panel.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2p5()
                        .py_1p5()
                        .border_b_1()
                        .border_color(pal.border_subtle)
                        .bg(pal.bg_elev)
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .child(IconName::Search),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    Input::new(&self.overflow_plugin_filter_input)
                                        .appearance(false)
                                        .cleanable(true),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .font_features(tnum_features())
                                .child(format!("{filtered_count}/{}", menu_data.total_actions)),
                        ),
                );
            }

            let mut scroll_body = div()
                .id(("ov-plugins-scroll", lid.0))
                .w_full()
                .max_h(px(340.0))
                .overflow_y_scrollbar()
                .p_1p5()
                .flex()
                .flex_col()
                .gap_1();

            if filtered_groups.is_empty() {
                scroll_body = scroll_body.child(
                    div()
                        .px_2()
                        .py_4()
                        .text_xs()
                        .text_color(pal.text_muted)
                        .child(if self.overflow_plugin_filter_query.trim().is_empty() {
                            s.block_plugins_empty_available
                        } else {
                            s.block_plugins_empty_match
                        }),
                );
            } else {
                for (g_ix, group) in filtered_groups.iter().enumerate() {
                    let mut group_el = div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .when(g_ix > 0, |el| {
                            el.pt_1()
                                .border_t_1()
                                .border_color(pal.border_subtle)
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_2()
                                .py(px(3.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(group.plugin_name.clone()),
                                )
                                .when(group.is_tier2, |el| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(pal.amber_soft)
                                            .text_xs()
                                            .text_color(pal.amber)
                                            .child(s.plugins_runtime_vault_safe),
                                    )
                                }),
                        );

                    for act in &group.items {
                        let slot_icon = match act.slot {
                            PluginSlot::Transform => IconName::Code,
                            PluginSlot::Inspector => IconName::Eye,
                            PluginSlot::Command | PluginSlot::Reactor => IconName::Terminal,
                        };
                        let disabled = act.disabled_reason.is_some();
                        let b_act = block_id.clone();
                        let pid_act = act.plugin_id.clone();
                        let act_id = act.action_id.clone();
                        let slot = act.slot;
                        let is_tier2 = act.is_tier2;
                        let row_id = SharedString::from(format!(
                            "ov-plug-act-{}-{}-{}-{}-{}",
                            lid.0,
                            act.plugin_id,
                            act.slot.as_str(),
                            act.action_id,
                            usize::from(act.is_lang_specific),
                        ));
                        let debug_pid = act.plugin_id.clone();
                        let debug_slot = act.slot.as_str();
                        let debug_aid = act.action_id.clone();
                        let tip_title: SharedString = act.title.clone().into();
                        let tip_desc: SharedString = act.description.clone().into();
                        let tip_disabled: Option<SharedString> =
                            act.disabled_reason.clone().map(Into::into);

                        group_el = group_el.child(
                            div()
                                .id(row_id)
                                .debug_selector(move || {
                                    format!("ov-plug-act:{debug_pid}:{debug_slot}:{debug_aid}")
                                })
                                .w_full()
                                .flex()
                                .items_start()
                                .gap_2()
                                .px_2()
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .tooltip_show_delay(COMMAND_TOOLTIP_SHOW_DELAY)
                                .tooltip(move |window, cx| {
                                    build_command_description_tooltip(
                                        tip_title.clone(),
                                        tip_desc.clone(),
                                        tip_disabled.clone(),
                                        window,
                                        cx,
                                    )
                                })
                                .when(disabled, |el| el.cursor_default().opacity(0.65))
                                .when(!disabled, |el| {
                                    el.cursor_pointer().hover(|h| h.bg(pal.bg_hover)).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.clear_overflow_menu_state();
                                            this.overflow_plugin_filter_input
                                                .update(cx, |st, cx| st.set_value("", window, cx));
                                            this.invoke_plugin_for_block(
                                                &b_act,
                                                &pid_act,
                                                slot,
                                                &act_id,
                                                is_tier2,
                                                window,
                                                cx,
                                            );
                                            cx.notify();
                                        }),
                                    )
                                })
                                .child(
                                    div()
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .mt(px(1.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .text_color(pal.text_muted)
                                        .child(slot_icon),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .whitespace_nowrap()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(if disabled {
                                                            pal.text_muted
                                                        } else {
                                                            pal.text
                                                        })
                                                        .child(act.title.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(4.0))
                                                        .rounded(px(3.0))
                                                        .bg(pal.bg_inset)
                                                        .text_xs()
                                                        .text_color(pal.text_muted)
                                                        .child(act.slot_label),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .text_color(if act.disabled_reason.is_some() {
                                                    pal.amber
                                                } else {
                                                    pal.text_muted
                                                })
                                                .child(
                                                    act.disabled_reason
                                                        .clone()
                                                        .unwrap_or_else(|| act.description.clone()),
                                                ),
                                        ),
                                ),
                        );
                    }
                    scroll_body = scroll_body.child(group_el);
                }
            }

            submenu_panel = submenu_panel.child(scroll_body);

            let b_clr = block_id.clone();
            let mut footer = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .p_1p5()
                .border_t_1()
                .border_color(pal.border_subtle)
                .bg(pal.bg_elev);

            if menu_data.hidden_tier1_count > 0 {
                footer = footer.child(
                    div()
                        .px_2()
                        .py(px(2.0))
                        .text_xs()
                        .text_color(pal.text_muted)
                        .child(format_count(
                            s.block_plugins_locked_hidden,
                            menu_data.hidden_tier1_count,
                        )),
                );
            }
            if has_plugin_output {
                footer = footer.child(
                    render_menu_item(
                        ("ov-plug-clr", lid.0),
                        IconName::Eraser,
                        s.block_plugins_clear_output,
                        false,
                        false,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.tier1_plugin_outputs.remove(&b_clr);
                        this.vault.clear_plugin_output(&b_clr);
                        this.bump_plugin_output_rev(&b_clr);
                        this.clear_overflow_menu_state();
                        this.overflow_plugin_filter_input
                            .update(cx, |st, cx| st.set_value("", window, cx));
                        cx.notify();
                    })),
                );
            }
            footer = footer.child(
                render_menu_item(
                    ("ov-plug-mgr", lid.0),
                    IconName::Puzzle,
                    s.block_plugins_manage,
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.overflow_plugin_filter_input
                        .update(cx, |st, cx| st.set_value("", window, cx));
                    this.open_plugins_modal(cx);
                })),
            );
            submenu_panel = submenu_panel.child(footer);

            layers.push(
                deferred(
                    Positioner::side(sub_anchor)
                        .placement(Placement::Left)
                        .align(Align::Start)
                        .offset(px(4.0))
                        .margin(px(8.0))
                        .occlude()
                        .child(submenu_panel),
                )
                .with_priority(POPUP_PRIORITY + 1)
                .into_any_element(),
            );
        }

        layers
    }

    fn render_sidebar_menu_overlay(
        &self,
        buffers: &[crate::protocol::BufferDto],
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let buffer_id = self.sidebar_menu_buffer_id.clone()?;
        let ix = buffers.iter().position(|b| b.id == buffer_id)?;
        let buf = &buffers[ix];
        let trigger_bounds = self
            .sidebar_anchor_bounds
            .borrow()
            .get(&buffer_id)
            .copied()
            .filter(|b| b.size.width > px(0.0) && b.size.height > px(0.0))?;

        let s = t(self.prefs.locale);
        let is_first = ix == 0;
        let is_last = ix + 1 == buffers.len();
        let can_delete = buffers.len() > 1;
        let count = buf.block_count.unwrap_or(0);
        let bid_rename = buf.id.clone();
        let bid_up = buf.id.clone();
        let bid_dn = buf.id.clone();
        let bid_del = buf.id.clone();
        let bid_out = buf.id.clone();
        let name_rename = buf.name.clone();
        let name_del = buf.name.clone();
        let prev_buf_id = if ix > 0 {
            Some(buffers[ix - 1].id.clone())
        } else {
            None
        };
        let next_buf_id = if ix + 1 < buffers.len() {
            Some(buffers[ix + 1].id.clone())
        } else {
            None
        };

        let menu_panel = ui_popover_surface(("sb-buf-popover", ix), R_POPOVER, pal)
            .w(px(188.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(6.0))
            .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                if !trigger_bounds.contains(&ev.position)
                    && this.sidebar_menu_buffer_id.as_deref() == Some(bid_out.as_str())
                {
                    this.sidebar_menu_buffer_id = None;
                    cx.notify();
                }
            }))
            .child(
                render_menu_item(
                    ("sb-ov-rename", ix),
                    IconName::Pencil,
                    s.sidebar_rename,
                    false,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.sidebar_menu_buffer_id = None;
                    this.buffer_name_input.update(cx, |st, cx| {
                        st.set_value(name_rename.clone(), window, cx);
                        st.focus(window, cx);
                    });
                    this.active_modal = ActiveModal::RenameBuffer {
                        buffer_id: bid_rename.clone(),
                        current_name: name_rename.clone(),
                    };
                    cx.notify();
                })),
            )
            .child(
                render_menu_item(
                    ("sb-ov-up", ix),
                    IconName::ArrowUp,
                    s.sidebar_move_up,
                    false,
                    is_first,
                    pal,
                )
                .when(!is_first, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.sidebar_menu_buffer_id = None;
                        if let Some(before_id) = prev_buf_id.clone() {
                            this.bridge.send(BgCommand::PatchBuffer {
                                buffer_id: bid_up.clone(),
                                request: PatchBufferRequest {
                                    name: None,
                                    before_id: Some(before_id),
                                    after_id: None,
                                },
                            });
                        }
                        cx.notify();
                    }))
                }),
            )
            .child(
                render_menu_item(
                    ("sb-ov-dn", ix),
                    IconName::ArrowDown,
                    s.sidebar_move_down,
                    false,
                    is_last,
                    pal,
                )
                .when(!is_last, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.sidebar_menu_buffer_id = None;
                        if let Some(after_id) = next_buf_id.clone() {
                            this.bridge.send(BgCommand::PatchBuffer {
                                buffer_id: bid_dn.clone(),
                                request: PatchBufferRequest {
                                    name: None,
                                    before_id: None,
                                    after_id: Some(after_id),
                                },
                            });
                        }
                        cx.notify();
                    }))
                }),
            )
            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
            .child(
                render_menu_item(
                    ("sb-ov-del", ix),
                    IconName::Trash,
                    s.sidebar_delete,
                    true,
                    !can_delete,
                    pal,
                )
                .when(can_delete, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.sidebar_menu_buffer_id = None;
                        this.active_modal = ActiveModal::ConfirmDeleteBuffer {
                            buffer_id: bid_del.clone(),
                            name: name_del.clone(),
                            block_count: count,
                        };
                        cx.notify();
                    }))
                }),
            );

        Some(
            deferred(
                Positioner::side(trigger_bounds)
                    .placement(Placement::Bottom)
                    .align(Align::Start)
                    .offset(px(4.0))
                    .margin(px(8.0))
                    .occlude()
                    .child(menu_panel),
            )
            .with_priority(POPUP_PRIORITY)
            .into_any_element(),
        )
    }

    fn compute_actual_layout_width_px(&self, viewport_w: f32) -> u32 {
        let sidebar_w = if self.sidebar_open && viewport_w >= 860.0 {
            self.prefs.sidebar_width.clamp(180.0, 320.0)
        } else {
            0.0
        };
        let drawer_w = if self.active_drawer != ActiveDrawer::None {
            420.0
        } else {
            0.0
        };
        (viewport_w - sidebar_w - drawer_w - 48.0)
            .clamp(120.0, 780.0)
            .round() as u32
    }

    fn bump_plugin_output_rev(&mut self, block_id: &str) {
        let rev = self.next_plugin_output_rev;
        self.next_plugin_output_rev = self.next_plugin_output_rev.wrapping_add(1).max(1);
        self.plugin_output_revs.insert(block_id.to_string(), rev);
    }

    #[allow(clippy::too_many_arguments)]
    fn card_layout_key(
        &self,
        entry: &BlockSyncEntry,
        mode: BlockViewMode,
        is_sealed_locked: bool,
        is_focused: bool,
        show_header_bar: bool,
        has_plugin_out: bool,
        is_dark: bool,
    ) -> CardLayoutKey {
        let has_quiet_status = !is_sealed_locked
            && (entry.conflict.is_some()
                || entry.unknown_outcome
                || entry.in_flight.is_some()
                || entry.is_dirty()
                || entry.is_locked());
        let has_status_strip = !show_header_bar && has_quiet_status;
        let plugin_fp = if has_plugin_out {
            self.plugin_output_revs
                .get(&entry.confirmed.id)
                .copied()
                .unwrap_or(1)
        } else {
            0
        };
        CardLayoutKey {
            draft_rev: entry.draft_rev,
            draft_len: entry.draft_text.len(),
            lang_hash: fnv1a_lower(&entry.confirmed.lang),
            view_mode_tag: match mode {
                BlockViewMode::Source => 0,
                BlockViewMode::Preview => 1,
                BlockViewMode::Split => 2,
            },
            is_focused,
            show_header_bar,
            has_status_strip,
            is_sealed_locked,
            conflict_fp: conflict_fingerprint(&entry.conflict),
            plugin_fp,
            layout_width_px: self.compute_actual_layout_width_px(self.last_viewport_width),
            rem_size_x10: self.last_rem_size_x10,
            is_dark,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_card_height(
        &self,
        entry: &BlockSyncEntry,
        mode: BlockViewMode,
        pane_w: f32,
        is_sealed_locked: bool,
        is_focused: bool,
        show_header_bar: bool,
        has_plugin_out: bool,
        is_dark: bool,
    ) -> (CardLayoutKey, f32) {
        let key = self.card_layout_key(
            entry,
            mode,
            is_sealed_locked,
            is_focused,
            show_header_bar,
            has_plugin_out,
            is_dark,
        );
        if !is_sealed_locked {
            if let Some(cached) = self.measured_card_heights.borrow().get(&entry.confirmed.id) {
                if cached.key == key {
                    return (key, cached.height_px);
                }
            }
        }
        let est = estimate_daemon_block_height(
            entry,
            mode,
            pane_w,
            is_sealed_locked,
            is_focused,
            show_header_bar,
            has_plugin_out,
        );
        (key, est)
    }

    fn flush_pending_measured_heights(&mut self, cx: &mut Context<Self>) {
        let pending = std::mem::take(&mut *self.pending_measured_updates.borrow_mut());
        if pending.is_empty() {
            return;
        }
        let pane_w = self.compute_center_pane_width(self.last_viewport_width);
        let is_dark = EditorialPalette::from_cx(cx).is_dark;
        let ordered = self.sync.ordered_blocks();
        let scroll_offset = self.scroll_handle.offset();
        let viewport_top = (-f32::from(scroll_offset.y)).max(0.0);

        let mut cumulative_y = 0.0f32;
        let mut anchor_delta = 0.0f32;
        let mut focused_grew = false;
        let mut any_changed = false;

        for entry in ordered {
            let block_id = &entry.confirmed.id;
            let vm = self.effective_view_mode(entry);
            let is_sealed_locked = entry.is_locked() && self.vault.is_locked();
            let is_focused = self.focused_block_id.as_deref() == Some(block_id.as_str());
            let is_ov = self.overflow_menu_block_id.as_deref() == Some(block_id.as_str());
            let has_header_bar = (is_focused || is_ov) && !is_sealed_locked;
            let has_plugin = !is_sealed_locked
                && (self.vault.plugin_output(block_id).is_some()
                    || self.tier1_plugin_outputs.contains_key(block_id));
            let (cur_key, cur_h) = self.resolve_card_height(
                entry,
                vm,
                pane_w,
                is_sealed_locked,
                is_focused,
                has_header_bar,
                has_plugin,
                is_dark,
            );
            if let Some(next) = pending.get(block_id) {
                if next.key == cur_key && (next.height_px - cur_h).abs() >= 1.0 {
                    let delta = next.height_px - cur_h;
                    if viewport_top > 0.5 && cumulative_y < viewport_top - 0.5 {
                        anchor_delta += delta;
                    }
                    if is_focused && delta > 0.5 {
                        focused_grew = true;
                    }
                    self.measured_card_heights
                        .borrow_mut()
                        .insert(block_id.clone(), *next);
                    any_changed = true;
                }
            }
            cumulative_y += cur_h;
        }

        if any_changed {
            if anchor_delta.abs() >= 1.0 && viewport_top > 0.5 {
                let next_y = (scroll_offset.y - px(anchor_delta)).min(px(0.0));
                self.scroll_handle.set_offset(point(scroll_offset.x, next_y));
                if let Some(open_y) = self.overflow_menu_open_scroll_y.as_mut() {
                    *open_y = (*open_y - px(anchor_delta)).min(px(0.0));
                }
            }
            if focused_grew {
                self.pending_scroll_caret_into_view = true;
            }
            cx.notify();
        }
    }

    fn compute_center_pane_width(&self, viewport_w: f32) -> f32 {
        let sidebar_w = if self.sidebar_open && viewport_w >= 860.0 {
            self.prefs.sidebar_width.clamp(180.0, 320.0)
        } else {
            0.0
        };
        let drawer_w = if self.active_drawer != ActiveDrawer::None {
            420.0
        } else {
            0.0
        };
        (viewport_w - sidebar_w - drawer_w).max(480.0)
    }
}

impl Render for DaemonWorkbenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let s = t(self.prefs.locale);
        let viewport_w = f32::from(window.viewport_size().width).max(640.0);
        self.last_viewport_width = viewport_w;
        self.last_rem_size_x10 = (f32::from(window.rem_size()) * 10.0).round() as u32;

        let active_buf = self.sync.active_buffer_id().map(ToOwned::to_owned);
        let buffers = self.sync.buffers().to_vec();
        let ordered = self.sync.ordered_blocks();
        let sidebar_visible = self.sidebar_open && !self.is_reader_open() && viewport_w >= 860.0;
        let pane_w = self.compute_center_pane_width(viewport_w);

        let mut sizes: Vec<Size<Pixels>> = ordered
            .iter()
            .map(|entry| {
                let vm = self.effective_view_mode(entry);
                let is_sealed_locked = entry.is_locked() && self.vault.is_locked();
                let is_focused = self.focused_block_id.as_deref() == Some(entry.confirmed.id.as_str());
                let is_ov = self.overflow_menu_block_id.as_deref()
                    == Some(entry.confirmed.id.as_str());
                let has_header_bar = (is_focused || is_ov) && !is_sealed_locked;
                let has_plugin = !is_sealed_locked
                    && (self.vault.plugin_output(&entry.confirmed.id).is_some()
                        || self.tier1_plugin_outputs.contains_key(&entry.confirmed.id));
                let (_, height_px) = self.resolve_card_height(
                    entry,
                    vm,
                    pane_w,
                    is_sealed_locked,
                    is_focused,
                    has_header_bar,
                    has_plugin,
                    pal.is_dark,
                );
                size(px(pane_w), px(height_px))
            })
            .collect();
        if !ordered.is_empty() {
            sizes.push(size(px(pane_w), px(48.0)));
        }
        let item_sizes: Rc<Vec<Size<Pixels>>> = Rc::new(sizes);

        let sync_dto = self.sync.sync_status();
        let sync_state = sync_dto.sync_state.clone();
        let is_local_only = self.sync.daemon_connected()
            && (sync_state == "unconfigured"
                || sync_state.contains("local")
                || (sync_state == "pending_offline"
                    && sync_dto.epoch.is_none()
                    && sync_dto.last_seq == 0));
        let transient_pending_push = self.sync.daemon_connected()
            && !is_local_only
            && sync_state == "pending_offline"
            && self
                .pending_offline_since
                .is_some_and(|since| since.elapsed() < Duration::from_secs(6));
        let (sync_dot_color, sync_dot_halo) =
            if self.sync.upgrade_required() || self.sync.device_revoked() {
                (pal.red, pal.red_soft)
            } else if !self.sync.daemon_connected()
                || sync_state.contains("offline")
                || sync_state.contains("conflict")
            {
                (pal.amber, pal.amber_soft)
            } else if is_local_only {
                (pal.text_muted, pal.glass_track)
            } else if sync_state.contains("syncing") || transient_pending_push {
                (pal.accent, pal.accent_soft)
            } else {
                (pal.green, pal.green_soft)
            };
        let sync_label: SharedString = if self.sync.upgrade_gate().update_available {
            let latest = self
                .sync
                .upgrade_gate()
                .latest_client_version
                .as_deref()
                .unwrap_or("?");
            SharedString::from(format_placeholders(
                s.sync_update_available_badge,
                &[("latest", latest)],
            ))
        } else if !self.sync.daemon_connected() {
            SharedString::from(s.sync_offline)
        } else if is_local_only {
            SharedString::from(s.sync_local_only)
        } else if transient_pending_push || sync_state.contains("syncing") {
            SharedString::from(s.sync_syncing)
        } else if sync_state.contains("offline") {
            if sync_dto.pending_ops > 0 {
                SharedString::from(format_count(s.sync_offline_pending, sync_dto.pending_ops))
            } else {
                SharedString::from(s.sync_offline)
            }
        } else if sync_state.contains("conflict") {
            SharedString::from(s.sync_conflict)
        } else {
            SharedString::from(s.sync_synced)
        };

        let bio_enrolled_ready = self.vault.is_locked()
            && self.vault.has_vault_header()
            && self.bridge.vault_panel.availability.available
            && self.bridge.vault_panel.enrolled;

        let active_buf_name = active_buf
            .as_deref()
            .and_then(|id| buffers.iter().find(|b| b.id == id))
            .map(|b| b.name.clone())
            .unwrap_or_else(|| s.sidebar_title.to_string());

        let sidebar_w = self.prefs.sidebar_width.clamp(180.0, 320.0);
        let titlebar_left_inset = if cfg!(target_os = "macos") {
            80.0
        } else {
            12.0
        };
        let sidebar_tb_width = (sidebar_w - titlebar_left_inset).max(96.0);
        let vault_locked_callout = self.vault.is_locked() && self.vault.has_vault_header();
        let active_buf_pill = div()
            .id("tb-active-buf")
            .max_w_full()
            .min_w_0()
            .h(px(28.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .px(px(10.0))
            .rounded(px(999.0))
            .cursor_pointer()
            .hover(|h| h.bg(pal.bg_hover))
            .active(|a| a.bg(pal.bg_active).shadow(shadow_control_active(&pal)))
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.prevent_default();
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_buffer_switcher(window, cx);
            }))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .whitespace_nowrap()
                    .child(active_buf_name.clone()),
            )
            .when(!sidebar_visible, |el| {
                el.child(
                    Icon::new(IconName::ChevronDown)
                        .with_size(px(13.0))
                        .text_color(pal.text_muted),
                )
            });

        let trailing_divider_color = pal.border_subtle;
        let compact_topbar = viewport_w < 920.0;

        // Integrated 42px Optical Instrument TitleBar (continuous sidebar under traffic lights + floating glass controls)
        let title_bar = TitleBar::new()
            .h(px(42.0))
            .bg(linear_gradient(
                180.0,
                linear_color_stop(pal.glass_surface_top, 0.0),
                linear_color_stop(pal.bg_elev, 1.0),
            ))
            .border_b_0()
            .child(
                div()
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .when(sidebar_visible, |el| {
                                el.w(px(sidebar_tb_width))
                                    .flex_shrink_0()
                                    .border_r_1()
                                    .border_color(pal.border_subtle)
                            })
                            .when(!sidebar_visible, |el| {
                                el.h_full()
                                    .border_b_1()
                                    .border_color(pal.border_subtle)
                                    .pr_2()
                            })
                            .h_full()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                UiButton::new("tb-sidebar-toggle")
                                    .ghost()
                                    .medium()
                                    .icon(IconName::PanelLeft)
                                    .tooltip(s.sidebar_title)
                                    .in_titlebar()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_overflow_menu_state();
                                        this.sidebar_menu_buffer_id = None;
                                        this.sidebar_open = !this.sidebar_open;
                                        this.prefs.sidebar_collapsed = !this.sidebar_open;
                                        this.prefs.save();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .pl_3()
                            .pr_3()
                            .border_b_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .child(active_buf_pill),
                            )
                            .child(attach_test_card_probe(
                                div()
                                    .id("tb-cmd-pill")
                                    .flex_1()
                                    .min_w(px(120.0))
                                    .max_w(px(284.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .h(px(28.0))
                                    .pl(px(10.0))
                                    .pr(px(6.0))
                                    .rounded(px(999.0))
                                    .bg(pal.bg_control)
                                    .border_1()
                                    .border_color(pal.border_control)
                                    .shadow(shadow_control(&pal))
                                    .cursor_pointer()
                                    .hover({
                                        let hbg = pal.bg_control_hover;
                                        let hbd = pal.border_control_hover;
                                        let hsh = shadow_control_hover(&pal);
                                        move |h| h.bg(hbg).border_color(hbd).shadow(hsh.clone())
                                    })
                                    .active({
                                        let abg = pal.bg_control_active;
                                        let ash = shadow_control_active(&pal);
                                        move |a| a.bg(abg).shadow(ash.clone())
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                        window.prevent_default();
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_command_palette(window, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                Icon::new(IconName::Search)
                                                    .with_size(px(13.5))
                                                    .text_color(pal.text_muted),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child(s.cmd_filter_placeholder),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .child(ui_keycap(format_shortcut("Mod+K"), &pal)),
                                    ),
                                "tb-cmd-pill",
                            ))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(4.0))
                                    .child(
                                        // Single fixed-width status cluster keeps `tb-cmd-pill` and
                                        // `tb-new-block` strictly stationary across sync text changes,
                                        // while keeping symmetric spacing around both vertical dividers.
                                        div()
                                            .w(px(if compact_topbar { 76.0 } else { 256.0 }))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .id("tb-sync-pill")
                                                    .max_w(px(if compact_topbar { 28.0 } else { 120.0 }))
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .h(px(28.0))
                                                    .px(px(9.5))
                                                    .rounded(px(999.0))
                                                    .bg(pal.bg_hover.alpha(if pal.is_dark { 0.42 } else { 0.40 }))
                                                    .border_1()
                                                    .border_color(pal.border_subtle)
                                                    .cursor_pointer()
                                                    .hover(|h| {
                                                        h.bg(pal.bg_hover)
                                                            .border_color(pal.border_control)
                                                    })
                                                    .active(|a| {
                                                        a.bg(pal.bg_active)
                                                            .border_color(pal.border_control_hover)
                                                            .shadow(shadow_control_active(&pal))
                                                    })
                                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                                        window.prevent_default();
                                                    })
                                                    .when(
                                                        self.active_modal != ActiveModal::DevicesAndSpace,
                                                        |el| {
                                                            let tip = sync_label.clone();
                                                            el.tooltip(move |window, cx| {
                                                                gpui_kit::component::tooltip::Tooltip::new(
                                                                    tip.clone(),
                                                                )
                                                                .build(window, cx)
                                                            })
                                                        },
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.sync.daemon_connected() {
                                                            this.bridge.send(BgCommand::SyncNow);
                                                        }
                                                        this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                                                    }))
                                                    .when(is_local_only, |el| {
                                                        el.child(
                                                            Icon::new(IconName::Laptop)
                                                                .with_size(px(13.5))
                                                                .text_color(pal.text_secondary),
                                                        )
                                                    })
                                                    .when(!is_local_only, |el| {
                                                        el.child(ui_status_dot(
                                                            sync_dot_color,
                                                            sync_dot_halo,
                                                        ))
                                                    })
                                                    .when(!compact_topbar, |el| {
                                                        el.child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .whitespace_nowrap()
                                                                .text_color(pal.text_secondary)
                                                                .child(sync_label),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w(px(1.0))
                                                    .h(px(14.0))
                                                    .mx(px(6.0))
                                                    .flex_shrink_0()
                                                    .bg(pal.border_subtle),
                                            )
                                            .child({
                                                let (v_bg, v_hover_bg, v_active_bg, v_border, v_hover_border, v_fg) =
                                                    if vault_locked_callout {
                                                        (
                                                            pal.amber_soft,
                                                            pal.amber_soft_hover,
                                                            pal.amber_soft_active,
                                                            pal.vault_border,
                                                            pal.amber.alpha(0.55),
                                                            pal.amber,
                                                        )
                                                    } else if !self.vault.is_locked() {
                                                        (
                                                            pal.green_soft,
                                                            pal.green_soft_hover,
                                                            pal.green_soft_active,
                                                            pal.green.alpha(0.32),
                                                            pal.green.alpha(0.52),
                                                            pal.green,
                                                        )
                                                    } else {
                                                        (
                                                            pal.bg_hover.alpha(if pal.is_dark { 0.42 } else { 0.40 }),
                                                            pal.bg_hover,
                                                            pal.bg_active,
                                                            pal.border_subtle,
                                                            pal.border_control,
                                                            pal.text_secondary,
                                                        )
                                                    };
                                                let vault_label_text: &'static str = if !self.vault.is_locked() {
                                                    s.vault_badge_unlocked
                                                } else if bio_enrolled_ready {
                                                    self.bridge
                                                        .vault_panel
                                                        .availability
                                                        .unlock_label_for(self.prefs.locale)
                                                } else if vault_locked_callout {
                                                    s.vault_badge_vault_locked
                                                } else {
                                                    s.vault_badge_locked
                                                };
                                                let vault_icon = if self.vault.is_locked() {
                                                    if bio_enrolled_ready {
                                                        IconName::ShieldCheck
                                                    } else {
                                                        IconName::Lock
                                                    }
                                                } else {
                                                    IconName::LockOpen
                                                };
                                                let v_tip = SharedString::from(vault_label_text);
                                                let v_press = shadow_control_active(&pal);
                                                div()
                                                    .id("tb-vault-smart")
                                                    .max_w(px(if compact_topbar { 28.0 } else { 126.0 }))
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .h(px(28.0))
                                                    .px(px(9.5))
                                                    .rounded(px(999.0))
                                                    .bg(v_bg)
                                                    .border_1()
                                                    .border_color(v_border)
                                                    .cursor_pointer()
                                                    .hover(move |h| {
                                                        h.bg(v_hover_bg)
                                                            .border_color(v_hover_border)
                                                    })
                                                    .active(move |a| {
                                                        a.bg(v_active_bg)
                                                            .border_color(v_hover_border)
                                                            .shadow(v_press.clone())
                                                    })
                                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                                        window.prevent_default();
                                                    })
                                                    .when(
                                                        self.active_modal != ActiveModal::VaultDialog,
                                                        |el| {
                                                            el.tooltip(move |window, cx| {
                                                                gpui_kit::component::tooltip::Tooltip::new(
                                                                    v_tip.clone(),
                                                                )
                                                                .build(window, cx)
                                                            })
                                                        },
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        if !this.vault.is_locked() {
                                                            this.open_vault_panel(window, cx);
                                                        } else if bio_enrolled_ready {
                                                            let _ = this.trigger_biometric_unlock(cx);
                                                        } else {
                                                            this.open_vault_panel(window, cx);
                                                        }
                                                    }))
                                                    .child(
                                                        Icon::new(vault_icon)
                                                            .with_size(px(13.5))
                                                            .text_color(v_fg),
                                                    )
                                                    .when(!compact_topbar, |el| {
                                                        el.child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .whitespace_nowrap()
                                                                .text_color(v_fg)
                                                                .child(vault_label_text),
                                                        )
                                                    })
                                            }),
                                    )
                                    .when(bio_enrolled_ready, |el| {
                                        el.child(
                                            UiButton::new("tb-vault-pass-btn")
                                                .ghost()
                                                .medium()
                                                .icon(IconName::Key)
                                                .tooltip(s.vault_unlock_action)
                                                .in_titlebar()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_vault_panel(window, cx);
                                                })),
                                        )
                                    })
                                    .child(
                                        div()
                                            .w(px(1.0))
                                            .h(px(14.0))
                                            .mx(px(5.0))
                                            .flex_shrink_0()
                                            .bg(trailing_divider_color),
                                    )
                                    .child(attach_test_card_probe(
                                        {
                                            let nb_bounds_cell = self.new_block_anchor_bounds.clone();
                                            let cta_rest_bg = linear_gradient(
                                                180.0,
                                                linear_color_stop(pal.accent_top, 0.0),
                                                linear_color_stop(pal.accent_solid, 1.0),
                                            );
                                            let cta_hover_bg = linear_gradient(
                                                180.0,
                                                linear_color_stop(pal.accent_hover_top, 0.0),
                                                linear_color_stop(pal.accent_hover, 1.0),
                                            );
                                            let cta_active_bg = pal.accent_active;
                                            let cta_shadow_rest =
                                                shadow_primary_cta(&pal, pal.accent_solid);
                                            let cta_shadow_hover =
                                                shadow_primary_cta_hover(&pal, pal.accent_hover);
                                            let cta_shadow_active =
                                                shadow_primary_cta_active(&pal);
                                            div()
                                            .id("tb-new-block-wrap")
                                            .relative()
                                            .flex_shrink_0()
                                            .h(px(28.0))
                                            .flex()
                                            .items_center()
                                            .rounded(px(999.0))
                                            .bg(cta_rest_bg)
                                            .border_1()
                                            .border_color(pal.accent_active.alpha(if pal.is_dark {
                                                0.45
                                            } else {
                                                0.36
                                            }))
                                            .shadow(cta_shadow_rest)
                                            .hover(move |h| h.shadow(cta_shadow_hover.clone()))
                                            .child(
                                                canvas(
                                                    move |bounds, _, _| {
                                                        *nb_bounds_cell.borrow_mut() = Some(bounds);
                                                    },
                                                    |_, _, _, _| {},
                                                )
                                                .absolute()
                                                .inset_0(),
                                            )
                                            .child(
                                                div()
                                                    .id("tb-new-block")
                                                    .h_full()
                                                    .pl(px(10.5))
                                                    .pr(px(8.5))
                                                    .rounded_l(px(999.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(move |h| h.bg(cta_hover_bg))
                                                    .active({
                                                        let sh = cta_shadow_active.clone();
                                                        move |a| {
                                                            a.bg(cta_active_bg).shadow(sh.clone())
                                                        }
                                                    })
                                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                                        window.prevent_default();
                                                    })
                                                    .tooltip({
                                                        let tip = SharedString::from(s.topbar_new_block);
                                                        move |window, cx| {
                                                            gpui_kit::component::tooltip::Tooltip::new(
                                                                tip.clone(),
                                                            )
                                                            .build(window, cx)
                                                        }
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.new_block_menu_open = false;
                                                        this.create_new_block(cx);
                                                    }))
                                                    .child(
                                                        Icon::new(IconName::Plus)
                                                            .with_size(px(14.5))
                                                            .text_color(pal.accent_fg),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w(px(1.0))
                                                    .h(px(14.0))
                                                    .flex_shrink_0()
                                                    .bg(pal.accent_fg.opacity(0.28)),
                                            )
                                            .child(
                                                div()
                                                    .id("tb-new-block-caret")
                                                    .h_full()
                                                    .pl(px(6.5))
                                                    .pr(px(8.5))
                                                    .rounded_r(px(999.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .when(self.new_block_menu_open, |el| {
                                                        el.bg(pal.accent_hover)
                                                    })
                                                    .hover(move |h| h.bg(cta_hover_bg))
                                                    .active(move |a| {
                                                        a.bg(cta_active_bg)
                                                            .shadow(cta_shadow_active.clone())
                                                    })
                                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                                        window.prevent_default();
                                                    })
                                                    .when(!self.new_block_menu_open, |el| {
                                                        let tip = SharedString::from(s.topbar_new_block_menu);
                                                        el.tooltip(move |window, cx| {
                                                            gpui_kit::component::tooltip::Tooltip::new(
                                                                tip.clone(),
                                                            )
                                                            .build(window, cx)
                                                        })
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let next_open = !this.new_block_menu_open;
                                                        this.clear_overflow_menu_state();
                                                        this.sidebar_menu_buffer_id = None;
                                                        this.new_block_menu_open = next_open;
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        Icon::new(IconName::ChevronDown)
                                                            .with_size(px(12.5))
                                                            .text_color(pal.accent_fg),
                                                    ),
                                            )
                                        },
                                        "tb-new-block",
                                    ))
                                    .child(
                                        UiButton::new("tb-quick-capture")
                                            .ghost()
                                            .medium()
                                            .icon(IconName::SquarePen)
                                            .tooltip(s.topbar_quick_capture)
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                if let Some(ref tx) = this.shell_cmd_tx {
                                                    let _ = tx.send(ShellCommand::ToggleQuickCapture);
                                                } else {
                                                    this.open_quick_capture_from_shell(
                                                        false, window, cx,
                                                    );
                                                }
                                            })),
                                    )
                                    .child(
                                        UiButton::new("tb-find-toggle")
                                            .ghost()
                                            .medium()
                                            .selected(self.find_bar.open)
                                            .icon(IconName::Search)
                                            .tooltip(s.topbar_find)
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_find_bar_action(window, cx);
                                            })),
                                    )
                                    .child({
                                        let mut btn = UiButton::new("tb-clip-toggle")
                                            .ghost()
                                            .medium()
                                            .selected(self.active_drawer == ActiveDrawer::Clipboard)
                                            .icon(IconName::Clipboard)
                                            .tooltip(s.topbar_clipboard)
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_drawer(ActiveDrawer::Clipboard, cx);
                                            }));
                                        if self.clipboard_drawer.total_count > 0 {
                                            btn = btn.child_el(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .font_features(tnum_features())
                                                    .child(format!(
                                                        "{}",
                                                        self.clipboard_drawer.total_count
                                                    )),
                                            );
                                        }
                                        btn
                                    })
                                    .child(
                                        UiButton::new("tb-appearance")
                                            .debug_selector(|| "toggle-appearance-popover".to_string())
                                            .ghost()
                                            .medium()
                                            .selected(self.active_modal == ActiveModal::AppearancePopover)
                                            .icon(IconName::SlidersHorizontal)
                                            .tooltip_opt(
                                                (self.active_modal != ActiveModal::AppearancePopover)
                                                    .then(|| SharedString::from(s.prefs_title)),
                                            )
                                            .in_titlebar()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.clear_overflow_menu_state();
                                                this.sidebar_menu_buffer_id = None;
                                                this.recording_hotkey_slot = None;
                                                this.active_modal =
                                                    if this.active_modal == ActiveModal::AppearancePopover {
                                                        ActiveModal::None
                                                    } else {
                                                        ActiveModal::AppearancePopover
                                                    };
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            );

        // Main Center Column (Banners + FindBar + Stream)
        let mut center_col = div().flex_1().h_full().min_w_0().flex().flex_col();

        if self.sync.upgrade_required() {
            let e_copy = cx.entity().clone();
            center_col = center_col.child(render_upgrade_gate_banner(
                self.sync.upgrade_gate(),
                self.prefs.locale,
                Some(Rc::new(move |cmd, window, cx| {
                    e_copy.update(cx, |this, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                        this.push_toast(t(this.prefs.locale).sync_copied_upgrade_cmd, window, cx);
                    });
                })),
                cx,
            ));
        }

        if let Some(alert) = &self.alert_banner {
            let (bg, border, fg) = match alert.severity {
                AlertBannerSeverity::Warn => (pal.amber_soft, pal.amber.opacity(0.45), pal.amber),
                AlertBannerSeverity::Error => (pal.red_soft, pal.red.opacity(0.45), pal.red),
            };
            let dismiss_btn = ui_close_button(
                "alert-banner-dismiss",
                s.common_close,
                cx.listener(|this, _, _, cx| {
                    this.alert_banner = None;
                    cx.notify();
                }),
            );
            center_col = center_col.child(
                div()
                    .id(SharedString::from(format!("alert-banner-{}", alert.code)))
                    .w_full()
                    .px_4()
                    .py_2()
                    .bg(bg)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(fg)
                            .child(IconName::TriangleAlert)
                            .child(div().flex_1().min_w_0().child(alert.message.clone())),
                    )
                    .child(attach_test_card_probe(
                        div()
                            .id("alert-banner-dismiss-wrap")
                            .flex_shrink_0()
                            .child(dismiss_btn),
                        "alert-banner-dismiss",
                    )),
            );
        }

        if self.sync.trash_pending_confirm() > 0 {
            center_col = center_col.child(
                div()
                    .w_full()
                    .px_4()
                    .py_2()
                    .bg(pal.amber_soft)
                    .border_b_1()
                    .border_color(pal.amber.opacity(0.45))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.amber)
                            .child(s.alert_shred_pending_confirm),
                    )
                    .child(
                        UiButton::new("cta-review-trash")
                            .primary()
                            .compact()
                            .label(s.alert_review_trash)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_drawer(ActiveDrawer::Trash, cx);
                            })),
                    ),
            );
        }

        if let Some(nudge_bid) = self.secret_nudge_block_id.clone() {
            let bid_lock = nudge_bid.clone();
            let bid_dis = nudge_bid;
            center_col = center_col.child(
                div()
                    .w_full()
                    .px_4()
                    .py_2()
                    .bg(pal.amber_soft)
                    .border_b_1()
                    .border_color(pal.amber.opacity(0.4))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(pal.amber).child(s.alert_secret_nudge))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                UiButton::new("sec-nudge-lock")
                                    .primary()
                                    .compact()
                                    .label(s.alert_lock_block)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.lock_block_by_id(&bid_lock, window, cx);
                                    })),
                            )
                            .child(
                                UiButton::new("sec-nudge-dismiss")
                                    .ghost()
                                    .compact()
                                    .label(s.alert_dismiss)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dismissed_secret_blocks.insert(bid_dis.clone());
                                        this.secret_nudge_block_id = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        if self.find_bar.open {
            let e1 = cx.entity().clone();
            let e2 = cx.entity().clone();
            let e3 = cx.entity().clone();
            let e4 = cx.entity().clone();
            let e5 = cx.entity().clone();
            let e6 = cx.entity().clone();
            center_col = center_col.child(render_find_bar(
                &self.find_bar,
                self.prefs.locale,
                FindBarActions {
                    find_input: Some(self.find_input.clone()),
                    replace_input: Some(self.replace_input.clone()),
                    on_prev: Some(Rc::new(move |win, cx| {
                        e1.update(cx, |this, cx| this.jump_find_match(false, win, cx));
                    })),
                    on_next: Some(Rc::new(move |win, cx| {
                        e2.update(cx, |this, cx| this.jump_find_match(true, win, cx));
                    })),
                    on_toggle_case: Some(Rc::new(move |_, cx| {
                        e3.update(cx, |this, cx| {
                            this.find_bar.case_sensitive = !this.find_bar.case_sensitive;
                            this.recompute_find_matches();
                            cx.notify();
                        });
                    })),
                    on_toggle_replace: Some(Rc::new(move |_, cx| {
                        e4.update(cx, |this, cx| {
                            this.find_bar.replace_open = !this.find_bar.replace_open;
                            cx.notify();
                        });
                    })),
                    on_replace_all: Some(Rc::new(move |win, cx| {
                        e5.update(cx, |this, cx| this.replace_all_find_matches(win, cx));
                    })),
                    on_close: Some(Rc::new(move |_, cx| {
                        e6.update(cx, |this, cx| {
                            this.find_bar.open = false;
                            cx.notify();
                        });
                    })),
                },
                cx,
            ));
        }

        if self.fresh_onboarding {
            let e1 = cx.entity().clone();
            let e2 = cx.entity().clone();
            let e3 = cx.entity().clone();
            let e4 = cx.entity().clone();
            center_col = center_col.child(render_fresh_onboarding_view(
                &self.data_dir.display().to_string(),
                self.prefs.locale,
                OnboardingActions {
                    on_start_local: Some(Rc::new(move |_, cx| {
                        e1.update(cx, |this, cx| {
                            let conn_gen = this.sync.generation();
                            this.bridge.send(BgCommand::StartLocalWorkspace { conn_gen });
                            this.status_note = SharedString::from(t(this.prefs.locale).onboard_creating);
                            cx.notify();
                        });
                    })),
                    on_open_pair: Some(Rc::new(move |_, cx| {
                        e2.update(cx, |this, cx| {
                            this.devices_panel.unclaimed_fresh = true;
                            this.devices_panel.active_onboard_tab =
                                crate::workbench_panels::SpaceOnboardTab::Claim;
                            this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                        });
                    })),
                    on_open_recover: Some(Rc::new(move |_, cx| {
                        e3.update(cx, |this, cx| {
                            this.devices_panel.unclaimed_fresh = true;
                            this.devices_panel.active_onboard_tab =
                                crate::workbench_panels::SpaceOnboardTab::Recover;
                            this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                        });
                    })),
                    on_retry_connect: Some(Rc::new(move |_, cx| {
                        e4.update(cx, |this, cx| this.retry_connect(cx));
                    })),
                },
                cx,
            ));
        } else {
            if let Some(guidance) = &self.offline_guidance {
                center_col = center_col.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_4()
                        .py_2()
                        .bg(pal.amber_soft)
                        .border_b_1()
                        .border_color(pal.amber.opacity(0.4))
                        .text_xs()
                        .text_color(pal.amber)
                        .child(format!("{} · {guidance}", self.data_dir.display()))
                        .child(
                            UiButton::new("offline-retry")
                                .primary()
                                .compact()
                                .label(t(self.prefs.locale).topbar_reconnect)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.retry_connect(cx);
                                })),
                        ),
                );
            }

            let active_reader_entry = self.reader_block_id.as_deref().and_then(|bid| {
                ordered
                    .iter()
                    .copied()
                    .find(|e| e.confirmed.id == bid && !e.is_locked())
            });
            if let Some(reader_entry) = active_reader_entry {
                center_col = center_col.child(self.render_focus_reader_surface(
                    &active_buf_name,
                    reader_entry,
                    &pal,
                    cx,
                ));
            } else if ordered.is_empty() && self.connected_port.is_some() {
                center_col = center_col.child(
                    div()
                        .flex_1()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(
                            div()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.block_empty_stream),
                        )
                        .child(
                            UiButton::new("empty-new-block")
                                .primary()
                                .large()
                                .pill()
                                .icon(IconName::Plus)
                                .label(s.topbar_new_block)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.create_new_block(cx);
                                })),
                        ),
                );
            } else {
                let list = v_virtual_list(
                    cx.entity().clone(),
                    "stage-b-block-list",
                    item_sizes,
                    |this, range, window, cx| this.render_cards(range, window, cx),
                )
                .track_scroll(&self.scroll_handle)
                .size_full()
                .pt_3()
                .pb_2();

                let stream_bounds_ref = self.stream_canvas_bounds.clone();
                let need_caret_scroll = self.pending_scroll_caret_into_view;
                let weak_caret = cx.entity().downgrade();
                center_col = center_col.child(
                    div()
                        .id("stage-b-stream-canvas")
                        .relative()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.blur_focused_block(window, cx);
                            }),
                        )
                        .on_scroll(cx.listener(|this, _, _, cx| {
                            if this.clear_overflow_menu_state() {
                                cx.notify();
                            }
                        }))
                        .child(list)
                        .child(
                            canvas(
                                move |bounds, window, cx| {
                                    *stream_bounds_ref.borrow_mut() = Some(bounds);
                                    if need_caret_scroll {
                                        let weak = weak_caret.clone();
                                        window.defer(cx, move |_, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                this.adjust_scroll_for_focused_caret(cx);
                                            });
                                        });
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full()
                            .top_0()
                            .left_0(),
                        )
                        .vertical_scrollbar(&self.scroll_handle),
                );
            }
        }

        // Minimal 26px StatusBar scoped to center column (allows full-height sidebar divider)
        let block_count_text = if ordered.len() == 1 {
            s.sidebar_block_count_one.to_string()
        } else {
            format_count(s.sidebar_block_count, ordered.len())
        };

        let exit_diag = if self.prefs.show_diagnostics {
            let exit_label: String = match self.exit_guard() {
                ExitGuard::Clean => "clean".to_string(),
                ExitGuard::PendingInFlight { count } => format!("in_flight:{count}"),
                ExitGuard::PendingSealedCommits { count } => format!("sealed:{count}"),
                ExitGuard::UnsavedDrafts { block_ids } => format!("drafts:{}", block_ids.len()),
            };
            Some(format!(
                " · WS Δ {} · Refetch {} · {exit_label}",
                self.sync.ws_delta_merges(),
                self.sync.full_refetch_count()
            ))
        } else {
            None
        };

        let footer_hint = if !self.vim.enabled && self.status_note.is_empty() {
            let k_sc = format_shortcut("Mod+K");
            let qc_sc = format_shortcut("Mod+Shift+N");
            let enter_sc = format_shortcut("Mod+Enter");
            format_placeholders(
                t(self.prefs.locale).empty_stream_shortcuts_hint,
                &[("cmd", &k_sc), ("qc", &qc_sc), ("enter", &enter_sc)],
            )
        } else {
            String::new()
        };

        let status_bar = div()
            .w_full()
            .h(px(26.0))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .bg(pal.bg_elev)
            .border_t_1()
            .border_color(pal.border_subtle)
            .text_xs()
            .text_color(pal.text_muted)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(self.vim.enabled, |el| {
                        let op = self.vim.pending_operator();
                        let label = if let Some(ch) = op {
                            format!("{} · {ch}", self.vim.mode.label())
                        } else {
                            self.vim.mode.label().to_string()
                        };
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(pal.bg_active)
                                .text_color(pal.accent)
                                .font_weight(FontWeight::MEDIUM)
                                .child(label),
                        )
                    })
                    .when(!self.status_note.is_empty(), |el| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(self.status_note.clone()),
                        )
                    })
                    .when(!footer_hint.is_empty(), |el| el.child(footer_hint)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .font_features(tnum_features())
                    .child(block_count_text)
                    .when_some(exit_diag, |el, diag| el.child(diag)),
            );

        center_col = center_col.child(status_bar);

        // Workspace = Full-Height Left Sidebar + Center Stream + Optional Interactive Right Drawer
        let mut workspace = div().flex_1().w_full().flex().min_h_0();
        if sidebar_visible {
            workspace = workspace.child(self.render_sidebar(&buffers, active_buf.as_deref(), &pal, cx));
        }
        workspace = workspace.child(center_col);

        let right_drawer: Option<AnyElement> = match self.active_drawer {
            ActiveDrawer::None => None,
            ActiveDrawer::Clipboard => Some(render_clipboard_panel(
                100,
                &self.clipboard_drawer,
                self.build_clipboard_panel_actions(cx),
            )),
            ActiveDrawer::History => Some(render_history_panel(
                200,
                &self.history_panel,
                self.build_history_panel_actions(cx),
            )),
            ActiveDrawer::Trash => Some(render_trash_panel(
                300,
                &self.trash_panel,
                self.build_trash_panel_actions(cx),
            )),
            ActiveDrawer::DevicesAndSpace => Some(render_devices_panel(
                400,
                &self.devices_panel,
                self.build_devices_panel_actions(cx),
            )),
        };
        if let Some(drawer) = right_drawer {
            workspace = workspace.child(
                div()
                    .w(px(420.0))
                    .h_full()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(pal.border_subtle)
                    .bg(pal.bg_elev)
                    .child(drawer),
            );
        }

        // Modal / Overlay layer
        let active_modal_layer: Option<AnyElement> = match &self.active_modal {
            ActiveModal::None => {
                if let Some(clip_id) = self.clipboard_drawer.lightbox_clip_id.clone() {
                    let e_close = cx.entity().clone();
                    let e_close_btn = cx.entity().clone();
                    let e_copy_btn = cx.entity().clone();
                    let copy_clip_id = clip_id.clone();
                    let item_meta = self
                        .clipboard_drawer
                        .items
                        .iter()
                        .find(|i| i.clip_id == clip_id)
                        .cloned();
                    let full_img = self.clipboard_drawer.full_image_cache.get(&clip_id);
                    let is_full_res = full_img.is_some();
                    let display_img = full_img.or_else(|| {
                        item_meta.as_ref().and_then(|i| {
                            self.clipboard_drawer
                                .thumb_cache
                                .get_or_decode(&i.clip_id, i.thumb_data_url.as_deref())
                        })
                    });
                    let viewport_h = f32::from(window.viewport_size().height).max(480.0);
                    let avail_w = (viewport_w - 96.0).max(320.0);
                    let avail_h = (viewport_h - 160.0).max(240.0);

                    let meta_text = {
                        let dims = display_img
                            .as_ref()
                            .filter(|_| is_full_res)
                            .map(|(_, w, h)| (*w, *h))
                            .or_else(|| {
                                item_meta
                                    .as_ref()
                                    .and_then(|i| i.width.zip(i.height))
                            });
                        let bytes_str = item_meta
                            .as_ref()
                            .and_then(|i| i.blob_bytes)
                            .filter(|&b| b > 0)
                            .map(|b| {
                                let bf = b as f64;
                                if bf >= 1024.0 * 1024.0 {
                                    format!("{:.1} MiB", bf / (1024.0 * 1024.0))
                                } else if bf >= 1024.0 {
                                    format!("{:.1} KiB", bf / 1024.0)
                                } else {
                                    format!("{b} B")
                                }
                            });
                        let mut parts = Vec::new();
                        if let Some((w, h)) = dims {
                            parts.push(format!("{w} × {h}"));
                        }
                        if let Some(sz) = bytes_str {
                            parts.push(sz);
                        }
                        if self.clipboard_drawer.lightbox_loading && !is_full_res {
                            parts.push(s.clip_lightbox_loading.to_string());
                        } else if let Some(ref err) = self.clipboard_drawer.lightbox_error {
                            parts.push(format_placeholders(
                                s.clip_lightbox_unavailable,
                                &[("err", err.as_str())],
                            ));
                        }
                        if parts.is_empty() {
                            s.clip_lightbox_title.to_string()
                        } else {
                            parts.join(" · ")
                        }
                    };

                    Some(
                        div()
                            .id("clip-lightbox-backdrop")
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p_6()
                            .bg(pal.scrim)
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                e_close.update(cx, |this, cx| {
                                    this.clipboard_drawer.lightbox_clip_id = None;
                                    this.clipboard_drawer.lightbox_loading = false;
                                    this.clipboard_drawer.lightbox_error = None;
                                    cx.notify();
                                });
                            })
                            .child(
                                ui_modal_surface(920.0, &pal)
                                    .flex()
                                    .flex_col()
                                    .gap_2p5()
                                    .p_3()
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_4()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_features(tnum_features())
                                                    .text_color(pal.text_secondary)
                                                    .child(meta_text),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        UiButton::new("clip-lb-copy")
                                                            .secondary()
                                                            .compact()
                                                            .icon(IconName::Copy)
                                                            .label(s.clip_lightbox_copy)
                                                            .on_click(move |_, _, cx| {
                                                                let cid = copy_clip_id.clone();
                                                                e_copy_btn.update(cx, |this, _| {
                                                                    this.bridge.send(
                                                                        BgCommand::ClipApply {
                                                                            clip_id: cid,
                                                                        },
                                                                    );
                                                                });
                                                            }),
                                                    )
                                                    .child(ui_close_button(
                                                        "clip-lb-close",
                                                        s.common_close,
                                                        move |_, _, cx| {
                                                            e_close_btn.update(cx, |this, cx| {
                                                                this.clipboard_drawer
                                                                    .lightbox_clip_id = None;
                                                                this.clipboard_drawer
                                                                    .lightbox_loading = false;
                                                                this.clipboard_drawer
                                                                    .lightbox_error = None;
                                                                cx.notify();
                                                            });
                                                        },
                                                    )),
                                            ),
                                    )
                                    .when_some(display_img, |el, (render_img, w, h)| {
                                        let target_w = if is_full_res {
                                            w.max(1) as f32
                                        } else {
                                            item_meta
                                                .as_ref()
                                                .and_then(|i| i.width)
                                                .unwrap_or(w)
                                                .max(1) as f32
                                        };
                                        let target_h = if is_full_res {
                                            h.max(1) as f32
                                        } else {
                                            item_meta
                                                .as_ref()
                                                .and_then(|i| i.height)
                                                .unwrap_or(h)
                                                .max(1) as f32
                                        };
                                        let scale = (avail_w / target_w)
                                            .min(avail_h / target_h)
                                            .min(1.0);
                                        let disp_w = (target_w * scale).round().max(64.0);
                                        let disp_h = (target_h * scale).round().max(48.0);
                                        el.child(
                                            div()
                                                .rounded(px(6.0))
                                                .overflow_hidden()
                                                .bg(pal.bg_inset)
                                                .border_1()
                                                .border_color(pal.image_outline)
                                                .child(
                                                    gpui_kit::img(render_img)
                                                        .w(px(disp_w))
                                                        .h(px(disp_h)),
                                                ),
                                        )
                                    }),
                            )
                            .into_any_element(),
                    )
                } else {
                    None
                }
            }
            ActiveModal::QuickCapture => {
                let e_hit = cx.entity().clone();
                let e_cap = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(render_quick_capture_modal(
                    &self.quick_capture,
                    self.prefs.locale,
                    QuickCaptureActions {
                        input: Some(self.quick_capture_input.clone()),
                        default_buffer: self.prefs.effective_default_buffer(),
                        on_select_hit: Some(Rc::new(move |buf_id, blk_id, win, cx| {
                            e_hit.update(cx, |this, cx| {
                                this.jump_from_quick_capture(&buf_id, &blk_id, win, cx);
                            });
                        })),
                        on_capture_new: Some(Rc::new(move |win, cx| {
                            e_cap.update(cx, |this, cx| {
                                this.submit_quick_capture(true, win, cx);
                            });
                        })),
                        on_close: Some(Rc::new(move |win, cx| {
                            e_cls.update(cx, |this, cx| {
                                this.close_quick_capture(win, cx);
                            });
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::CommandPalette => {
                let e_exec = cx.entity().clone();
                let e_close = cx.entity().clone();
                let e_plugins = cx.entity().clone();
                Some(render_command_palette_modal(
                    &self.command_palette,
                    self.prefs.locale,
                    CommandPaletteActions {
                        query_input: Some(self.cmd_palette_input.clone()),
                        plugin_count: self.plugin_manager.catalog.len(),
                        on_open_plugins: Some(Rc::new(move |_, cx| {
                            e_plugins.update(cx, |this, cx| {
                                this.open_plugins_modal(cx);
                            });
                        })),
                        on_execute: Some(Rc::new(move |act, win, cx| {
                            e_exec.update(cx, |this, cx| {
                                this.execute_command_palette_action(act, win, cx);
                            });
                        })),
                        on_close: Some(Rc::new(move |win, cx| {
                            e_close.update(cx, |this, cx| {
                                this.active_modal = ActiveModal::None;
                                this.restore_editor_focus(win, cx);
                                cx.notify();
                            });
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::BufferSwitcher => {
                let e1 = cx.entity().clone();
                let e2 = cx.entity().clone();
                let e3 = cx.entity().clone();
                let e4 = cx.entity().clone();
                let e5 = cx.entity().clone();
                let e6 = cx.entity().clone();
                Some(render_buffer_switcher_modal(
                    &self.buffer_switcher,
                    &buffers,
                    active_buf.as_deref(),
                    self.prefs.locale,
                    BufferSwitcherActions {
                        query_input: Some(self.buffer_switcher_input.clone()),
                        on_select_buffer: Some(Rc::new(move |bid, _, cx| {
                            e1.update(cx, |this, cx| {
                                this.active_modal = ActiveModal::None;
                                this.switch_buffer(bid, cx);
                            });
                        })),
                        on_create_buffer: Some(Rc::new(move |name, _, cx| {
                            e2.update(cx, |this, cx| {
                                this.active_modal = ActiveModal::None;
                                this.bridge.send(BgCommand::CreateBuffer { name });
                                cx.notify();
                            });
                        })),
                        on_rename_buffer: Some(Rc::new(move |bid, name, win, cx| {
                            e3.update(cx, |this, cx| {
                                this.buffer_name_input.update(cx, |st, cx| {
                                    st.set_value(name.clone(), win, cx);
                                    st.focus(win, cx);
                                });
                                this.active_modal = ActiveModal::RenameBuffer {
                                    buffer_id: bid,
                                    current_name: name,
                                };
                                cx.notify();
                            });
                        })),
                        on_move_buffer: Some(Rc::new(move |bid, dir, _, cx| {
                            e4.update(cx, |this, _| {
                                let bufs = this.sync.buffers();
                                if let Some(ix) = bufs.iter().position(|b| b.id == bid) {
                                    let req = if dir < 0 && ix > 0 {
                                        PatchBufferRequest {
                                            name: None,
                                            before_id: Some(bufs[ix - 1].id.clone()),
                                            after_id: None,
                                        }
                                    } else if dir > 0 && ix + 1 < bufs.len() {
                                        PatchBufferRequest {
                                            name: None,
                                            before_id: None,
                                            after_id: Some(bufs[ix + 1].id.clone()),
                                        }
                                    } else {
                                        return;
                                    };
                                    this.bridge.send(BgCommand::PatchBuffer {
                                        buffer_id: bid,
                                        request: req,
                                    });
                                }
                            });
                        })),
                        on_delete_buffer: Some(Rc::new(move |bid, name, count, _, cx| {
                            e5.update(cx, |this, cx| {
                                this.active_modal = ActiveModal::ConfirmDeleteBuffer {
                                    buffer_id: bid,
                                    name,
                                    block_count: count,
                                };
                                cx.notify();
                            });
                        })),
                        on_close: Some(Rc::new(move |_, cx| {
                            e6.update(cx, |this, cx| {
                                this.active_modal = ActiveModal::None;
                                cx.notify();
                            });
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::Shortcuts => {
                let e_close = cx.entity().clone();
                let e_prefs = cx.entity().clone();
                Some(render_shortcuts_modal(
                    &self.prefs,
                    Some(Rc::new(move |_, cx| {
                        e_prefs.update(cx, |this, cx| {
                            this.open_appearance_popover(cx);
                        });
                    })),
                    Some(Rc::new(move |_, cx| {
                        e_close.update(cx, |this, cx| {
                            this.active_modal = ActiveModal::None;
                            cx.notify();
                        });
                    })),
                    cx,
                ))
            }
            ActiveModal::PluginsManager => {
                let panel = render_plugin_manager_panel(
                    500,
                    &self.plugin_manager,
                    self.build_plugin_manager_actions(cx),
                    self.mermaid_cache.clone(),
                    self.security_audit.clone(),
                );
                let e_close = cx.entity().clone();
                Some(crate::workbench_overlays::render_modal_backdrop(
                    "modal-plugins-manager",
                    920.0,
                    Some(Rc::new(move |win, cx| {
                        e_close.update(cx, |this, cx| {
                            this.active_modal = ActiveModal::None;
                            this.restore_editor_focus(win, cx);
                            cx.notify();
                        });
                    })),
                    div().w_full().h(px(600.0)).child(panel).into_any_element(),
                    cx,
                ))
            }
            ActiveModal::DevicesAndSpace => {
                let panel = render_devices_panel(
                    400,
                    &self.devices_panel,
                    self.build_devices_panel_actions(cx),
                );
                let e_close = cx.entity().clone();
                Some(crate::workbench_overlays::render_modal_backdrop(
                    "modal-devices-and-space",
                    680.0,
                    Some(Rc::new(move |win, cx| {
                        e_close.update(cx, |this, cx| {
                            this.active_modal = ActiveModal::None;
                            this.restore_editor_focus(win, cx);
                            cx.notify();
                        });
                    })),
                    div().w_full().h(px(580.0)).child(panel).into_any_element(),
                    cx,
                ))
            }
            ActiveModal::AppearancePopover => {
                let e1 = cx.entity().clone();
                let e_pal = cx.entity().clone();
                let e2 = cx.entity().clone();
                let e3 = cx.entity().clone();
                let e4 = cx.entity().clone();
                let e5 = cx.entity().clone();
                let e6 = cx.entity().clone();
                let e7 = cx.entity().clone();
                let e8 = cx.entity().clone();
                let e9 = cx.entity().clone();
                let e10 = cx.entity().clone();
                let e_def_buf = cx.entity().clone();
                let e_rec = cx.entity().clone();
                let e_set_hk = cx.entity().clone();
                let e_copy_cmd = cx.entity().clone();
                Some(render_appearance_popover(
                    &self.prefs,
                    AppearancePopoverActions {
                        default_buffer_input: Some(self.default_buffer_pref_input.clone()),
                        on_save_default_buffer: Some(Rc::new(move |win, cx| {
                            e_def_buf.update(cx, |this, cx| {
                                this.save_default_buffer_pref(win, cx);
                            });
                        })),
                        on_set_theme: Some(Rc::new(move |pref, win, cx| {
                            e1.update(cx, |this, cx| this.apply_theme_pref(pref, win, cx));
                        })),
                        on_set_palette: Some(Rc::new(move |palette, win, cx| {
                            e_pal.update(cx, |this, cx| this.apply_palette_pref(palette, win, cx));
                        })),
                        on_set_locale: Some(Rc::new(move |loc, win, cx| {
                            e2.update(cx, |this, cx| this.apply_locale_pref(loc, win, cx));
                        })),
                        on_toggle_vim: Some(Rc::new(move |_, cx| {
                            e3.update(cx, |this, cx| {
                                let next = !this.prefs.vim_enabled;
                                this.prefs.vim_enabled = next;
                                this.prefs.save();
                                this.vim.set_enabled(next);
                                cx.notify();
                            });
                        })),
                        on_set_hotkey: Some(Rc::new(move |preset, win, cx| {
                            e4.update(cx, |this, cx| {
                                let _ = this.set_global_hotkey_binding(
                                    GlobalHotkeySlot::ToggleWindow,
                                    GlobalHotkeyBinding::from_preset(preset),
                                    win,
                                    cx,
                                );
                            });
                        })),
                        recording_hotkey_slot: self.recording_hotkey_slot,
                        on_toggle_record_hotkey: Some(Rc::new(move |slot, win, cx| {
                            e_rec.update(cx, |this, cx| {
                                this.begin_or_toggle_hotkey_recording(slot, win, cx);
                            });
                        })),
                        on_set_global_hotkey: Some(Rc::new(move |slot, binding, win, cx| {
                            e_set_hk.update(cx, |this, cx| {
                                let _ = this.set_global_hotkey_binding(slot, binding, win, cx);
                            });
                        })),
                        on_copy_cli_command: Some(Rc::new(move |cmd, win, cx| {
                            e_copy_cmd.update(cx, |this, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                                this.push_toast(
                                    t(this.prefs.locale).common_copied.to_string(),
                                    win,
                                    cx,
                                );
                                cx.notify();
                            });
                        })),
                        on_toggle_hide_dock: Some(Rc::new(move |_, cx| {
                            e5.update(cx, |this, cx| {
                                let next = !this.prefs.hide_dock_icon;
                                this.prefs.hide_dock_icon = next;
                                this.prefs.save();
                                cx.set_activation_policy(if next {
                                    gpui_kit::ActivationPolicy::Accessory
                                } else {
                                    gpui_kit::ActivationPolicy::Regular
                                });
                                cx.notify();
                            });
                        })),
                        on_toggle_diagnostics: Some(Rc::new(move |_, cx| {
                            e6.update(cx, |this, cx| {
                                this.prefs.show_diagnostics = !this.prefs.show_diagnostics;
                                this.prefs.save();
                                cx.notify();
                            });
                        })),
                        on_open_shortcuts: Some(Rc::new(move |_, cx| {
                            e7.update(cx, |this, cx| {
                                this.recording_hotkey_slot = None;
                                this.active_modal = ActiveModal::Shortcuts;
                                cx.notify();
                            });
                        })),
                        on_open_plugins: Some(Rc::new(move |_, cx| {
                            e8.update(cx, |this, cx| this.open_plugins_modal(cx));
                        })),
                        on_open_devices: Some(Rc::new(move |_, cx| {
                            e9.update(cx, |this, cx| {
                                this.recording_hotkey_slot = None;
                                this.active_modal = ActiveModal::None;
                                this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                            });
                        })),
                        on_close: Some(Rc::new(move |_, cx| {
                            e10.update(cx, |this, cx| {
                                this.recording_hotkey_slot = None;
                                this.active_modal = ActiveModal::None;
                                cx.notify();
                            });
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::VaultDialog => {
                let e1 = cx.entity().clone();
                let e2 = cx.entity().clone();
                let e3 = cx.entity().clone();
                let e4 = cx.entity().clone();
                let e5 = cx.entity().clone();
                let e6 = cx.entity().clone();
                let e7 = cx.entity().clone();
                let e8 = cx.entity().clone();
                let e9 = cx.entity().clone();
                let e10 = cx.entity().clone();
                let e11 = cx.entity().clone();
                let e12 = cx.entity().clone();
                Some(render_vault_dialog(
                    self.vault.is_locked(),
                    self.vault.has_vault_header(),
                    self.vault_dialog_tab,
                    &self.bridge.vault_panel,
                    &self.blocked_ops,
                    self.prefs.locale,
                    VaultDialogActions {
                        passphrase_input: Some(self.bridge.vault_passphrase_input.clone()),
                        new_passphrase_input: Some(self.vault_new_pass_input.clone()),
                        confirm_passphrase_input: Some(self.vault_confirm_pass_input.clone()),
                        recovery_words_input: Some(self.vault_recovery_input.clone()),
                        on_select_tab: Some(Rc::new(move |tab, _, cx| {
                            e1.update(cx, |this, cx| {
                                this.vault_dialog_tab = tab;
                                this.bridge.vault_panel.error_message = None;
                                this.bridge.vault_panel.info_message = None;
                                cx.notify();
                            });
                        })),
                        on_biometric_unlock: Some(Rc::new(move |_, cx| {
                            e2.update(cx, |this, cx| {
                                let _ = this.trigger_biometric_unlock(cx);
                            });
                        })),
                        on_passphrase_unlock: Some(Rc::new(move |enable_bio, win, cx| {
                            e3.update(cx, |this, cx| {
                                let pass = Zeroizing::new(
                                    this.bridge
                                        .vault_passphrase_input
                                        .read(cx)
                                        .value()
                                        .to_string(),
                                );
                                let _ = this.unlock_vault_with_passphrase_and_biometric(
                                    &pass, enable_bio, win, cx,
                                );
                            });
                        })),
                        on_toggle_enroll_checkbox: Some(Rc::new(move |checked, _, cx| {
                            e4.update(cx, |this, cx| {
                                this.bridge.vault_panel.enroll_on_passphrase_unlock = checked;
                                cx.notify();
                            });
                        })),
                        on_init_vault: Some(Rc::new(move |win, cx| {
                            e5.update(cx, |this, cx| {
                                let pass = Zeroizing::new(
                                    this.bridge
                                        .vault_passphrase_input
                                        .read(cx)
                                        .value()
                                        .to_string(),
                                );
                                let confirm = Zeroizing::new(
                                    this.vault_confirm_pass_input
                                        .read(cx)
                                        .value()
                                        .to_string(),
                                );
                                if pass.chars().count() < 8 {
                                    this.bridge.vault_panel.error_message = Some(
                                        t(this.prefs.locale).vault_passphrase_too_short.to_string(),
                                    );
                                    cx.notify();
                                    return;
                                }
                                if pass.as_str() != confirm.as_str() {
                                    this.bridge.vault_panel.error_message =
                                        Some(t(this.prefs.locale).vault_err_mismatch.to_string());
                                    cx.notify();
                                    return;
                                }
                                if let Err(err) = this.initialize_vault_header(&pass, cx) {
                                    this.bridge.vault_panel.error_message =
                                        Some(err.message().to_string());
                                } else {
                                    this.clear_vault_passphrase_input(win, cx);
                                    this.close_vault_panel(win, cx);
                                }
                                cx.notify();
                            });
                        })),
                        on_change_passphrase: Some(Rc::new(move |win, cx| {
                            e6.update(cx, |this, cx| {
                                let p1 = Zeroizing::new(
                                    this.vault_new_pass_input.read(cx).value().to_string(),
                                );
                                let p2 = Zeroizing::new(
                                    this.vault_confirm_pass_input.read(cx).value().to_string(),
                                );
                                if p1.as_str() != p2.as_str() {
                                    this.bridge.vault_panel.error_message =
                                        Some(t(this.prefs.locale).vault_err_mismatch.to_string());
                                    cx.notify();
                                    return;
                                }
                                match this.change_vault_passphrase(&p1, cx) {
                                    Ok(()) => {
                                        this.clear_vault_passphrase_input(win, cx);
                                        this.close_vault_panel(win, cx);
                                    }
                                    Err(err) => {
                                        this.bridge.vault_panel.error_message =
                                            Some(err.message().to_string());
                                    }
                                }
                                cx.notify();
                            });
                        })),
                        on_recover_with_words: Some(Rc::new(move |win, cx| {
                            e7.update(cx, |this, cx| {
                                let words = Zeroizing::new(
                                    this.vault_recovery_input.read(cx).value().to_string(),
                                );
                                if let Err(err) = this.unlock_vault_with_recovery(&words, win, cx) {
                                    this.bridge.vault_panel.error_message =
                                        Some(err.message().to_string());
                                }
                                cx.notify();
                            });
                        })),
                        on_enroll_biometric: Some(Rc::new(move |win, cx| {
                            e8.update(cx, |this, cx| {
                                let pass = Zeroizing::new(
                                    this.bridge
                                        .vault_passphrase_input
                                        .read(cx)
                                        .value()
                                        .to_string(),
                                );
                                let _ = this.enroll_biometric_with_passphrase(&pass, win, cx);
                            });
                        })),
                        on_disable_biometric: Some(Rc::new(move |_, cx| {
                            e9.update(cx, |this, cx| this.disable_biometric_unlock(cx));
                        })),
                        on_lock_now: Some(Rc::new(move |win, cx| {
                            e10.update(cx, |this, cx| {
                                let _ = this.hide_or_lock_atomic(win, cx);
                            });
                        })),
                        on_rekey_blocked_ops: Some(Rc::new(move |_, cx| {
                            e11.update(cx, |this, cx| {
                                for op in this.blocked_ops.clone() {
                                    let Some(ref mnw) = op.mnw1_b64 else {
                                        continue;
                                    };
                                    if let Ok(pt) = this.vault.decrypt_raw_b64(
                                        &op.block_id,
                                        &op.op_id,
                                        &op.old_key_id,
                                        &op.mnb1_b64,
                                        mnw,
                                    ) {
                                        if let Ok(rekey) =
                                            this.vault.seal_fresh_rekey_payload(&op.block_id, &pt)
                                        {
                                            this.bridge.send(BgCommand::RekeyBlockedOp {
                                                op_id: op.op_id,
                                                request: Tier2RekeyPayload {
                                                    op_id: rekey.op_id,
                                                    key_id: rekey.key_id,
                                                    mnb1_b64: rekey.mnb1_b64,
                                                    mnw1_b64: rekey.mnw1_b64,
                                                },
                                            });
                                        }
                                    }
                                }
                                this.bridge.send(BgCommand::LoadBlockedOps);
                                cx.notify();
                            });
                        })),
                        on_close: Some(Rc::new(move |win, cx| {
                            e12.update(cx, |this, cx| this.close_vault_panel(win, cx));
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::NewBuffer | ActiveModal::RenameBuffer { .. } => {
                let is_rename = matches!(self.active_modal, ActiveModal::RenameBuffer { .. });
                let e_sub = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(render_buffer_name_modal(
                    is_rename,
                    &self.buffer_name_input,
                    self.prefs.locale,
                    Some(Rc::new(move |win, cx| {
                        e_sub.update(cx, |this, cx| this.submit_buffer_name_modal(win, cx));
                    })),
                    Some(Rc::new(move |_, cx| {
                        e_cls.update(cx, |this, cx| {
                            this.active_modal = ActiveModal::None;
                            cx.notify();
                        });
                    })),
                    cx,
                ))
            }
            ActiveModal::ConfirmDeleteBuffer {
                buffer_id,
                name,
                block_count,
            } => {
                let bid = buffer_id.clone();
                let e_ok = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(render_confirm_delete_buffer_modal(
                    name,
                    *block_count,
                    self.prefs.locale,
                    Some(Rc::new(move |_, cx| {
                        let target = bid.clone();
                        e_ok.update(cx, |this, cx| {
                            this.active_modal = ActiveModal::None;
                            this.bridge.send(BgCommand::DeleteBuffer { buffer_id: target });
                            cx.notify();
                        });
                    })),
                    Some(Rc::new(move |_, cx| {
                        e_cls.update(cx, |this, cx| {
                            this.active_modal = ActiveModal::None;
                            cx.notify();
                        });
                    })),
                    cx,
                ))
            }
            ActiveModal::LanguagePicker { block_id } => {
                let current_lang = self
                    .sync
                    .block(block_id)
                    .map(|b| b.confirmed.lang.clone())
                    .unwrap_or_else(|| "markdown".to_string());
                let bid = block_id.clone();
                let e_sel = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(render_language_picker_modal(
                    &current_lang,
                    self.prefs.locale,
                    Some(Rc::new(move |lang, _, cx| {
                        let target = bid.clone();
                        e_sel.update(cx, |this, cx| {
                            this.active_modal = ActiveModal::None;
                            if !supports_rich_view_mode(lang) {
                                this.view_modes.remove(&target);
                            }
                            this.bridge.send(BgCommand::PatchBlockLang {
                                block_id: target,
                                lang: lang.to_string(),
                            });
                            cx.notify();
                        });
                    })),
                    Some(Rc::new(move |_, cx| {
                        e_cls.update(cx, |this, cx| {
                            this.active_modal = ActiveModal::None;
                            cx.notify();
                        });
                    })),
                    cx,
                ))
            }
        };

        let mut root_shell = div()
            .id("stage-b-daemon-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(pal.bg)
            .text_color(pal.text)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_capture_key_down(event, window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_root_key_down(event, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleCommandPalette, window, cx| {
                if this.active_modal == ActiveModal::CommandPalette {
                    this.active_modal = ActiveModal::None;
                    this.restore_editor_focus(window, cx);
                    cx.notify();
                } else {
                    this.open_command_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleBufferSwitcher, window, cx| {
                if this.active_modal == ActiveModal::BufferSwitcher {
                    this.active_modal = ActiveModal::None;
                    this.restore_editor_focus(window, cx);
                    cx.notify();
                } else {
                    this.open_buffer_switcher(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.clear_overflow_menu_state();
                this.sidebar_menu_buffer_id = None;
                this.sidebar_open = !this.sidebar_open;
                this.prefs.sidebar_collapsed = !this.sidebar_open;
                this.prefs.save();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleFindBar, window, cx| {
                this.toggle_find_bar_action(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindNextMatch, window, cx| {
                this.jump_find_match(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindPrevMatch, window, cx| {
                this.jump_find_match(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleClipboardDrawer, _, cx| {
                this.open_drawer(ActiveDrawer::Clipboard, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleShortcutsDialog, _, cx| {
                this.clear_overflow_menu_state();
                this.sidebar_menu_buffer_id = None;
                this.active_modal = if this.active_modal == ActiveModal::Shortcuts {
                    ActiveModal::None
                } else {
                    ActiveModal::Shortcuts
                };
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleVaultDialog, window, cx| {
                if this.active_modal == ActiveModal::VaultDialog {
                    this.close_vault_panel(window, cx);
                } else if !this.vault.is_locked() {
                    if let Some(bid) = this.focused_block_id.clone() {
                        let is_already_locked = this
                            .sync
                            .block(&bid)
                            .is_some_and(|e| e.is_locked());
                        if !is_already_locked {
                            this.lock_block_by_id(&bid, window, cx);
                            return;
                        }
                    }
                    this.open_vault_panel(window, cx);
                } else {
                    this.open_vault_panel(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewBlockBelow, window, cx| {
                if this.active_modal == ActiveModal::QuickCapture {
                    this.submit_quick_capture(true, window, cx);
                    return;
                }
                if this.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.create_new_block(cx);
            }))
            .on_action(cx.listener(|this, _: &NewBuffer, window, cx| {
                this.open_new_buffer_modal(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SaveNow, _, cx| {
                if this.active_modal != ActiveModal::None {
                    return;
                }
                this.flush_dirty_blocks();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FormatFocusedBlock, window, cx| {
                if this.active_modal != ActiveModal::None {
                    return;
                }
                this.dismiss_menus();
                if let Some(bid) = this.focused_block_id.clone() {
                    this.format_any_block_in_memory(&bid, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CopyFocusedBlock, window, cx| {
                if this.active_modal != ActiveModal::None {
                    return;
                }
                this.dismiss_menus();
                if let Some(bid) = this.focused_block_id.clone() {
                    if let Some(entry) = this.sync.block(&bid) {
                        if !(entry.is_locked() && this.vault.is_locked()) {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                entry.draft_text.clone(),
                            ));
                            this.push_toast(t(this.prefs.locale).block_toast_copied, window, cx);
                        }
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &CycleViewMode, window, cx| {
                if this.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(None, false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleBlockSplitMode, window, cx| {
                if this.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(None, true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SetBlockModeSource, window, cx| {
                if this.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(
                    Some(BlockViewMode::Source),
                    false,
                    window,
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SetBlockModeSplit, window, cx| {
                if this.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(
                    Some(BlockViewMode::Split),
                    false,
                    window,
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &SetBlockModePreview, window, cx| {
                if this.active_modal != ActiveModal::None || this.is_reader_open() {
                    return;
                }
                this.set_or_cycle_focused_block_view_mode(
                    Some(BlockViewMode::Preview),
                    false,
                    window,
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &ToggleReaderMode, window, cx| {
                if this.active_modal != ActiveModal::None {
                    return;
                }
                this.toggle_reader_mode(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleQuickCapture, window, cx| {
                if let Some(ref tx) = this.shell_cmd_tx {
                    let _ = tx.send(ShellCommand::ToggleQuickCapture);
                } else if this.active_modal == ActiveModal::QuickCapture {
                    this.close_quick_capture(window, cx);
                } else {
                    this.open_quick_capture_from_shell(false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &AddSelectionToDefaultBuffer, window, cx| {
                if this.active_modal != ActiveModal::None {
                    return;
                }
                this.add_selection_to_default_buffer(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenLanguagePicker, _, cx| {
                if this.active_modal != ActiveModal::None {
                    return;
                }
                this.dismiss_menus();
                if let Some(bid) = this.focused_block_id.clone() {
                    this.active_modal = ActiveModal::LanguagePicker { block_id: bid };
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &FocusPrevBlock, window, cx| {
                if this.active_modal != ActiveModal::None {
                    return;
                }
                this.focus_adjacent_block(-1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusNextBlock, window, cx| {
                if this.active_modal != ActiveModal::None {
                    return;
                }
                this.focus_adjacent_block(1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveBlockUp, _, cx| {
                this.dismiss_menus();
                if let Some(bid) = this.focused_block_id.clone() {
                    this.move_block_relative(&bid, -1);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveBlockDown, _, cx| {
                this.dismiss_menus();
                if let Some(bid) = this.focused_block_id.clone() {
                    this.move_block_relative(&bid, 1);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAllOrBuffer, window, cx| {
                if let Some(bid) = this.focused_block_id.clone() {
                    if let Some(&lid) = this.id_map.get(&bid) {
                        if let Some(ed) = this.editor_pool.get(lid).cloned() {
                            ed.update(cx, |st, cx| st.select_all(window, cx));
                        }
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &DismissTopOverlay, window, cx| {
                this.handle_dismiss_top_overlay(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenHistorySheet, _, cx| {
                this.open_drawer(ActiveDrawer::History, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenTrashSheet, _, cx| {
                this.open_drawer(ActiveDrawer::Trash, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenDevicesDialog, _, cx| {
                this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenPluginsDialog, _, cx| {
                this.open_plugins_modal(cx);
            }))
            .on_action(cx.listener(|this, _: &TriggerSyncNow, _, cx| {
                this.bridge.send(BgCommand::SyncNow);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SwitchThemeSystem, window, cx| {
                this.apply_theme_pref(ThemePreference::System, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchThemeLight, window, cx| {
                this.apply_theme_pref(ThemePreference::Light, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchThemeDark, window, cx| {
                this.apply_theme_pref(ThemePreference::Dark, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchPaletteWarm, window, cx| {
                this.apply_palette_pref(ThemePalette::EditorialWarm, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchPaletteQuartz, window, cx| {
                this.apply_palette_pref(ThemePalette::QuartzCool, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleLocale, window, cx| {
                let next = match this.prefs.locale {
                    Locale::ZhCn => Locale::En,
                    Locale::En => Locale::ZhCn,
                };
                this.apply_locale_pref(next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleVimMode, _, cx| {
                let next = !this.prefs.vim_enabled;
                this.prefs.vim_enabled = next;
                this.prefs.save();
                this.vim.set_enabled(next);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PrevBuffer, _, cx| {
                let bufs = this.sync.buffers();
                if bufs.len() > 1 {
                    let cur = this
                        .sync
                        .active_buffer_id()
                        .and_then(|id| bufs.iter().position(|b| b.id == id))
                        .unwrap_or(0);
                    let prev = if cur == 0 { bufs.len() - 1 } else { cur - 1 };
                    let target = bufs[prev].id.clone();
                    this.switch_buffer(target, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextBuffer, _, cx| {
                let bufs = this.sync.buffers();
                if bufs.len() > 1 {
                    let cur = this
                        .sync
                        .active_buffer_id()
                        .and_then(|id| bufs.iter().position(|b| b.id == id))
                        .unwrap_or(0);
                    let next = (cur + 1) % bufs.len();
                    let target = bufs[next].id.clone();
                    this.switch_buffer(target, cx);
                }
            }))
            .child(title_bar)
            .child(workspace);

        let overflow_menu_layers = self.render_overflow_menu_overlay(&pal, cx);
        let sidebar_menu_layer = self.render_sidebar_menu_overlay(&buffers, &pal, cx);

        for menu in overflow_menu_layers {
            root_shell = root_shell.child(menu);
        }
        if let Some(menu) = sidebar_menu_layer {
            root_shell = root_shell.child(menu);
        }
        if let Some(modal) = active_modal_layer {
            root_shell = root_shell.child(modal);
        }
        if self.new_block_menu_open && self.active_modal == ActiveModal::None {
            let opt_row = |id: &'static str,
                           icon: IconName,
                           icon_bg: gpui_kit::Hsla,
                           icon_fg: gpui_kit::Hsla,
                           title: &'static str,
                           desc: &'static str| {
                div()
                    .id(id)
                    .w_full()
                    .flex()
                    .items_start()
                    .gap_2p5()
                    .px_2p5()
                    .py_2()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(|h| h.bg(pal.bg_hover))
                    .active(|a| a.bg(pal.bg_active))
                    .child(
                        div()
                            .w(px(26.0))
                            .h(px(26.0))
                            .flex_shrink_0()
                            .rounded(px(7.0))
                            .bg(icon_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(icon).with_size(px(14.0)).text_color(icon_fg)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .child(desc),
                            ),
                    )
            };
            let popover_card = ui_popover_surface("tb-new-block-popover", R_POPOVER, &pal)
                .w(px(256.0))
                .p(px(6.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    opt_row(
                        "new-blk-opt-markdown",
                        IconName::FileText,
                        pal.accent.opacity(0.11),
                        pal.accent,
                        s.new_block_kind_markdown,
                        s.new_block_kind_markdown_desc,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_new_block_with_lang("markdown", cx);
                    })),
                )
                .child(
                    opt_row(
                        "new-blk-opt-code",
                        IconName::Code,
                        pal.accent.opacity(0.11),
                        pal.accent,
                        s.new_block_kind_code,
                        s.new_block_kind_code_desc,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_new_block_with_lang("rust", cx);
                    })),
                )
                .child(
                    opt_row(
                        "new-blk-opt-vault",
                        IconName::Lock,
                        pal.amber_soft,
                        pal.amber,
                        s.new_block_kind_vault,
                        s.new_block_kind_vault_desc,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        let after_id = this.focused_block_id.clone();
                        this.new_block_menu_open = false;
                        if this.vault.is_locked() {
                            this.pending_new_tier2_after_unlock = Some(after_id);
                            this.open_vault_panel(window, cx);
                        } else {
                            match this.create_tier2_block_after("", "markdown", None, after_id, cx) {
                                Ok(_) => {
                                    this.push_toast(
                                        t(this.prefs.locale).new_block_kind_vault,
                                        window,
                                        cx,
                                    );
                                }
                                Err(err) => {
                                    this.push_toast(err.message().to_string(), window, cx);
                                }
                            }
                        }
                        cx.notify();
                    })),
                );

            let anchor_bounds = (*self.new_block_anchor_bounds.borrow())
                .filter(|b| b.size.width > px(0.0) && b.size.height > px(0.0));
            if let Some(bounds) = anchor_bounds {
                root_shell = root_shell
                    .child(
                        div()
                            .id("tb-new-block-popover-backdrop")
                            .absolute()
                            .inset_0()
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                this.new_block_menu_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        deferred(
                            Positioner::side(bounds)
                                .placement(Placement::Bottom)
                                .align(Align::End)
                                .offset(px(6.0))
                                .margin(px(8.0))
                                .occlude()
                                .child(popover_card),
                        )
                        .with_priority(POPUP_PRIORITY),
                    );
            } else {
                root_shell = root_shell.child(
                    div()
                        .id("tb-new-block-popover-backdrop")
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_start()
                        .justify_end()
                        .pt(px(44.0))
                        .pr(px(108.0))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            this.new_block_menu_open = false;
                            cx.notify();
                        }))
                        .child(popover_card),
                );
            }
        }

        window_border().child(root_shell)
    }
}

fn evaluate_window_close_wrapper(
    quit_requested: bool,
    exit_guard: ExitGuard,
    locale: Locale,
) -> LifecycleDecision {
    crate::platform_shell::evaluate_window_close_localized(quit_requested, exit_guard, locale)
}

fn replace_occurrences(
    haystack: &str,
    needle: &str,
    replacement: &str,
    case_sensitive: bool,
) -> (String, usize) {
    if needle.is_empty() {
        return (haystack.to_string(), 0);
    }
    if case_sensitive {
        let count = haystack.matches(needle).count();
        if count == 0 {
            return (haystack.to_string(), 0);
        }
        return (haystack.replace(needle, replacement), count);
    }
    let lower_h = haystack.to_lowercase();
    let lower_n = needle.to_lowercase();
    let mut out = String::with_capacity(haystack.len());
    let mut last = 0usize;
    let mut count = 0usize;
    let mut cursor = 0usize;
    while let Some(pos) = lower_h[cursor..].find(&lower_n) {
        let abs = cursor + pos;
        let end = (abs + lower_n.len()).min(haystack.len());
        if haystack.is_char_boundary(abs) && haystack.is_char_boundary(end) {
            out.push_str(&haystack[last..abs]);
            out.push_str(replacement);
            last = end;
            count += 1;
        }
        cursor = end.max(cursor + 1);
    }
    out.push_str(&haystack[last..]);
    (out, count)
}

fn lang_display_name(lang: &str) -> &'static str {
    for &(id, label) in SUPPORTED_LANGUAGES {
        if id.eq_ignore_ascii_case(lang) {
            return label;
        }
    }
    "Plain Text"
}

fn supports_rich_view_mode(lang: &str) -> bool {
    matches!(
        lang.trim().to_ascii_lowercase().as_str(),
        "markdown" | "md" | "mermaid" | "html"
    )
}

fn block_editor_placeholder(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "点击开始记录...",
        Locale::En => "Click to write...",
    }
}

/// Wrap `code` in a fenced code block whose backtick run is strictly longer than
/// any contiguous run of backticks inside `code`, so nested ```` ``` ```` fences
/// never break rendering.
fn wrap_fenced_code(lang: &str, code: &str) -> String {
    let mut max_run = 0usize;
    let mut cur_run = 0usize;
    for b in code.bytes() {
        if b == b'`' {
            cur_run += 1;
            if cur_run > max_run {
                max_run = cur_run;
            }
        } else {
            cur_run = 0;
        }
    }
    let clean_lang: String = lang
        .chars()
        .filter(|&c| c != '`' && c != '\r' && c != '\n')
        .collect();
    let fence = "`".repeat((max_run + 1).max(3));
    if code.ends_with('\n') {
        format!("{fence}{clean_lang}\n{code}{fence}")
    } else {
        format!("{fence}{clean_lang}\n{code}\n{fence}")
    }
}

/// Build a left-aligned dropdown menu item with a fixed `16px` icon slot.
fn render_menu_item(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    label: &'static str,
    danger: bool,
    disabled: bool,
    pal: &EditorialPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    ui_menu_item(id, icon, label, danger, disabled, pal)
}

fn strip_ordered_list_prefix(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() && i < 9 {
        i += 1;
    }
    if i == 0 || i + 1 >= bytes.len() {
        return None;
    }
    if !matches!(bytes[i], b'.' | b')') || bytes[i + 1] != b' ' {
        return None;
    }
    Some(s[i + 2..].trim_start())
}

/// Detect blockquote / list indentation (`px`) and whether a Markdown line starts a list item.
fn markdown_line_indent_and_list_marker(raw_line: &str) -> (f32, bool) {
    let mut leading_spaces = 0usize;
    let mut byte_idx = 0usize;
    for (idx, ch) in raw_line.char_indices() {
        match ch {
            ' ' => {
                leading_spaces += 1;
                byte_idx = idx + 1;
            }
            '\t' => {
                leading_spaces += 2;
                byte_idx = idx + 1;
            }
            _ => {
                byte_idx = idx;
                break;
            }
        }
    }
    let mut s = &raw_line[byte_idx..];
    let mut quote_depth = 0usize;
    while let Some(rest) = s.strip_prefix('>') {
        quote_depth += 1;
        s = rest.trim_start();
    }
    let is_unordered = s
        .strip_prefix("- [ ] ")
        .or_else(|| s.strip_prefix("- [x] "))
        .or_else(|| s.strip_prefix("- [X] "))
        .or_else(|| s.strip_prefix("* [ ] "))
        .or_else(|| s.strip_prefix("* [x] "))
        .or_else(|| s.strip_prefix("* [X] "))
        .or_else(|| s.strip_prefix("- "))
        .or_else(|| s.strip_prefix("* "))
        .or_else(|| s.strip_prefix("+ "))
        .is_some();
    let is_list = is_unordered || strip_ordered_list_prefix(s).is_some();
    let quote_indent = (quote_depth.min(4) as f32) * 14.6;
    if is_list {
        let list_depth = 1 + (leading_spaces / 2).min(6);
        (quote_indent + (list_depth as f32) * 19.6, true)
    } else {
        (quote_indent, false)
    }
}

/// Estimate visual column units for a single Markdown line rendered in reading mode,
/// stripping hidden URL targets (`[label](url)` -> `label`), inline syntax markers
/// (`**`, `__`, `~~`, `` ` ``), and leading block syntax (`### `, `> `, `- [ ] `, `1. `).
fn markdown_reading_visual_units(raw_line: &str) -> f32 {
    let mut s = raw_line.trim_start();
    // Strip leading blockquote markers
    while let Some(rest) = s.strip_prefix('>') {
        s = rest.trim_start();
    }
    // Strip ATX heading prefix (`# ` .. `###### `)
    let hashes = s.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        if let Some(rest) = s[hashes..].strip_prefix(' ') {
            s = rest.trim_start();
        }
    }
    // Strip unordered/task/ordered list prefix (`- [ ] `, `* `, `1. `, etc.)
    if let Some(rest) = s
        .strip_prefix("- [ ] ")
        .or_else(|| s.strip_prefix("- [x] "))
        .or_else(|| s.strip_prefix("- [X] "))
        .or_else(|| s.strip_prefix("* [ ] "))
        .or_else(|| s.strip_prefix("* [x] "))
        .or_else(|| s.strip_prefix("* [X] "))
    {
        s = rest;
    } else if let Some(rest) = s
        .strip_prefix("- ")
        .or_else(|| s.strip_prefix("* "))
        .or_else(|| s.strip_prefix("+ "))
    {
        s = rest;
    } else if let Some(rest) = strip_ordered_list_prefix(s) {
        s = rest;
    }

    // Strip inline Markdown link/image URL payloads and formatting markers.
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut units = 0.0f32;
    while i < bytes.len() {
        // Inline link `[text](url)` or image `![alt](url)`
        let is_img = bytes[i] == b'!' && i + 1 < bytes.len() && bytes[i + 1] == b'[';
        if is_img || bytes[i] == b'[' {
            let open_bracket = if is_img { i + 1 } else { i };
            if let Some(rel_close) = s[open_bracket + 1..].find(']') {
                let close_bracket = open_bracket + 1 + rel_close;
                if close_bracket + 1 < bytes.len() && bytes[close_bracket + 1] == b'(' {
                    if let Some(rel_paren) = s[close_bracket + 2..].find(')') {
                        let label = &s[open_bracket + 1..close_bracket];
                        for ch in label.chars() {
                            units += if ch.is_ascii() { 1.0 } else { 1.9 };
                        }
                        if is_img {
                            // Blocked external image pill adds a compact badge overhead
                            units += 12.0;
                        }
                        i = close_bracket + 2 + rel_paren + 1;
                        continue;
                    }
                }
            }
        }
        // Skip paired emphasis / inline code delimiters
        if bytes[i] == b'`' || bytes[i] == b'*' || bytes[i] == b'~' {
            i += 1;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or(' ');
        units += if ch.is_ascii() { 1.0 } else { 1.9 };
        i += ch.len_utf8();
    }
    units
}

fn estimate_wrapped_lines(
    text: &str,
    col_w: f32,
    char_px: f32,
    reading_markdown: bool,
) -> (f32, f32) {
    let approx_units_per_line = (col_w / char_px).max(24.0);
    let mut wrapped_lines = 0.0f32;
    let mut extra_px = 0.0f32;
    let mut in_fence = false;
    let mut in_mermaid_fence = false;
    let mut seen_non_empty = false;
    let mut prev_was_list = false;

    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim();
        if reading_markdown {
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                if !in_fence {
                    in_fence = true;
                    let info = trimmed.trim_start_matches(['`', '~']).trim();
                    if info.eq_ignore_ascii_case("mermaid") {
                        in_mermaid_fence = true;
                        extra_px += 220.0;
                    } else {
                        in_mermaid_fence = false;
                        extra_px += 28.0;
                    }
                } else {
                    in_fence = false;
                    in_mermaid_fence = false;
                }
                wrapped_lines += 0.6;
                seen_non_empty = true;
                prev_was_list = false;
                continue;
            }
            if in_mermaid_fence {
                continue;
            }
            if trimmed.is_empty() {
                // Markdown collapses empty lines into paragraph spacing (~0.45 line).
                wrapped_lines += 0.45;
                prev_was_list = false;
                continue;
            }
            let (indent_px, is_list) = if !in_fence {
                let is_hr = trimmed.len() >= 3
                    && (trimmed.bytes().all(|b| b == b'-' || b == b' ')
                        && trimmed.bytes().filter(|&b| b == b'-').count() >= 3
                        || trimmed.bytes().all(|b| b == b'*' || b == b' ')
                            && trimmed.bytes().filter(|&b| b == b'*').count() >= 3
                        || trimmed.bytes().all(|b| b == b'_' || b == b' ')
                            && trimmed.bytes().filter(|&b| b == b'_').count() >= 3);
                if is_hr {
                    // Horizontal rule adds top + bottom rule_space (~2 lines).
                    wrapped_lines += 2.0;
                    seen_non_empty = true;
                    prev_was_list = false;
                    continue;
                }
                let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
                if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
                    // TextView adds top section_gap on non-first headings plus font-height delta & bottom gap.
                    extra_px += if seen_non_empty {
                        match hashes {
                            1 => 34.0,
                            2 => 30.0,
                            _ => 22.0,
                        }
                    } else {
                        match hashes {
                            1 => 16.0,
                            2 => 10.0,
                            _ => 6.0,
                        }
                    };
                }
                markdown_line_indent_and_list_marker(raw_line)
            } else {
                (0.0, false)
            };
            if is_list && prev_was_list {
                extra_px += 3.5;
            }
            let effective_col_w = (col_w - indent_px).max(160.0);
            let effective_units_per_line = (effective_col_w * 0.94 / char_px).max(20.0);
            let visual_units = if in_fence {
                raw_line
                    .chars()
                    .map(|ch| if ch.is_ascii() { 1.0 } else { 1.9 })
                    .sum()
            } else {
                markdown_reading_visual_units(raw_line)
            };
            wrapped_lines += (visual_units / effective_units_per_line).ceil().max(1.0);
            seen_non_empty = true;
            prev_was_list = is_list;
        } else {
            let visual_units: f32 = raw_line
                .chars()
                .map(|ch| if ch.is_ascii() { 1.0 } else { 1.9 })
                .sum();
            wrapped_lines += (visual_units / approx_units_per_line).ceil().max(1.0);
        }
    }

    (wrapped_lines.clamp(1.0, 2_000.0), extra_px)
}

fn estimate_daemon_block_height(
    entry: &BlockSyncEntry,
    mode: BlockViewMode,
    pane_w: f32,
    is_sealed_locked: bool,
    is_focused: bool,
    show_header_bar: bool,
    has_plugin_out: bool,
) -> f32 {
    if is_sealed_locked {
        return 68.0;
    }

    let card_w = (pane_w - 48.0).clamp(320.0, 780.0);
    // Card inner padding is 16px each side + 2px border = 34px.
    let content_w = (card_w - 34.0).max(240.0);
    let is_code = is_code_language(&entry.confirmed.lang);
    let lang_lower = entry.confirmed.lang.trim().to_ascii_lowercase();
    let is_markdown = matches!(lang_lower.as_str(), "markdown" | "md");
    let is_empty = entry.draft_text.trim().is_empty();

    let has_status_strip = !show_header_bar
        && (entry.conflict.is_some()
            || entry.unknown_outcome
            || entry.in_flight.is_some()
            || entry.is_dirty()
            || entry.is_locked());
    let chrome_extra: f32 = if entry.conflict.is_some() { 116.0 } else { 0.0 }
        + if has_status_strip { 22.0 } else { 0.0 }
        + if show_header_bar { 32.0 } else { 0.0 }
        + if has_plugin_out { 128.0 } else { 0.0 };

    // Outer card py(4) = 8px, border = 2px, inner body py(8) = 16px -> 26px base vertical chrome.
    if is_empty {
        let base_empty: f32 = 26.0 + 22.4 + chrome_extra;
        return base_empty.clamp(48.0, 60_000.0);
    }

    if lang_lower == "mermaid" && (mode != BlockViewMode::Source || !is_focused) {
        return (26.0_f32 + 220.0 + chrome_extra).clamp(240.0, 60_000.0);
    }

    if is_code {
        // Focused code editor includes ~46px line-number gutter; unfocused code has a 28px lang bar.
        let code_col_w = if is_focused {
            (content_w - 46.0).max(180.0)
        } else {
            content_w
        };
        let (wrapped_lines, _) = estimate_wrapped_lines(&entry.draft_text, code_col_w, 7.5, false);
        let unfocused_lang_bar = if !show_header_bar { 28.0 } else { 0.0 };
        let body_h = 28.0 + unfocused_lang_bar + wrapped_lines * 19.0 + chrome_extra;
        return body_h.clamp(56.0, 60_000.0);
    }

    // Prose / Markdown at 14px (rem_size=14px), line_height 1.6 -> 22.4px per line.
    let line_h = 22.4f32;
    let body_content_h = match mode {
        BlockViewMode::Split => {
            let split_col_w = ((card_w - 1.0) * 0.5 - 32.0).max(160.0);
            let (src_lines, _) = estimate_wrapped_lines(&entry.draft_text, split_col_w, 7.4, false);
            let (prv_lines, prv_head) =
                estimate_wrapped_lines(&entry.draft_text, split_col_w, 7.4, is_markdown);
            (src_lines * line_h).max(prv_lines * line_h + prv_head)
        }
        BlockViewMode::Preview => {
            let (lines, head) =
                estimate_wrapped_lines(&entry.draft_text, content_w, 7.4, is_markdown);
            lines * line_h + head
        }
        BlockViewMode::Source => {
            // Unfocused Markdown renders as reading view; focused Source renders raw editor text.
            let reading = !is_focused && is_markdown;
            let (lines, head) =
                estimate_wrapped_lines(&entry.draft_text, content_w, 7.4, reading);
            lines * line_h + if reading { head } else { 0.0 }
        }
    };

    let min_h = if show_header_bar { 82.0 } else { 48.0 };
    (28.0 + body_content_h + chrome_extra).clamp(min_h, 60_000.0)
}

fn highlight_json_tokens(
    code: &str,
    pal: &EditorialPalette,
) -> Vec<(std::ops::Range<usize>, gpui_kit::HighlightStyle)> {
    let bytes = code.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    let key_style = gpui_kit::HighlightStyle {
        color: Some(pal.accent),
        ..Default::default()
    };
    let str_style = gpui_kit::HighlightStyle {
        color: Some(if pal.is_dark {
            gpui_kit::Hsla::from(gpui_kit::rgb(0x7BC49E))
        } else {
            pal.green
        }),
        ..Default::default()
    };
    let num_style = gpui_kit::HighlightStyle {
        color: Some(pal.amber),
        ..Default::default()
    };
    let punct_style = gpui_kit::HighlightStyle {
        color: Some(pal.text_muted),
        ..Default::default()
    };

    while i < len {
        let b = bytes[i];
        if b == b'"' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            let mut j = i;
            while j < len && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let is_key = j < len && bytes[j] == b':';
            out.push((start..i, if is_key { key_style } else { str_style }));
        } else if b.is_ascii_digit() || (b == b'-' && i + 1 < len && bytes[i + 1].is_ascii_digit()) {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'.' | b'+' | b'-'))
            {
                i += 1;
            }
            out.push((start..i, num_style));
        } else if code[i..].starts_with("true") {
            out.push((i..i + 4, num_style));
            i += 4;
        } else if code[i..].starts_with("false") {
            out.push((i..i + 5, num_style));
            i += 5;
        } else if code[i..].starts_with("null") {
            out.push((i..i + 4, num_style));
            i += 4;
        } else if matches!(b, b'{' | b'}' | b'[' | b']' | b':' | b',') {
            out.push((i..i + 1, punct_style));
            i += 1;
        } else {
            let ch_len = code[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
    }
    out
}

fn leak_or_static_lang(lang: &str) -> &'static str {
    match lang {
        "rust" => "rust",
        "javascript" | "js" => "javascript",
        "typescript" | "ts" => "typescript",
        "python" | "py" => "python",
        "sql" => "sql",
        "bash" | "sh" => "bash",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "json" => "json",
        "text" | "txt" => "text",
        "html" => "html",
        "css" => "css",
        "go" => "go",
        "mermaid" => "mermaid",
        "calc" => "calc",
        _ => "markdown",
    }
}

fn excerpt(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in text.chars().enumerate() {
        if i >= max_chars {
            out.push_str(" ...");
            break;
        }
        out.push(ch);
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
enum PastedImagePayload {
    RasterBytes {
        mime: &'static str,
        filename: &'static str,
        bytes: Vec<u8>,
    },
    RasterFiles(Vec<PathBuf>),
    SystemClipboardImage,
    SvgBlocked,
}

fn current_macos_pasteboard_probe() -> crate::piclist::PasteboardImageProbe {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        crate::macos_shell::probe_pasteboard_image_kind()
    }
    #[cfg(any(not(target_os = "macos"), test))]
    {
        crate::piclist::PasteboardImageProbe::None
    }
}

fn path_ext_lower(path: &std::path::Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
}

fn is_raster_image_path(path: &std::path::Path) -> bool {
    matches!(
        path_ext_lower(path).as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    )
}

fn is_svg_image_path(path: &std::path::Path) -> bool {
    matches!(path_ext_lower(path).as_deref(), Some("svg" | "svgz"))
}

fn classify_paths_for_piclist(paths: &[PathBuf]) -> Option<PastedImagePayload> {
    if paths.is_empty() {
        return None;
    }
    let mut raster_paths = Vec::new();
    let mut saw_svg = false;
    let mut saw_non_image = false;
    for path in paths {
        if is_raster_image_path(path) {
            raster_paths.push(path.clone());
        } else if is_svg_image_path(path) {
            saw_svg = true;
        } else {
            saw_non_image = true;
        }
    }
    if saw_non_image {
        return None;
    }
    if !raster_paths.is_empty() {
        Some(PastedImagePayload::RasterFiles(raster_paths))
    } else if saw_svg {
        Some(PastedImagePayload::SvgBlocked)
    } else {
        None
    }
}

fn looks_like_image_paste_companion_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.contains('\n') || trimmed.contains('\r') || trimmed.len() > 512 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if !trimmed.contains(char::is_whitespace)
        && (lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("file://"))
    {
        return true;
    }
    if lower.starts_with("<img ") || lower.starts_with("<img\t") {
        return true;
    }
    [
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".tif", ".tiff", ".heic", ".avif",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn classify_clipboard_for_piclist(
    clip: Option<&ClipboardItem>,
    macos_probe: crate::piclist::PasteboardImageProbe,
) -> Option<PastedImagePayload> {
    if let Some(clip) = clip {
        for entry in clip.entries() {
            if let ClipboardEntry::ExternalPaths(ep) = entry {
                if let Some(payload) = classify_paths_for_piclist(&ep.0) {
                    return Some(payload);
                }
            }
        }
        for entry in clip.entries() {
            if let ClipboardEntry::Image(img) = entry {
                return Some(match img.format {
                    ImageFormat::Svg => PastedImagePayload::SvgBlocked,
                    ImageFormat::Png => PastedImagePayload::RasterBytes {
                        mime: "image/png",
                        filename: "clipboard.png",
                        bytes: img.bytes.clone(),
                    },
                    ImageFormat::Jpeg => PastedImagePayload::RasterBytes {
                        mime: "image/jpeg",
                        filename: "clipboard.jpg",
                        bytes: img.bytes.clone(),
                    },
                    ImageFormat::Webp => PastedImagePayload::RasterBytes {
                        mime: "image/webp",
                        filename: "clipboard.webp",
                        bytes: img.bytes.clone(),
                    },
                    ImageFormat::Gif => PastedImagePayload::RasterBytes {
                        mime: "image/gif",
                        filename: "clipboard.gif",
                        bytes: img.bytes.clone(),
                    },
                    ImageFormat::Tiff | ImageFormat::Bmp | ImageFormat::Ico | ImageFormat::Pnm => {
                        PastedImagePayload::SystemClipboardImage
                    }
                });
            }
        }
    }

    let plain_text = clip.and_then(|c| c.text()).unwrap_or_default();
    match macos_probe {
        crate::piclist::PasteboardImageProbe::RasterExplicit
        | crate::piclist::PasteboardImageProbe::TiffOnly => {
            looks_like_image_paste_companion_text(&plain_text)
                .then_some(PastedImagePayload::SystemClipboardImage)
        }
        crate::piclist::PasteboardImageProbe::SvgOnly => {
            plain_text.trim().is_empty().then_some(PastedImagePayload::SvgBlocked)
        }
        crate::piclist::PasteboardImageProbe::None => None,
    }
}

/// Outcome returned when submitting a standalone floating Quick Capture window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickCaptureFloatingOutcome {
    CapturedToDefaultBuffer,
    JumpToHit { buffer_id: String, block_id: String },
}

/// Standalone, borderless Spotlight-style floating Quick Capture bar rendered inside its own
/// transparent `WindowKind::PopUp` (`NSPanel` on macOS) so it never pulls up the main workbench.
pub struct QuickCaptureFloatingView {
    workbench: Entity<DaemonWorkbenchView>,
    input: Entity<InputState>,
    focus_handle: FocusHandle,
    summoned_while_main_hidden: bool,
    on_finish: Rc<dyn Fn(Option<(String, String)>, bool, &mut Window, &mut App)>,
    finished: bool,
    seen_active: Rc<std::cell::Cell<bool>>,
    _subs: Vec<Subscription>,
}

impl QuickCaptureFloatingView {
    pub fn new(
        workbench: Entity<DaemonWorkbenchView>,
        summoned_while_main_hidden: bool,
        on_finish: Rc<dyn Fn(Option<(String, String)>, bool, &mut Window, &mut App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let locale = workbench.read(cx).prefs().locale;
        let placeholder = t(locale).quick_capture_placeholder;
        let input = cx.new(|cx| {
            let st = InputState::new(window, cx).placeholder(placeholder);
            st.focus(window, cx);
            st
        });
        let focus_handle = cx.focus_handle();

        workbench.update(cx, |wb, cx| {
            wb.reset_quick_capture_state(cx);
        });

        let mut subs = Vec::new();
        subs.push(cx.observe(&workbench, |_, _, cx| {
            cx.notify();
        }));

        subs.push(cx.subscribe_in(
            &input,
            window,
            |this, inp, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let q = inp.read(cx).value().to_string();
                    this.workbench.update(cx, |wb, cx| {
                        wb.set_quick_capture_query(q, cx);
                    });
                    cx.notify();
                }
                InputEvent::PressEnter {
                    secondary, shift, ..
                } => {
                    let force = *secondary || *shift;
                    this.submit(force, window, cx);
                }
                _ => {}
            },
        ));

        let seen_active = Rc::new(std::cell::Cell::new(window.is_window_active()));
        let seen_for_obs = seen_active.clone();
        subs.push(cx.observe_window_activation(window, move |this, window, cx| {
            if window.is_window_active() {
                seen_for_obs.set(true);
            } else if seen_for_obs.get() && !this.finished {
                this.dismiss(true, window, cx);
            }
        }));

        Self {
            workbench,
            input,
            focus_handle,
            summoned_while_main_hidden,
            on_finish,
            finished: false,
            seen_active,
            _subs: subs,
        }
    }

    pub fn prepare_for_open(
        &mut self,
        summoned_while_main_hidden: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finished = false;
        self.summoned_while_main_hidden = summoned_while_main_hidden;
        self.seen_active.set(window.is_window_active());
        self.workbench.update(cx, |wb, cx| {
            wb.reset_quick_capture_state(cx);
        });
        self.input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });
        cx.notify();
    }

    pub fn mark_hidden_from_shell(&mut self, cx: &mut Context<Self>) {
        self.finished = true;
        self.seen_active.set(false);
        self.workbench.update(cx, |wb, cx| {
            wb.reset_quick_capture_state(cx);
        });
        cx.notify();
    }

    fn dismiss(&mut self, is_focus_loss: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.workbench.update(cx, |wb, cx| {
            wb.reset_quick_capture_state(cx);
        });
        let cb = self.on_finish.clone();
        window.defer(cx, move |w, app| {
            cb(None, is_focus_loss, w, app);
        });
    }

    fn submit(&mut self, force_append: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        let switch_and_focus = !self.summoned_while_main_hidden;
        let outcome = self.workbench.update(cx, |wb, cx| {
            wb.execute_quick_capture_from_floating(force_append, switch_and_focus, cx)
        });
        let Some(outcome) = outcome else {
            return;
        };
        self.finished = true;
        let jump = match outcome {
            QuickCaptureFloatingOutcome::CapturedToDefaultBuffer => None,
            QuickCaptureFloatingOutcome::JumpToHit {
                buffer_id,
                block_id,
            } => Some((buffer_id, block_id)),
        };
        let cb = self.on_finish.clone();
        window.defer(cx, move |w, app| {
            cb(jump, false, w, app);
        });
    }
}

impl Render for QuickCaptureFloatingView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (qc_state, locale, default_buffer) = {
            let wb = self.workbench.read(cx);
            (
                wb.quick_capture_state().clone(),
                wb.prefs().locale,
                wb.prefs().effective_default_buffer(),
            )
        };
        let e_hit = cx.entity().clone();
        let e_cap = cx.entity().clone();
        let e_cls = cx.entity().clone();

        div()
            .id("qc-floating-shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let ks = &ev.keystroke;
                let key = ks.key.as_str();
                let m = &ks.modifiers;
                if key == "escape" {
                    cx.stop_propagation();
                    this.dismiss(false, window, cx);
                } else if key == "up" && !m.platform && !m.control && !m.alt {
                    cx.stop_propagation();
                    this.workbench.update(cx, |wb, cx| {
                        wb.move_quick_capture_selection(-1, cx);
                    });
                    cx.notify();
                } else if key == "down" && !m.platform && !m.control && !m.alt {
                    cx.stop_propagation();
                    this.workbench.update(cx, |wb, cx| {
                        wb.move_quick_capture_selection(1, cx);
                    });
                    cx.notify();
                } else if (key == "enter" || key == "return")
                    && (m.platform || m.control || m.shift)
                {
                    cx.stop_propagation();
                    this.submit(true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DismissTopOverlay, window, cx| {
                this.dismiss(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleQuickCapture, window, cx| {
                this.dismiss(false, window, cx);
            }))
            .child(render_quick_capture_floating_card(
                &qc_state,
                locale,
                QuickCaptureActions {
                    input: Some(self.input.clone()),
                    default_buffer,
                    on_select_hit: Some(Rc::new(move |buf_id, blk_id, win, cx| {
                        e_hit.update(cx, |this, cx| {
                            if this.finished {
                                return;
                            }
                            this.finished = true;
                            this.workbench.update(cx, |wb, cx| {
                                wb.reset_quick_capture_state(cx);
                            });
                            let cb = this.on_finish.clone();
                            let target = Some((buf_id, blk_id));
                            win.defer(cx, move |w, app| {
                                cb(target, false, w, app);
                            });
                        });
                    })),
                    on_capture_new: Some(Rc::new(move |win, cx| {
                        e_cap.update(cx, |this, cx| {
                            this.submit(true, win, cx);
                        });
                    })),
                    on_close: Some(Rc::new(move |win, cx| {
                        e_cls.update(cx, |this, cx| {
                            this.dismiss(false, win, cx);
                        });
                    })),
                },
                cx,
            ))
    }
}

/// Compact non-activating floating HUD view confirming background global quick-excerpt results.
pub struct QuickExcerptHudView {
    tone: crate::platform_shell::HudTone,
    message: String,
}

impl QuickExcerptHudView {
    pub fn new(tone: crate::platform_shell::HudTone, message: String) -> Self {
        Self { tone, message }
    }

    pub fn set_feedback(
        &mut self,
        tone: crate::platform_shell::HudTone,
        msg: String,
        cx: &mut Context<Self>,
    ) {
        self.tone = tone;
        self.message = msg;
        cx.notify();
    }

    pub fn tone(&self) -> crate::platform_shell::HudTone {
        self.tone
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Render for QuickExcerptHudView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render_floating_hud_pill(self.tone, &self.message, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(lang: &str, text: &str) -> BlockSyncEntry {
        let dto = BlockDto {
            id: "blk-test".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Inbox".to_string()),
            position: "a0".to_string(),
            lang: lang.to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-1".to_string()],
            display_op_id: Some("op-1".to_string()),
            has_conflict: false,
            content: Some(text.to_string()),
            versions: vec![],
            updated_at_ms: 0,
        };
        BlockSyncEntry::from_dto(dto)
    }

    #[test]
    fn wrap_fenced_code_uses_longer_fence_when_code_contains_backticks() {
        let simple = wrap_fenced_code("rust", "let x = 1;");
        assert!(simple.starts_with("```rust\n"));
        assert!(simple.ends_with("\n```"));

        let trailing_nl = wrap_fenced_code("rust", "let x = 1;\n");
        assert_eq!(trailing_nl, "```rust\nlet x = 1;\n```");

        let dirty_lang = wrap_fenced_code("ru`st\n", "let x = 1;");
        assert_eq!(dirty_lang, "```rust\nlet x = 1;\n```");

        let nested = wrap_fenced_code("markdown", "```json\n{}\n```");
        assert!(nested.starts_with("````markdown\n"));
        assert!(nested.ends_with("\n````"));

        let four = wrap_fenced_code("md", "````\nhi\n````");
        assert!(four.starts_with("`````md\n"));
        assert!(four.ends_with("\n`````"));
    }

    #[test]
    fn supports_rich_view_mode_excludes_code_languages() {
        assert!(supports_rich_view_mode("markdown"));
        assert!(supports_rich_view_mode("md"));
        assert!(supports_rich_view_mode("mermaid"));
        assert!(supports_rich_view_mode("html"));
        assert!(!supports_rich_view_mode("rust"));
        assert!(!supports_rich_view_mode("json"));
        assert!(!supports_rich_view_mode("python"));
        assert!(!supports_rich_view_mode("text"));
    }

    #[test]
    fn block_editor_placeholder_respects_locale() {
        assert_eq!(block_editor_placeholder(Locale::ZhCn), "点击开始记录...");
        assert_eq!(block_editor_placeholder(Locale::En), "Click to write...");
    }

    #[test]
    fn markdown_reading_visual_units_strips_hidden_urls_and_syntax() {
        let plain = markdown_reading_visual_units("Docs");
        let with_url = markdown_reading_visual_units(
            "[Docs](https://example.com/very/long/path/that/should/not/inflate/height?a=1&b=2)",
        );
        assert!((plain - with_url).abs() < 0.01);

        let heading_plain = markdown_reading_visual_units("Hello");
        let heading_md = markdown_reading_visual_units("### **Hello**");
        assert!((heading_plain - heading_md).abs() < 0.01);
    }

    #[test]
    fn estimate_daemon_block_height_eliminates_dead_whitespace_and_heading_inflation_in_source() {
        let empty = make_entry("markdown", "");
        let empty_unfocused =
            estimate_daemon_block_height(&empty, BlockViewMode::Source, 900.0, false, false, false, false);
        assert!(
            (48.0..=56.0).contains(&empty_unfocused),
            "empty unfocused block height should stay compact (48..=56), got {empty_unfocused}"
        );

        let url_md = make_entry(
            "markdown",
            "- [Design Doc](https://example.com/extremely/long/url/segment/one/two/three/four/five/six/seven/eight)",
        );
        let reading_h =
            estimate_daemon_block_height(&url_md, BlockViewMode::Source, 900.0, false, false, false, false);
        assert!(
            reading_h < 80.0,
            "single-line Markdown link in reading mode must not wrap from hidden URL, got {reading_h}"
        );

        let headings = make_entry("markdown", "# H1\n## H2\n### H3\n#### H4\n##### H5");
        let focused_source_h =
            estimate_daemon_block_height(&headings, BlockViewMode::Source, 900.0, false, true, true, false);
        let reading_headings_h =
            estimate_daemon_block_height(&headings, BlockViewMode::Source, 900.0, false, false, false, false);
        // Focused Source has +32px header bar, but must NOT add reading heading_extra on top of uniform lines.
        let expected_focused_body = 28.0 + 5.0 * 22.4 + 32.0;
        assert!(
            (focused_source_h - expected_focused_body).abs() < 1.0,
            "focused Source should not add heading_count*14 inflation: got {focused_source_h}, expected ~{expected_focused_body}"
        );
        // Reading mode accounts for TextView section gaps between stacked headings so bottom headings are not clipped.
        assert!(
            reading_headings_h >= 240.0,
            "stacked headings in reading mode need section-gap headroom, got {reading_headings_h}"
        );
    }

    struct PrefsBackupGuard {
        path: Option<PathBuf>,
        original: Option<Vec<u8>>,
    }

    impl PrefsBackupGuard {
        fn capture() -> Self {
            let path = crate::prefs::desktop_prefs_path();
            let original = path.as_ref().and_then(|p| std::fs::read(p).ok());
            Self { path, original }
        }
    }

    impl Drop for PrefsBackupGuard {
        fn drop(&mut self) {
            if let Some(ref p) = self.path {
                match &self.original {
                    Some(bytes) => {
                        let _ = std::fs::write(p, bytes);
                    }
                    None => {
                        let _ = std::fs::remove_file(p);
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn daemon_workbench_ui_fixes_render_focus_menu_cycle_scroll_and_locale(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;

        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let dir = std::env::temp_dir().join(format!(
            "mn-ui-fixes-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new(dir.clone(), window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let _ = root_handle;
        let view = view_slot.borrow().clone().expect("view created");

        // Populate a realistic 2-buffer workspace with empty, markdown+tasks, JSON with ```, plain text, and locked vault block.
        vcx.update(|window, cx| {
            window.resize(size(px(1080.0), px(720.0)));
            view.update(cx, |this, cx| {
                this.connected_port = Some(19876);
                let conn_gen = this.sync.generation();
                let _ = this.sync.on_ws_frame(
                    conn_gen,
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![
                            crate::protocol::BufferDto {
                                id: "buf-1".to_string(),
                                name: "Inbox With A Fairly Long Notebook Name For Narrow Window Check".to_string(),
                                position: "a0".to_string(),
                                block_count: Some(5),
                                updated_at_ms: 1,
                            },
                            crate::protocol::BufferDto {
                                id: "buf-2".to_string(),
                                name: "Scratch".to_string(),
                                position: "a1".to_string(),
                                block_count: Some(0),
                                updated_at_ms: 2,
                            },
                        ],
                        deleted_ids: vec![],
                    },
                );
                let (cg, seq) = this.sync.begin_buffer_load("buf-1".to_string());
                let blocks = vec![
                    BlockDto {
                        id: "blk-empty".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("Inbox".to_string()),
                        position: "a0".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".to_string()],
                        display_op_id: Some("op-1".to_string()),
                        has_conflict: false,
                        content: Some(String::new()),
                        versions: vec![],
                        updated_at_ms: 1,
                    },
                    BlockDto {
                        id: "blk-md".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("Inbox".to_string()),
                        position: "a1".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-2".to_string()],
                        display_op_id: Some("op-2".to_string()),
                        has_conflict: false,
                        content: Some("# Heading\n- [ ] Task one\n- [x] Task two\n[Spec](https://example.com/long/url)".to_string()),
                        versions: vec![],
                        updated_at_ms: 2,
                    },
                    BlockDto {
                        id: "blk-json".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("Inbox".to_string()),
                        position: "a2".to_string(),
                        lang: "json".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-3".to_string()],
                        display_op_id: Some("op-3".to_string()),
                        has_conflict: false,
                        content: Some("{\"code\":\"```rust\\nfn main() {}\\n```\",\"ok\":true}".to_string()),
                        versions: vec![],
                        updated_at_ms: 3,
                    },
                    BlockDto {
                        id: "blk-txt".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("Inbox".to_string()),
                        position: "a3".to_string(),
                        lang: "text".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-4".to_string()],
                        display_op_id: Some("op-4".to_string()),
                        has_conflict: false,
                        content: Some("Plain text line for typography parity".to_string()),
                        versions: vec![],
                        updated_at_ms: 4,
                    },
                    BlockDto {
                        id: "blk-locked".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("Inbox".to_string()),
                        position: "a4".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: true,
                        has_unlocked_concurrent_version: false,
                        public_hint: Some("Very long public hint title that must truncate cleanly with ellipsis instead of pushing buttons off screen".to_string()),
                        head_op_ids: vec!["op-5".to_string()],
                        display_op_id: Some("op-5".to_string()),
                        has_conflict: false,
                        content: None,
                        versions: vec![],
                        updated_at_ms: 5,
                    },
                    BlockDto {
                        id: "blk-mermaid".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("Inbox".to_string()),
                        position: "a5".to_string(),
                        lang: "mermaid".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-6".to_string()],
                        display_op_id: Some("op-6".to_string()),
                        has_conflict: false,
                        content: Some("flowchart LR\n  A --> B".to_string()),
                        versions: vec![],
                        updated_at_ms: 6,
                    },
                ];
                let _ = this.sync.apply_buffer_blocks(cg, "buf-1", seq, blocks);
                this.apply_theme_pref(ThemePreference::Light, window, cx);
                cx.notify();
            });
        });
        vcx.run_until_parked();

        // Measure unfocused card & body content bounds under real `rem_size = 14px` before focusing.
        let (unfocused_empty, unfocused_md, unfocused_txt, unfocused_json_hdr, unfocused_mermaid) =
            vcx.update(|window, cx| {
                TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                TEST_BODY_CONTENT_BOUNDS.with(|m| m.borrow_mut().clear());
                window.refresh();
                window.draw(cx).clear(cx);
                assert_eq!(
                    window.rem_size(),
                    px(14.0),
                    "theme font_size=14 must set window rem_size=14px (where px_4 would wrongly be 14px)"
                );
                let grab = |id: &str| {
                    let card = TEST_CARD_BOUNDS
                        .with(|m| m.borrow().get(id).copied())
                        .unwrap_or_else(|| panic!("missing unfocused card bounds for {id}"));
                    let body = TEST_BODY_CONTENT_BOUNDS
                        .with(|m| m.borrow().get(id).copied())
                        .unwrap_or_else(|| panic!("missing unfocused body bounds for {id}"));
                    (card, body)
                };
                let json_card = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-json").copied())
                    .expect("missing unfocused card bounds for blk-json");
                let json_hdr_lbl = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-json:code-hdr").copied())
                    .expect("missing unfocused code header label bounds for blk-json");
                assert!(
                    view.read(cx).mermaid_cache().stats().entry_count >= 1,
                    "unfocused lang=mermaid block must render offline Mermaid diagram instead of being shadowed by is_code"
                );
                (
                    grab("blk-empty"),
                    grab("blk-md"),
                    grab("blk-txt"),
                    (json_card, json_hdr_lbl),
                    grab("blk-mermaid"),
                )
            });

        assert_eq!(
            unfocused_json_hdr.1.left() - unfocused_json_hdr.0.left(),
            px(BLOCK_BODY_PX),
            "unfocused code header label must sit at exact {BLOCK_BODY_PX}px left inset"
        );

        for (label, (card, body)) in [
            ("blk-empty", unfocused_empty),
            ("blk-md", unfocused_md),
            ("blk-txt", unfocused_txt),
            ("blk-mermaid", unfocused_mermaid),
        ] {
            let left_inset = body.left() - card.left();
            let right_inset = card.right() - body.right();
            let top_inset = body.top() - card.top();
            assert_eq!(
                left_inset,
                px(BLOCK_BODY_PX),
                "{label} unfocused left inset from card padding-box must be exact {BLOCK_BODY_PX}px, got {:?}",
                left_inset
            );
            assert_eq!(
                right_inset,
                px(BLOCK_BODY_PX),
                "{label} unfocused right inset from card padding-box must be exact {BLOCK_BODY_PX}px, got {:?}",
                right_inset
            );
            assert_eq!(
                top_inset,
                px(BLOCK_BODY_PY),
                "{label} unfocused top inset from card padding-box must be exact {BLOCK_BODY_PY}px, got {:?}",
                top_inset
            );
        }

        // Verify focusing empty block (`blk-empty`) & plain-text block (`blk-txt`) produce 0.0px horizontal shift & exact right/top inset parity.
        for (block_id, unfocused) in [("blk-empty", unfocused_empty), ("blk-txt", unfocused_txt)] {
            vcx.update(|window, cx| {
                view.update(cx, |this, cx| {
                    assert!(this.focus_block(block_id, window, cx).is_some());
                    cx.notify();
                });
            });
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                view.update(cx, |this, cx| {
                    let lid = this.local_id_for(block_id);
                    let ed_state = this.editor_pool.get(lid).unwrap().read(cx);
                    let caret = ed_state
                        .prepaint_caret_geometry()
                        .unwrap_or_else(|| panic!("focused {block_id} editor prepainted caret geometry"));
                    let card = TEST_CARD_BOUNDS
                        .with(|m| m.borrow().get(block_id).copied())
                        .unwrap_or_else(|| panic!("{block_id} focused card bounds"));
                    assert_eq!(
                        caret.cursor_bounds().left(),
                        unfocused.1.left(),
                        "focusing {block_id} must have 0.0px horizontal text shift"
                    );
                    assert_eq!(
                        caret.cursor_bounds().left() - card.left(),
                        px(BLOCK_BODY_PX),
                        "focused {block_id} caret left inset from card must match {BLOCK_BODY_PX}px"
                    );
                    assert_eq!(
                        card.right() - caret.input_bounds().right(),
                        px(BLOCK_BODY_PX),
                        "focused {block_id} right inset from card must match {BLOCK_BODY_PX}px"
                    );
                    assert_eq!(
                        caret.input_bounds().top() - (card.top() + px(32.0)),
                        px(BLOCK_BODY_PY),
                        "focused {block_id} top inset below 32px header must match {BLOCK_BODY_PY}px"
                    );
                });
            });
        }

        // Focus blk-md, verify prose Editor has 0.0px horizontal shift relative to unfocused Markdown & card bounds.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let ed = this.focus_block("blk-md", window, cx);
                assert!(ed.is_some());
                cx.notify();
            });
        });
        vcx.run_until_parked();

        let (md_trigger_bounds, md_body_center) = vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            view.update(cx, |this, cx| {
                let md_lid = this.local_id_for("blk-md");
                let ed_state = this.editor_pool.get(md_lid).unwrap().read(cx);
                let ed_bounds = ed_state.input_bounds();
                assert!(
                    ed_bounds.size.width > px(300.0),
                    "focused editor width collapsed: {:?}",
                    ed_bounds
                );
                assert!(
                    ed_bounds.size.height > px(40.0),
                    "focused editor height collapsed: {:?}",
                    ed_bounds
                );
                // Prove prose Editor has line_number_width == 0 AND exact 16px left/right + 8px top inset parity:
                // `d-ed-host.pl(10px) + editor_paddings.left(6px) = 16px`,
                // `d-ed-host.pr(6px) + editor_paddings.right(10px) = 16px`,
                // `editor_paddings.top(8px) = 8px`.
                let caret = ed_state
                    .prepaint_caret_geometry()
                    .expect("focused prose editor prepainted caret geometry");
                let caret_offset_x = caret.cursor_bounds().left() - caret.input_bounds().left();
                assert_eq!(
                    caret_offset_x,
                    px(0.0),
                    "prose editor must have zero hidden gutter gap (0px inside padded input_bounds), got {:?}",
                    caret_offset_x
                );
                let md_card = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-md").copied())
                    .expect("blk-md focused card bounds");
                assert_eq!(
                    caret.cursor_bounds().left(),
                    unfocused_md.1.left(),
                    "focusing Markdown block must have 0.0px horizontal text shift (focused caret {:?} vs unfocused {:?})",
                    caret.cursor_bounds().left(),
                    unfocused_md.1.left()
                );
                assert_eq!(
                    caret.cursor_bounds().left() - md_card.left(),
                    px(BLOCK_BODY_PX),
                    "focused Markdown caret left inset from card must match exact {BLOCK_BODY_PX}px"
                );
                assert_eq!(
                    caret.input_bounds().right(),
                    unfocused_md.1.right(),
                    "focusing Markdown block must preserve exact right edge / wrap width"
                );
                assert_eq!(
                    md_card.right() - caret.input_bounds().right(),
                    px(BLOCK_BODY_PX),
                    "focused Markdown right inset from card must match exact {BLOCK_BODY_PX}px"
                );
                assert_eq!(
                    caret.input_bounds().top() - (md_card.top() + px(32.0)),
                    px(BLOCK_BODY_PY),
                    "focused Markdown top inset below 32px header must match exact {BLOCK_BODY_PY}px"
                );

                // Anchor bounds for blk-md `...` trigger must have been captured during prepaint.
                let captured = this
                    .overflow_anchor_bounds
                    .borrow()
                    .get("blk-md")
                    .copied()
                    .expect("blk-md overflow anchor bounds captured");
                assert!(captured.size.width > px(0.0));
                assert!(captured.size.height > px(0.0));
                (captured, ed_bounds.center())
            })
        });

        // Real pointer click on `...` opens the top-level deferred menu on a non-first block
        // (ix > 0) and MUST stay open across multiple consecutive frames (never self-dismissed
        // by VirtualList::measure_item's 0..1 layout probe).
        vcx.simulate_click(md_trigger_bounds.center(), gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        for frame in 0..3 {
            vcx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                assert_eq!(
                    view.read(cx).overflow_menu_block_id.as_deref(),
                    Some("blk-md"),
                    "overflow menu on non-first block must stay open on frame {frame}"
                );
            });
            vcx.run_until_parked();
        }

        // Clicking `...` a second time toggles the menu closed cleanly.
        vcx.simulate_click(md_trigger_bounds.center(), gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            assert_eq!(
                view.read(cx).overflow_menu_block_id,
                None,
                "clicking `...` a second time must toggle overflow menu closed"
            );
        });

        // Scrolling the stream after opening the overflow menu dismisses it.
        vcx.simulate_click(md_trigger_bounds.center(), gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(
                view.read(cx).overflow_menu_block_id.as_deref(),
                Some("blk-md")
            );
            view.update(cx, |this, cx| {
                this.scroll_handle.set_offset(point(px(0.0), px(-24.0)));
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(
                view.read(cx).overflow_menu_block_id,
                None,
                "scrolling the block stream must dismiss open overflow menu"
            );
            view.update(cx, |this, cx| {
                this.scroll_handle.set_offset(point(px(0.0), px(0.0)));
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        // Open `...` again, then click empty canvas margin -> must dismiss menu AND blur focused block.
        vcx.simulate_click(md_trigger_bounds.center(), gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(
                view.read(cx).overflow_menu_block_id.as_deref(),
                Some("blk-md")
            );
        });

        // Switch blk-md to Preview mode, then click empty right margin inside stage-b-stream-canvas to blur.
        vcx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.view_modes
                    .insert("blk-md".to_string(), BlockViewMode::Preview);
                cx.notify();
            });
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            TEST_BODY_CONTENT_BOUNDS.with(|m| m.borrow_mut().remove("blk-md"));
            window.refresh();
            window.draw(cx).clear(cx);
            let preview_md = TEST_BODY_CONTENT_BOUNDS
                .with(|m| m.borrow().get("blk-md").copied())
                .expect("blk-md preview body bounds");
            let preview_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-md").copied())
                .expect("blk-md preview card bounds");
            assert_eq!(
                preview_md.left(),
                unfocused_md.1.left(),
                "Preview mode left edge must align with unfocused & focused prose text"
            );
            assert_eq!(
                preview_md.right(),
                unfocused_md.1.right(),
                "Preview mode right edge must align with unfocused & focused prose text"
            );
            assert_eq!(
                preview_md.top() - (preview_card.top() + px(32.0)),
                px(BLOCK_BODY_PY),
                "Preview mode top inset below 32px header must match {BLOCK_BODY_PY}px"
            );
        });

        // Click empty canvas margin below the cards inside stage-b-stream-canvas -> blurs blk-md and dismisses overflow menu.
        let canvas_empty_pt = vcx.update(|window, _| {
            let vp = window.viewport_size();
            point(vp.width - px(22.0), vp.height - px(60.0))
        });
        vcx.simulate_click(canvas_empty_pt, gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(view.read(cx).overflow_menu_block_id, None);
            assert_eq!(view.read(cx).focused_block_id, None);
        });

        // Real pointer click on the unfocused Preview block card must re-focus it (never trapped!).
        vcx.simulate_click(md_body_center, gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(
                view.read(cx).focused_block_id.as_deref(),
                Some("blk-md"),
                "clicking an unfocused Preview block must re-focus it"
            );
        });

        // Focusing another block auto-dismisses menu, and CycleViewMode must NOT trap code blocks.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.overflow_menu_block_id = Some("blk-md".to_string());
                let ed_json = this.focus_block("blk-json", window, cx);
                assert!(ed_json.is_some());
                assert_eq!(this.overflow_menu_block_id, None);
                assert_eq!(this.focused_block_id.as_deref(), Some("blk-json"));

                window.dispatch_action(Box::new(CycleViewMode), cx);
            });
        });
        vcx.run_until_parked();

        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            view.update(cx, |this, cx| {
                assert_eq!(this.view_modes.get("blk-json"), None);
                let json_lid = this.local_id_for("blk-json");
                let json_caret = this
                    .editor_pool
                    .get(json_lid)
                    .unwrap()
                    .read(cx)
                    .prepaint_caret_geometry()
                    .expect("focused code editor prepainted caret geometry");
                let json_card = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-json").copied())
                    .expect("blk-json focused card bounds");
                assert_eq!(
                    json_card.right() - json_caret.input_bounds().right(),
                    px(BLOCK_BODY_PX),
                    "focused code block right inset from card must match {BLOCK_BODY_PX}px"
                );
                assert_eq!(
                    json_caret.input_bounds().top() - (json_card.top() + px(32.0)),
                    px(BLOCK_BODY_PY),
                    "focused code block top inset below 32px header must match {BLOCK_BODY_PY}px"
                );

                // Even if view_modes ever held Preview for a block whose lang changes to json via BlockUpdated,
                // effective_view_mode clamps to Source and BlockUpdated evicts stale Preview mode.
                this.view_modes
                    .insert("blk-md".to_string(), BlockViewMode::Preview);
                let mut updated_dto = this.sync.block("blk-md").unwrap().confirmed.clone();
                updated_dto.lang = "json".to_string();
                this.handle_bg_event(BgEvent::BlockUpdated { dto: updated_dto }, window, cx);
                assert_eq!(this.view_modes.get("blk-md"), None);
                assert_eq!(
                    this.effective_view_mode(this.sync.block("blk-md").unwrap()),
                    BlockViewMode::Source
                );

                // Restore blk-md to markdown, mount its refreshed Editor into the dispatch tree,
                // then verify OpenLanguagePicker action dismisses open overflow menu.
                let mut restored_dto = this.sync.block("blk-md").unwrap().confirmed.clone();
                restored_dto.lang = "markdown".to_string();
                this.handle_bg_event(BgEvent::BlockUpdated { dto: restored_dto }, window, cx);
                let _ = this.focus_block("blk-md", window, cx);
                this.overflow_menu_block_id = Some("blk-md".to_string());
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            window.dispatch_action(Box::new(OpenLanguagePicker), cx);
        });
        vcx.run_until_parked();

        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                assert_eq!(
                    this.overflow_menu_block_id, None,
                    "OpenLanguagePicker action must dismiss open overflow menu"
                );
                assert_eq!(
                    this.active_modal,
                    ActiveModal::LanguagePicker {
                        block_id: "blk-md".to_string()
                    }
                );
                this.active_modal = ActiveModal::None;

                this.view_modes
                    .insert("blk-md".to_string(), BlockViewMode::Split);
                cx.notify();
            });
            TEST_CARD_BOUNDS.with(|m| m.borrow_mut().remove("blk-md:split-div"));
            TEST_BODY_CONTENT_BOUNDS.with(|m| m.borrow_mut().remove("blk-md"));
            window.refresh();
            window.draw(cx).clear(cx);
            view.update(cx, |this, cx| {
                // Verify Split view left (Editor) & right (Preview) panes both enforce exact 16px/8px insets.
                let split_card = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-md").copied())
                    .expect("blk-md split card bounds");
                let split_div = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-md:split-div").copied())
                    .expect("blk-md split divider bounds");
                let split_preview = TEST_BODY_CONTENT_BOUNDS
                    .with(|m| m.borrow().get("blk-md").copied())
                    .expect("blk-md split preview pane bounds");
                let md_lid = this.local_id_for("blk-md");
                let split_caret = this
                    .editor_pool
                    .get(md_lid)
                    .unwrap()
                    .read(cx)
                    .prepaint_caret_geometry()
                    .expect("focused Split left editor prepainted caret geometry");
                assert_eq!(
                    split_caret.cursor_bounds().left() - split_card.left(),
                    px(BLOCK_BODY_PX),
                    "Split left editor pane must have exact {BLOCK_BODY_PX}px left inset"
                );
                assert_eq!(
                    split_div.left() - split_caret.input_bounds().right(),
                    px(BLOCK_BODY_PX),
                    "Split left editor pane must have exact {BLOCK_BODY_PX}px right inset before divider"
                );
                assert_eq!(
                    split_caret.input_bounds().top() - (split_card.top() + px(32.0)),
                    px(BLOCK_BODY_PY),
                    "Split left editor pane must have exact {BLOCK_BODY_PY}px top inset"
                );
                assert_eq!(
                    split_preview.left() - split_div.right(),
                    px(BLOCK_BODY_PX),
                    "Split right preview pane must have exact {BLOCK_BODY_PX}px left inset after divider"
                );
                assert_eq!(
                    split_card.right() - split_preview.right(),
                    px(BLOCK_BODY_PX),
                    "Split right preview pane must have exact {BLOCK_BODY_PX}px right inset"
                );
                assert_eq!(
                    split_preview.top() - (split_card.top() + px(32.0)),
                    px(BLOCK_BODY_PY),
                    "Split right preview pane must have exact {BLOCK_BODY_PY}px top inset"
                );

                this.apply_theme_pref(ThemePreference::Dark, window, cx);

                // Locale switch updates warm pooled editors' placeholders too.
                this.apply_locale_pref(Locale::En, window, cx);
                let md_lid = this.local_id_for("blk-md");
                let ph_en = this
                    .editor_pool
                    .get(md_lid)
                    .unwrap()
                    .read(cx)
                    .presentation()
                    .placeholder()
                    .to_string();
                assert_eq!(ph_en, "Click to write...");

                this.apply_locale_pref(Locale::ZhCn, window, cx);
                let ph_zh = this
                    .editor_pool
                    .get(md_lid)
                    .unwrap()
                    .read(cx)
                    .presentation()
                    .placeholder()
                    .to_string();
                assert_eq!(ph_zh, "点击开始记录...");

                // Open sidebar notebook menu & render it, plus narrow window check (640px).
                this.sidebar_menu_buffer_id = Some("buf-1".to_string());
                cx.notify();
            });
            window.resize(size(px(640.0), px(520.0)));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                // Canvas blur clears focused block and open menus.
                this.blur_focused_block(window, cx);
                assert_eq!(this.focused_block_id, None);
                assert_eq!(this.overflow_menu_block_id, None);
                assert_eq!(this.sidebar_menu_buffer_id, None);

                // Buffer switch resets scroll offset to top.
                this.scroll_handle.set_offset(point(px(0.0), px(-180.0)));
                this.switch_buffer("buf-2".to_string(), cx);
                assert_eq!(this.scroll_handle.offset().y, px(0.0));
                assert_eq!(
                    this.pending_scroll_reset_buffer_id.as_deref(),
                    Some("buf-2")
                );
            });
        });
        vcx.run_until_parked();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    fn text_view_markdown_and_code_glyphs_align_to_exact_block_body_insets_under_14px_rem(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::base::text::{CaretAffinity, TextView, TextViewState, TextViewStyle};
        use gpui_kit::component::Root;
        use gpui_kit::{AppContext, Entity, IntoElement, ParentElement, Render, Styled, Window, div, px, relative, size};

        struct ProbeView {
            para: Entity<TextViewState>,
            heading: Entity<TextViewState>,
            unfocused_code: Entity<TextViewState>,
            preview_code: Entity<TextViewState>,
            boxes: std::rc::Rc<std::cell::RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
        }

        impl Render for ProbeView {
            fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let pal = EditorialPalette::from_cx(cx);
                let record = |key: &'static str, boxes: std::rc::Rc<std::cell::RefCell<HashMap<&'static str, Bounds<Pixels>>>>| {
                    canvas(
                        move |bounds, _, _| {
                            boxes.borrow_mut().insert(key, bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0()
                };

                let unfocused_code_style = gpui_kit::StyleRefinement::default()
                    .border_0()
                    .rounded_none()
                    .py(px(BLOCK_BODY_PY))
                    .px(px(BLOCK_BODY_PX))
                    .text_size(cx.theme().mono_font_size)
                    .line_height(relative(1.5));
                let unfocused_tv_style = TextViewStyle::default()
                    .with_foreground(pal.text)
                    .with_muted_foreground(pal.text_muted)
                    .with_code_background(pal.bg_inset)
                    .with_border(gpui_kit::transparent_black())
                    .with_dark(pal.is_dark)
                    .with_code_block(unfocused_code_style);

                let preview_code_style = gpui_kit::StyleRefinement::default()
                    .border_0()
                    .rounded_none()
                    .p(px(0.0))
                    .text_size(cx.theme().mono_font_size)
                    .line_height(relative(1.5));
                let preview_tv_style = TextViewStyle::default()
                    .with_foreground(pal.text)
                    .with_muted_foreground(pal.text_muted)
                    .with_code_background(gpui_kit::transparent_black())
                    .with_border(gpui_kit::transparent_black())
                    .with_dark(pal.is_dark)
                    .with_code_block(preview_code_style);

                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .relative()
                            .w(px(500.0))
                            .px(px(BLOCK_BODY_PX))
                            .py(px(BLOCK_BODY_PY))
                            .text_base()
                            .line_height(relative(1.6))
                            .child(record("para", self.boxes.clone()))
                            .child(TextView::new(&self.para).selectable(false)),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(500.0))
                            .px(px(BLOCK_BODY_PX))
                            .py(px(BLOCK_BODY_PY))
                            .text_base()
                            .line_height(relative(1.6))
                            .child(record("heading", self.boxes.clone()))
                            .child(TextView::new(&self.heading).selectable(false)),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(500.0))
                            .child(record("unfocused_code", self.boxes.clone()))
                            .child(
                                TextView::new(&self.unfocused_code)
                                    .style(unfocused_tv_style)
                                    .selectable(false)
                                    .code_block_actions(|_, _, _| div().into_any_element()),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(500.0))
                            .px(px(BLOCK_BODY_PX))
                            .py(px(BLOCK_BODY_PY))
                            .child(record("preview_code", self.boxes.clone()))
                            .child(
                                TextView::new(&self.preview_code)
                                    .style(preview_tv_style)
                                    .selectable(false)
                                    .code_block_actions(|_, _, _| div().into_any_element()),
                            ),
                    )
            }
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let boxes = std::rc::Rc::new(std::cell::RefCell::new(HashMap::new()));
        let mut probe_view: Option<Entity<ProbeView>> = None;
        let (_root, vcx) = cx.add_window_view(|window, cx| {
            let para = cx.new(|cx| TextViewState::markdown("Plain paragraph line", cx).hit_testable(true));
            let heading = cx.new(|cx| TextViewState::markdown("# Heading\nBody", cx).hit_testable(true));
            let fenced = wrap_fenced_code("json", "{\"ok\":true}");
            let unfocused_code = cx.new(|cx| TextViewState::markdown(&fenced, cx).hit_testable(true));
            let preview_code = cx.new(|cx| TextViewState::markdown(&fenced, cx).hit_testable(true));
            let pv = cx.new(|_| ProbeView {
                para,
                heading,
                unfocused_code,
                preview_code,
                boxes: boxes.clone(),
            });
            probe_view = Some(pv.clone());
            Root::new(pv, window, cx)
        });
        let pv = probe_view.unwrap();
        vcx.run_until_parked();

        vcx.update(|window, cx| {
            window.resize(size(px(800.0), px(600.0)));
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(window.rem_size(), px(14.0));

            let view = pv.read(cx);
            let measured = boxes.borrow();

            let check_glyph = |key: &str, state: &Entity<TextViewState>, offset: usize| {
                let container = *measured.get(key).unwrap_or_else(|| panic!("missing box for {key}"));
                let glyph = state
                    .read(cx)
                    .bounds_for_source_offset(offset, CaretAffinity::Downstream)
                    .unwrap_or_else(|| panic!("missing painted glyph bounds for {key} at offset {offset}"));
                assert_eq!(
                    glyph.left() - container.left(),
                    px(BLOCK_BODY_PX),
                    "{key} actual painted glyph left inset must be exact {BLOCK_BODY_PX}px, got {:?}",
                    glyph.left() - container.left()
                );
                assert_eq!(
                    glyph.top() - container.top(),
                    px(BLOCK_BODY_PY),
                    "{key} actual painted glyph top inset must be exact {BLOCK_BODY_PY}px, got {:?}",
                    glyph.top() - container.top()
                );
            };

            check_glyph("para", &view.para, 0);
            // "# Heading" -> 'H' is at byte offset 2.
            check_glyph("heading", &view.heading, 2);
            // "```json\n{\"ok\":true}\n```" -> '{' is at byte offset 8.
            check_glyph("unfocused_code", &view.unfocused_code, 8);
            check_glyph("preview_code", &view.preview_code, 8);
        });
    }

    #[gpui_kit::test]
    fn focused_dirty_no_bounce_and_caret_autoscroll_and_sync_grace(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;

        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let dir = std::env::temp_dir().join(format!(
            "mynote-desktop-caret-scroll-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        // Seed 14 multi-line blocks (~1400px total) so the bottom block genuinely overflows the viewport.
        let blocks: Vec<BlockDto> = (0..14)
            .map(|i| BlockDto {
                id: format!("blk-{i}"),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Main".to_string()),
                lang: "markdown".to_string(),
                content: Some(format!("Line {i}-1\nLine {i}-2\nLine {i}-3")),
                position: format!("a{i:02}"),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec![format!("op-{i}")],
                display_op_id: Some(format!("op-{i}")),
                has_conflict: false,
                versions: vec![],
                updated_at_ms: 0,
            })
            .collect();

        vcx.update(|window, cx| {
            window.resize(size(px(1000.0), px(460.0)));
            view.update(cx, |this, cx| {
                this.connected_port = Some(19876);
                let conn_gen = this.sync.generation();
                let _ = this.sync.on_ws_frame(
                    conn_gen,
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![crate::protocol::BufferDto {
                            id: "buf-1".to_string(),
                            name: "Main".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(blocks.len()),
                            updated_at_ms: 1,
                        }],
                        deleted_ids: vec![],
                    },
                );
                let (cg, seq) = this.sync.begin_buffer_load("buf-1".to_string());
                this.handle_bg_event(
                    BgEvent::BufferBlocksOk {
                        conn_gen: cg,
                        buffer_id: "buf-1".to_string(),
                        req_seq: seq,
                        blocks,
                    },
                    window,
                    cx,
                );

                // 1) Focused block height MUST NOT jump by 22px when becoming dirty ("未保存").
                let entry_clean = this.sync.block("blk-13").unwrap().clone();
                let h_clean = estimate_daemon_block_height(
                    &entry_clean,
                    BlockViewMode::Source,
                    800.0,
                    false,
                    true,
                    true,
                    false,
                );
                let mut entry_dirty = entry_clean;
                entry_dirty.draft_text.push('x');
                let h_dirty = estimate_daemon_block_height(
                    &entry_dirty,
                    BlockViewMode::Source,
                    800.0,
                    false,
                    true,
                    true,
                    false,
                );
                assert!(
                    (h_clean - h_dirty).abs() < 0.01,
                    "focused header inline status must not bounce card height: clean={h_clean}, dirty={h_dirty}"
                );

                // 2) Entering `pending_offline` from `synced` during normal save starts 6s grace
                // (so topbar shows syncing instead of flashing amber Offline).
                this.handle_bg_event(
                    BgEvent::WsFrame {
                        conn_gen: this.sync.generation(),
                        frame: crate::protocol::LocalWsFrame::SyncStatus {
                            state: "pending_offline".to_string(),
                            last_seq: 10,
                            pending_ops: Some(1),
                            latest_client_version: None,
                            min_client_version: None,
                            update_available: None,
                            upgrade_required: None,
                        },
                    },
                    window,
                    cx,
                );
                assert!(
                    this.pending_offline_since
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(6)),
                    "normal post-save pending_offline must enter transient grace window"
                );

                // 3) Focus bottom block blk-13, scroll to bottom, then append 8 new lines and place
                // caret at end -> outer virtual list must auto-scroll so caret stays inside viewport.
                let _ = this.focus_block("blk-13", window, cx).unwrap();
                this.scroll_handle
                    .scroll_to_item(13, ScrollStrategy::Bottom);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        let scroll_before = vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let before = view.read(cx).scroll_handle.offset().y;
            view.update(cx, |this, cx| {
                let lid = this.local_id_for("blk-13");
                let ed = this.editor_pool.get(lid).unwrap().clone();
                let grown = "Line 13-1\nLine 13-2\nLine 13-3\nNew4\nNew5\nNew6\nNew7\nNew8\nNew9\nNew10\nNew11";
                ed.update(cx, |st, cx| {
                    st.set_value(grown, window, cx);
                    st.set_cursor_position(
                        gpui_kit::component::input::Position::new(10, 5),
                        window,
                        cx,
                    );
                });
                this.on_editor_text_changed("blk-13", grown.to_string());
                cx.notify();
            });
            before
        });
        vcx.run_until_parked();

        // Render frames so prepaint captures grown caret & deferred callback adjusts outer scroll.
        for _ in 0..3 {
            vcx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            vcx.run_until_parked();
        }

        vcx.update(|_, cx| {
            let this = view.read(cx);
            let scroll_after = this.scroll_handle.offset().y;
            let stream_bounds = *this.stream_canvas_bounds.borrow();
            let lid = this.id_map.get("blk-13").copied().unwrap();
            let caret = this
                .editor_pool
                .get(lid)
                .unwrap()
                .read(cx)
                .prepaint_caret_geometry()
                .map(|g| g.cursor_bounds());
            assert!(
                scroll_after < scroll_before - px(40.0),
                "outer virtual list must auto-scroll down as bottom block grows: before={scroll_before:?}, after={scroll_after:?}, blocks={}, stream={stream_bounds:?}, caret={caret:?}, pending={}",
                this.sync.ordered_blocks().len(),
                this.pending_scroll_caret_into_view,
            );
            let stream_bounds = stream_bounds.expect("stream bounds captured");
            let caret = caret.expect("caret geometry painted");
            assert!(
                caret.bottom() <= stream_bounds.bottom(),
                "caret bottom ({:?}) must stay inside stream viewport bottom ({:?})",
                caret.bottom(),
                stream_bounds.bottom()
            );
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    fn alert_banner_manual_close_and_5s_auto_dismiss_and_clip_cleanup_events(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;

        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let dir = std::env::temp_dir().join(format!(
            "mn-alert-cleanup-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        // 1) Inject CLIP_SECRET_BLOCKED with details.pattern -> localized message (no "收到系统告警"),
        //    Warn severity, and 5s auto-dismiss TTL.
        vcx.update(|window, cx| {
            window.resize(size(px(1080.0), px(720.0)));
            view.update(cx, |this, cx| {
                this.connected_port = Some(19876);
                let conn_gen = this.sync.generation();
                this.handle_bg_event(
                    BgEvent::WsFrame {
                        conn_gen,
                        frame: crate::protocol::LocalWsFrame::Alert {
                            code: "CLIP_SECRET_BLOCKED".to_string(),
                            message: None,
                            details: Some(serde_json::json!({ "pattern": "openai_api_key" })),
                        },
                    },
                    window,
                    cx,
                );
                let banner = this.alert_banner.as_ref().expect("warn alert banner must appear");
                assert_eq!(banner.code, "CLIP_SECRET_BLOCKED");
                assert!(
                    banner.message.contains("openai_api_key"),
                    "expected pattern in localized message, got: {}",
                    banner.message
                );
                assert!(
                    !banner.message.contains("收到系统告警"),
                    "must not fall back to generic system alert text: {}",
                    banner.message
                );
                assert_eq!(banner.severity, AlertBannerSeverity::Warn);
                assert_eq!(
                    banner.auto_dismiss_after,
                    Some(Duration::from_secs(ALERT_BANNER_AUTO_DISMISS_SECS))
                );
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        // 2) Real click on the probed alert-banner-dismiss button clears the banner immediately.
        let dismiss_bounds = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("alert-banner-dismiss").copied())
            .expect("alert-banner-dismiss bounds must be painted");
        vcx.simulate_click(dismiss_bounds.center(), gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            assert!(
                view.read(cx).alert_banner.is_none(),
                "clicking dismiss button must close alert banner"
            );
        });

        // 3) Re-inject CLIP_SECRET_BLOCKED and verify 5s auto-dismiss boundary in drain_bg_events.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let conn_gen = this.sync.generation();
                this.handle_bg_event(
                    BgEvent::WsFrame {
                        conn_gen,
                        frame: crate::protocol::LocalWsFrame::Alert {
                            code: "CLIP_SECRET_BLOCKED".to_string(),
                            message: None,
                            details: Some(serde_json::json!({ "pattern": "openai_api_key" })),
                        },
                    },
                    window,
                    cx,
                );
                this.alert_banner.as_mut().unwrap().shown_at =
                    Instant::now() - Duration::from_secs(4);
                let _ = this.drain_bg_events(window, cx);
                assert!(
                    this.alert_banner.is_some(),
                    "warn banner must stay visible at 4s (< 5s)"
                );

                this.alert_banner.as_mut().unwrap().shown_at =
                    Instant::now() - Duration::from_secs(5);
                let drained = this.drain_bg_events(window, cx);
                assert!(drained >= 1, "expired banner must bump drain count");
                assert!(
                    this.alert_banner.is_none(),
                    "warn banner must auto-dismiss at >= 5s"
                );
            });
        });

        // 4) DEVICE_REVOKED is Error severity, does NOT auto-dismiss after 30s, but closes via click.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let conn_gen = this.sync.generation();
                this.handle_bg_event(
                    BgEvent::WsFrame {
                        conn_gen,
                        frame: crate::protocol::LocalWsFrame::Alert {
                            code: "DEVICE_REVOKED".to_string(),
                            message: None,
                            details: None,
                        },
                    },
                    window,
                    cx,
                );
                let banner = this.alert_banner.as_ref().expect("error banner shown");
                assert_eq!(banner.severity, AlertBannerSeverity::Error);
                assert_eq!(banner.auto_dismiss_after, None);
                this.alert_banner.as_mut().unwrap().shown_at =
                    Instant::now() - Duration::from_secs(30);
                let _ = this.drain_bg_events(window, cx);
                assert!(
                    this.alert_banner.is_some(),
                    "error banner must not auto-dismiss"
                );
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();
        let err_dismiss_bounds = TEST_CARD_BOUNDS
            .with(|m| m.borrow().get("alert-banner-dismiss").copied())
            .expect("error alert dismiss bounds captured");
        vcx.simulate_click(err_dismiss_bounds.center(), gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            assert!(view.read(cx).alert_banner.is_none());
        });

        // 5) CLIENT_UPGRADE_REQUIRED and SHRED_PENDING_CONFIRM update dedicated state without
        //    creating duplicate generic alert_banner entries.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let conn_gen = this.sync.generation();
                this.handle_bg_event(
                    BgEvent::WsFrame {
                        conn_gen,
                        frame: crate::protocol::LocalWsFrame::Alert {
                            code: "CLIENT_UPGRADE_REQUIRED".to_string(),
                            message: None,
                            details: Some(serde_json::json!({ "min_version": "9.9.9" })),
                        },
                    },
                    window,
                    cx,
                );
                assert!(this.sync.upgrade_required());
                assert!(this.alert_banner.is_none());

                this.handle_bg_event(
                    BgEvent::WsFrame {
                        conn_gen,
                        frame: crate::protocol::LocalWsFrame::Alert {
                            code: "SHRED_PENDING_CONFIRM".to_string(),
                            message: None,
                            details: Some(serde_json::json!({ "pending_confirm_count": 2 })),
                        },
                    },
                    window,
                    cx,
                );
                assert_eq!(this.sync.trash_pending_confirm(), 2);
                assert!(this.alert_banner.is_none());

                // 6) Clipboard cleanup BgEvent state transitions: preview -> error -> local clear.
                this.clipboard_drawer.cleanup_open = true;
                this.clipboard_drawer.cleanup_busy = true;
                this.clipboard_drawer.items.push(crate::protocol::ClipItemDto {
                    clip_id: "clip-1".to_string(),
                    clip_kid: "k1".to_string(),
                    device_id: "d1".to_string(),
                    kind: "text".to_string(),
                    mime: "text/plain".to_string(),
                    source_mode: "manual".to_string(),
                    created_at_ms: 1,
                    expires_at_ms: 99999,
                    text_preview: Some("hello".to_string()),
                    has_blob: false,
                    blob_bytes: None,
                    blob_sha256: None,
                    width: None,
                    height: None,
                    thumb_mime: None,
                    thumb_data_url: None,
                    cached_locally: true,
                });
                this.clipboard_drawer.total_count = 1;
                this.clipboard_drawer.lightbox_clip_id = Some("clip-1".to_string());

                this.handle_bg_event(
                    BgEvent::ClipPrunePreviewOk {
                        resp: crate::protocol::ClipPruneResponse {
                            dry_run: true,
                            scope: "local".to_string(),
                            matched_count: 3,
                            deleted_count: 0,
                            freed_bytes: 2048,
                            local: None,
                            cloud: None,
                            cloud_quota: None,
                        },
                    },
                    window,
                    cx,
                );
                assert!(!this.clipboard_drawer.cleanup_busy);
                assert!(
                    this.clipboard_drawer
                        .cleanup_preview_text
                        .as_deref()
                        .is_some_and(|p| p.contains('3'))
                );

                this.clipboard_drawer.cleanup_busy = true;
                this.handle_bg_event(
                    BgEvent::ClipCleanupErr {
                        message: "清理失败：test error".to_string(),
                    },
                    window,
                    cx,
                );
                assert!(!this.clipboard_drawer.cleanup_busy);
                assert_eq!(
                    this.clipboard_drawer.cleanup_error.as_deref(),
                    Some("清理失败：test error")
                );

                this.clipboard_drawer.cleanup_busy = true;
                this.handle_bg_event(
                    BgEvent::ClipCleanupDone {
                        deleted_count: 1,
                        freed_bytes: 512,
                        cloud_quota: None,
                        cleared_local: true,
                    },
                    window,
                    cx,
                );
                assert!(!this.clipboard_drawer.cleanup_busy);
                assert!(this.clipboard_drawer.cleanup_error.is_none());
                assert!(this.clipboard_drawer.cleanup_preview_text.is_none());
                assert!(this.clipboard_drawer.items.is_empty());
                assert_eq!(this.clipboard_drawer.total_count, 0);
                assert!(this.clipboard_drawer.lightbox_clip_id.is_none());
            });
        });

        // 7) ClipboardPanelActions callbacks toggle cleanup and update scope/rule while clearing stale preview/error.
        vcx.update(|window, cx| {
            let actions = view.update(cx, |this, cx| {
                this.clipboard_drawer.cleanup_open = false;
                this.clipboard_drawer.cleanup_preview_text = Some("stale preview".to_string());
                this.clipboard_drawer.cleanup_error = Some("stale error".to_string());
                this.build_clipboard_panel_actions(cx)
            });

            (actions.on_toggle_cleanup.as_ref().unwrap())(window, cx);
            view.update(cx, |this, _| {
                assert!(this.clipboard_drawer.cleanup_open);
                assert!(this.clipboard_drawer.cleanup_preview_text.is_none());
                assert!(this.clipboard_drawer.cleanup_error.is_none());
                this.clipboard_drawer.cleanup_preview_text = Some("stale preview".to_string());
                this.clipboard_drawer.cleanup_error = Some("stale error".to_string());
            });

            (actions.on_select_cleanup_scope.as_ref().unwrap())(
                crate::protocol::ClipDeleteScope::Cloud,
                window,
                cx,
            );
            view.update(cx, |this, _| {
                assert_eq!(
                    this.clipboard_drawer.cleanup_scope,
                    crate::protocol::ClipDeleteScope::Cloud
                );
                assert!(this.clipboard_drawer.cleanup_preview_text.is_none());
                assert!(this.clipboard_drawer.cleanup_error.is_none());
                this.clipboard_drawer.cleanup_preview_text = Some("stale preview".to_string());
                this.clipboard_drawer.cleanup_error = Some("stale error".to_string());
            });

            (actions.on_select_cleanup_rule.as_ref().unwrap())(
                crate::workbench_panels::ClipCleanupRule::ImagesOnly,
                window,
                cx,
            );
            view.update(cx, |this, _| {
                assert_eq!(
                    this.clipboard_drawer.cleanup_rule,
                    crate::workbench_panels::ClipCleanupRule::ImagesOnly
                );
                assert!(this.clipboard_drawer.cleanup_preview_text.is_none());
                assert!(this.clipboard_drawer.cleanup_error.is_none());
            });
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn estimate_daemon_block_height_accounts_for_nested_list_spacing_and_fences() {
        let plain_lines = (0..12)
            .map(|i| format!("Plain item {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let nested_list = (0..12)
            .map(|i| {
                let indent = if i % 3 == 0 {
                    ""
                } else if i % 3 == 1 {
                    "  "
                } else {
                    "    "
                };
                format!("{indent}- Nested item {i} with token `/Volumes/fanxiang/github/agent-hub`")
            })
            .collect::<Vec<_>>()
            .join("\n");

        let plain_entry = make_entry("markdown", &plain_lines);
        let list_entry = make_entry("markdown", &nested_list);

        let plain_h = estimate_daemon_block_height(
            &plain_entry,
            BlockViewMode::Source,
            760.0,
            false,
            false,
            false,
            false,
        );
        let list_h = estimate_daemon_block_height(
            &list_entry,
            BlockViewMode::Source,
            760.0,
            false,
            false,
            false,
            false,
        );
        assert!(
            list_h > plain_h + 25.0,
            "nested list with item gaps and narrower indented width must estimate taller than plain lines: list_h={list_h}, plain_h={plain_h}"
        );

        let with_mermaid = make_entry(
            "markdown",
            "Intro paragraph\n\n```mermaid\nflowchart TD\n  A --> B\n  B --> C\n```\n\nOutro",
        );
        let mermaid_md_h = estimate_daemon_block_height(
            &with_mermaid,
            BlockViewMode::Preview,
            760.0,
            false,
            false,
            false,
            false,
        );
        assert!(
            mermaid_md_h > 250.0,
            "embedded mermaid fence in Markdown must include diagram headroom, got {mermaid_md_h}"
        );
    }

    #[gpui_kit::test]
    fn preview_and_reading_mode_cards_never_clip_wrapped_lists_async_markdown_or_mermaid(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;

        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let dir = std::env::temp_dir().join(format!(
            "mn-preview-noclip-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        let nested_list_md = concat!(
            "- 条 run 正常 done (LayerFS 调研)。needs_approval 运行 = 0。\n",
            "- 唯一未确认原生交互：pi@macmini `/Volumes/fanxiang/github/agent-hub` 「是否批准执行 ael lock」，创建于 2026-12-12 16:32 CST，`open_interaction_count=1`。判断为陈旧残留 (`agent-hub` / `ahub-assistant` 的 ael lock 早已按授权完成并随 v1.0.0 上线)，只需在 Web UI 点掉 ack，不单独打扰。\n",
            "  - nodes: macmini、mbp 均 online 且 slots 全空闲；list_nodes 输出被截断，omarchy 在线状态本次未能直接确认 (不据此下离线结论)。\n",
            "  - 噪音控制：今日 9:00 与 `weekly-advance-briefing` 同刻，本条不再重复出声，待办与待确认事项随周简报呈现。\n",
            "  - 提醒：今日 10:00 有 `pms-flow-info-diag-history-followup` 轻量确认。\n",
            "- 2026-12-14 16:16 已按时触发 `pms_flow_info` 诊断履历跟进 (一次性提醒)。现查结论：`agent-hub` runs 与 `memctl` 均无该需求的任何交付物/线程记录 (`list_threads q=pms` 为空、近 20 条 runs 无相关)，说明这条线完全在用户自己的渠道里推进，我这边无从核实「文档是否已发出」。已在提醒里把 3 个易反复改点 (字段范围 / 展示与接口位置 / 兼容与迁移) 列成待确认项，并把「起一版骨架 (字段清单 + 出入参 diff + 迁移方案 + 验收点)」作为可选下一步等用户点头，未擅自开工。\n",
            "  - 2026-12-14 10:00 收口 (本职 | `pms_flow_info` 诊断履历需求，给刘鹤磊)：用户答复该需求已完成，待发布上线，文档待确认发出时机。\n",
            "    - 补充子项 A：`check_architecture_boundaries_and_sync_status` 长标识符折行验证。\n",
            "    - 补充子项 B：`crates/mynote-desktop/src/daemon_workbench.rs` 路径与多级缩进。\n",
            "    - 补充子项 C：末尾收尾列表项，必须完整显示在卡片底部，不允许被截断。"
        );

        let rich_md = concat!(
            "# 架构与发布检查\n\n",
            "> 引用说明：确保长列表、表格、引用块与围栏代码块均按真实高度展开。\n\n",
            "| 模块 | 状态 | 备注 |\n",
            "| --- | --- | --- |\n",
            "| `mynote-desktop` | 已上线 | 实测 `TextView` 真实布局高度回写 |\n",
            "| `mynote-store` | 已锁定 | 零 Tier 2 明文落盘 |\n\n",
            "```rust\n",
            "fn verify_preview_no_clip(card_h: f32, flow_h: f32) -> bool {\n",
            "    card_h >= flow_h\n",
            "}\n",
            "```\n\n",
            "1. 第一步验证读取模式\n",
            "2. 第二步验证 Preview / Split 模式\n",
            "3. 第三步验证窄屏折行自愈"
        );

        let mut long_async_md = String::from("# Async Large Markdown (>4 KiB)\n\n");
        for i in 0..75 {
            long_async_md.push_str(&format!(
                "- 第 {i:02} 条异步长列表记录：验证超过 MAX_SYNC_FULL_REPLACE_BYTES (4096B) 后的后台解析与高度自愈 `long_identifier_{i:02}_alpha_beta_gamma`\n"
            ));
        }
        assert!(
            long_async_md.len() > 4096,
            "async markdown fixture must exceed 4 KiB sync threshold"
        );

        let tall_mermaid = concat!(
            "flowchart TD\n",
            "  N1[Start] --> N2[Parse Markdown]\n",
            "  N2 --> N3[Render Mermaid]\n",
            "  N3 --> N4[Measure Prepaint]\n",
            "  N4 --> N5[Queue Height]\n",
            "  N5 --> N6[Flush Next Frame]\n",
            "  N6 --> N7[Verify No Clip]\n",
            "  N7 --> N8[Done]"
        );

        let blocks = vec![
            BlockDto {
                id: "blk-nested-list".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Inbox".to_string()),
                position: "a0".to_string(),
                lang: "markdown".to_string(),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec!["op-1".to_string()],
                display_op_id: Some("op-1".to_string()),
                has_conflict: false,
                content: Some(nested_list_md.to_string()),
                versions: vec![],
                updated_at_ms: 1,
            },
            BlockDto {
                id: "blk-rich-md".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Inbox".to_string()),
                position: "a1".to_string(),
                lang: "markdown".to_string(),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec!["op-2".to_string()],
                display_op_id: Some("op-2".to_string()),
                has_conflict: false,
                content: Some(rich_md.to_string()),
                versions: vec![],
                updated_at_ms: 2,
            },
            BlockDto {
                id: "blk-long-async".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Inbox".to_string()),
                position: "a2".to_string(),
                lang: "markdown".to_string(),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec!["op-3".to_string()],
                display_op_id: Some("op-3".to_string()),
                has_conflict: false,
                content: Some(long_async_md),
                versions: vec![],
                updated_at_ms: 3,
            },
            BlockDto {
                id: "blk-tall-mermaid".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Inbox".to_string()),
                position: "a3".to_string(),
                lang: "mermaid".to_string(),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec!["op-4".to_string()],
                display_op_id: Some("op-4".to_string()),
                has_conflict: false,
                content: Some(tall_mermaid.to_string()),
                versions: vec![],
                updated_at_ms: 4,
            },
        ];

        vcx.simulate_resize(size(px(1080.0), px(720.0)));
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.connected_port = Some(19876);
                let conn_gen = this.sync.generation();
                let _ = this.sync.on_ws_frame(
                    conn_gen,
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![crate::protocol::BufferDto {
                            id: "buf-1".to_string(),
                            name: "Inbox".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(blocks.len()),
                            updated_at_ms: 1,
                        }],
                        deleted_ids: vec![],
                    },
                );
                let (cg, seq) = this.sync.begin_buffer_load("buf-1".to_string());
                let _ = this.sync.apply_buffer_blocks(cg, "buf-1", seq, blocks);
                this.apply_theme_pref(ThemePreference::Light, window, cx);
                cx.notify();
            });
        });

        let settle = |vcx: &mut gpui_kit::VisualTestContext, rounds: usize| {
            for _ in 0..rounds {
                vcx.run_until_parked();
                vcx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                    TEST_FLOW_BOUNDS.with(|m| m.borrow_mut().clear());
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.simulate_next_frame(cx);
                TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                TEST_FLOW_BOUNDS.with(|m| m.borrow_mut().clear());
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };

        // 1) Unfocused reading mode at top: nested list + rich markdown must never clip.
        settle(vcx, 4);
        let (wide_nested_card_h, wide_rich_card_h) = vcx.update(|_, cx| {
            let nested_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-nested-list").copied())
                .expect("blk-nested-list card bounds");
            let nested_flow = TEST_FLOW_BOUNDS
                .with(|m| m.borrow().get("blk-nested-list").copied())
                .expect("blk-nested-list flow bounds");
            assert!(
                nested_card.size.height >= nested_flow.size.height - px(0.5),
                "blk-nested-list reading mode must not clip: card={:?}, flow={:?}",
                nested_card.size,
                nested_flow.size
            );
            assert!(
                nested_card.size.height <= nested_flow.size.height + px(2.5),
                "blk-nested-list should not leave dead whitespace: card={:?}, flow={:?}",
                nested_card.size,
                nested_flow.size
            );

            let rich_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-rich-md").copied())
                .expect("blk-rich-md card bounds");
            let rich_flow = TEST_FLOW_BOUNDS
                .with(|m| m.borrow().get("blk-rich-md").copied())
                .expect("blk-rich-md flow bounds");
            assert!(
                rich_card.size.height >= rich_flow.size.height - px(0.5),
                "blk-rich-md reading mode must not clip: card={:?}, flow={:?}",
                rich_card.size,
                rich_flow.size
            );
            assert!(
                rich_card.size.height <= rich_flow.size.height + px(2.5),
                "blk-rich-md reading mode should fit tightly without dead whitespace: card={:?}, flow={:?}",
                rich_card.size,
                rich_flow.size
            );
            assert!(
                view.read(cx).pending_measured_updates.borrow().is_empty(),
                "settled frame must leave pending_measured_updates empty"
            );
            (nested_card.size.height, rich_card.size.height)
        });

        // Fixed-point stability check across 3 extra frames (0.0px drift, no oscillation).
        for frame in 0..3 {
            vcx.update(|window, cx| {
                assert_eq!(
                    window.simulate_next_frame(cx),
                    0,
                    "settled frame {frame} must not schedule additional next_frame callbacks"
                );
                TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                window.refresh();
                window.draw(cx).clear(cx);
                let nested_card = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-nested-list").copied())
                    .expect("blk-nested-list card bounds on stability check");
                let rich_card = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-rich-md").copied())
                    .expect("blk-rich-md card bounds on stability check");
                assert_eq!(
                    nested_card.size.height, wide_nested_card_h,
                    "blk-nested-list height drifted on stability frame {frame}"
                );
                assert_eq!(
                    rich_card.size.height, wide_rich_card_h,
                    "blk-rich-md height drifted on stability frame {frame}"
                );
                assert!(view.read(cx).pending_measured_updates.borrow().is_empty());
            });
        }

        // 2) Scroll to > 4 KiB async Markdown block and verify full height after background parse.
        vcx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.scroll_handle.scroll_to_item(2, ScrollStrategy::Top);
                cx.notify();
            });
        });
        settle(vcx, 6);
        vcx.update(|_, _| {
            let card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-long-async").copied())
                .expect("blk-long-async card bounds");
            let flow = TEST_FLOW_BOUNDS
                .with(|m| m.borrow().get("blk-long-async").copied())
                .expect("blk-long-async flow bounds");
            assert!(
                flow.size.height > px(500.0),
                "async >4KiB Markdown must have finished parsing into full height, got {:?}",
                flow.size
            );
            assert!(
                card.size.height >= flow.size.height - px(0.5),
                "blk-long-async must not clip: card={:?}, flow={:?}",
                card.size,
                flow.size
            );
        });

        // 3) Scroll to tall Mermaid block and verify diagram fits cleanly even when > 220px.
        vcx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.scroll_handle.scroll_to_item(3, ScrollStrategy::Top);
                cx.notify();
            });
        });
        settle(vcx, 4);
        vcx.update(|_, _| {
            let card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-tall-mermaid").copied())
                .expect("blk-tall-mermaid card bounds");
            let flow = TEST_FLOW_BOUNDS
                .with(|m| m.borrow().get("blk-tall-mermaid").copied())
                .expect("blk-tall-mermaid flow bounds");
            assert!(
                card.size.height > px(260.0),
                "blk-tall-mermaid must expand beyond initial 220px diagram estimate, got {:?}",
                card.size
            );
            assert!(
                card.size.height >= flow.size.height - px(0.5),
                "blk-tall-mermaid must not clip: card={:?}, flow={:?}",
                card.size,
                flow.size
            );
            assert!(
                card.size.height <= flow.size.height + px(2.5),
                "blk-tall-mermaid should fit tightly: card={:?}, flow={:?}",
                card.size,
                flow.size
            );
        });

        // 4) Return to top and test explicit BlockViewMode::Preview (unfocused + focused).
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
                this.view_modes
                    .insert("blk-nested-list".to_string(), BlockViewMode::Preview);
                let _ = this.focus_block("blk-nested-list", window, cx);
                cx.notify();
            });
        });
        settle(vcx, 4);
        vcx.update(|_, _| {
            let card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-nested-list").copied())
                .expect("blk-nested-list focused preview card bounds");
            let flow = TEST_FLOW_BOUNDS
                .with(|m| m.borrow().get("blk-nested-list").copied())
                .expect("blk-nested-list focused preview flow bounds");
            assert!(
                card.size.height >= flow.size.height - px(0.5),
                "focused Preview mode must not clip: card={:?}, flow={:?}",
                card.size,
                flow.size
            );
        });

        // 5) Test focused BlockViewMode::Split (preview pane inside split must not clip).
        vcx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.view_modes
                    .insert("blk-nested-list".to_string(), BlockViewMode::Split);
                cx.notify();
            });
        });
        settle(vcx, 4);
        vcx.update(|_, _| {
            let card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-nested-list").copied())
                .expect("blk-nested-list split card bounds");
            let split_prev_flow = TEST_FLOW_BOUNDS
                .with(|m| m.borrow().get("blk-nested-list:split-preview").copied())
                .expect("blk-nested-list split preview flow bounds");
            let min_required = split_prev_flow.size.height + px(2.0 * BLOCK_BODY_PY + 32.0);
            assert!(
                card.size.height >= min_required - px(0.5),
                "focused Split preview pane must not clip: card={:?}, split_prev_flow={:?}, required={:?}",
                card.size,
                split_prev_flow.size,
                min_required
            );
        });

        // 6) Resize to narrow viewport (620x720) in unfocused Preview mode -> wraps more lines & re-measures cleanly.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.blur_focused_block(window, cx);
                this.view_modes
                    .insert("blk-nested-list".to_string(), BlockViewMode::Preview);
                cx.notify();
            });
        });
        vcx.simulate_resize(size(px(620.0), px(720.0)));
        settle(vcx, 4);
        vcx.update(|_, _| {
            let narrow_card = TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-nested-list").copied())
                .expect("blk-nested-list narrow card bounds");
            let narrow_flow = TEST_FLOW_BOUNDS
                .with(|m| m.borrow().get("blk-nested-list").copied())
                .expect("blk-nested-list narrow flow bounds");
            assert!(
                narrow_card.size.height > wide_nested_card_h,
                "narrow viewport must expand wrapped nested list height: wide={wide_nested_card_h:?}, narrow={:?}",
                narrow_card.size.height
            );
            assert!(
                narrow_card.size.height >= narrow_flow.size.height - px(0.5),
                "narrow Preview mode must not clip: card={:?}, flow={:?}",
                narrow_card.size,
                narrow_flow.size
            );
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    fn focused_source_block_height_converges_without_runaway_growth_and_shrinks_on_delete(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;

        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let dir = std::env::temp_dir().join(format!(
            "mynote-desktop-focused-height-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        let ten_lines = (1..=10)
            .map(|i| format!("Line {i}: focused block stability check"))
            .collect::<Vec<_>>()
            .join("\n");
        let rust_code = "fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}";

        let blocks = vec![
            BlockDto {
                id: "blk-md-grow".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Main".to_string()),
                position: "a0".to_string(),
                lang: "markdown".to_string(),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec!["op-1".to_string()],
                display_op_id: Some("op-1".to_string()),
                has_conflict: false,
                content: Some(ten_lines),
                versions: vec![],
                updated_at_ms: 1,
            },
            BlockDto {
                id: "blk-rs-grow".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Main".to_string()),
                position: "a1".to_string(),
                lang: "rust".to_string(),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec!["op-2".to_string()],
                display_op_id: Some("op-2".to_string()),
                has_conflict: false,
                content: Some(rust_code.to_string()),
                versions: vec![],
                updated_at_ms: 2,
            },
        ];

        vcx.simulate_resize(size(px(1040.0), px(720.0)));
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.connected_port = Some(19876);
                let conn_gen = this.sync.generation();
                let _ = this.sync.on_ws_frame(
                    conn_gen,
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![crate::protocol::BufferDto {
                            id: "buf-1".to_string(),
                            name: "Main".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(blocks.len()),
                            updated_at_ms: 1,
                        }],
                        deleted_ids: vec![],
                    },
                );
                let (cg, seq) = this.sync.begin_buffer_load("buf-1".to_string());
                let _ = this.sync.apply_buffer_blocks(cg, "buf-1", seq, blocks);
                this.apply_theme_pref(ThemePreference::Light, window, cx);
                let _ = this.focus_block("blk-md-grow", window, cx);
                cx.notify();
            });
        });

        let settle = |vcx: &mut gpui_kit::VisualTestContext, rounds: usize| {
            for _ in 0..rounds {
                vcx.run_until_parked();
                vcx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
        };

        settle(vcx, 4);
        let h_ten = vcx.update(|_, cx| {
            assert!(
                view.read(cx).pending_measured_updates.borrow().is_empty(),
                "focused markdown block must settle pending_measured_updates"
            );
            TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-md-grow").copied())
                .expect("blk-md-grow card bounds")
                .size
                .height
        });

        // 10 extra frames without any user input must have 0 height drift and 0 scheduled frames.
        for frame in 0..10 {
            vcx.update(|window, cx| {
                assert_eq!(
                    window.simulate_next_frame(cx),
                    0,
                    "focused block frame {frame} must not schedule runaway next_frame callbacks"
                );
                TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                window.refresh();
                window.draw(cx).clear(cx);
                let cur_h = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-md-grow").copied())
                    .expect("blk-md-grow card bounds on stability frame")
                    .size
                    .height;
                assert!(
                    (cur_h - h_ten).abs() < px(0.5),
                    "focused markdown block height drifted on frame {frame}: h0={h_ten:?}, cur={cur_h:?}"
                );
            });
        }

        // Deleting 8 lines while focused must shrink the card height promptly instead of sticking at old viewport height.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let lid = this.local_id_for("blk-md-grow");
                let ed = this.editor_pool.get(lid).unwrap().clone();
                let two_lines = "Line 1: kept\nLine 2: kept";
                ed.update(cx, |st, cx| {
                    st.set_value(two_lines, window, cx);
                });
                this.on_editor_text_changed("blk-md-grow", two_lines.to_string());
                cx.notify();
            });
        });
        settle(vcx, 4);
        let h_two = vcx.update(|_, cx| {
            assert!(view.read(cx).pending_measured_updates.borrow().is_empty());
            TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-md-grow").copied())
                .expect("blk-md-grow shrunk bounds")
                .size
                .height
        });
        assert!(
            h_two < h_ten - px(120.0),
            "deleting 8 lines in focused block must shrink card height: h_ten={h_ten:?}, h_two={h_two:?}"
        );

        // Even when the card was allocated a taller height (e.g., overestimated or fractional DPI),
        // focused measurement must reflect intrinsic editor lines and shrink back rather than ratcheting.
        vcx.update(|_, cx| {
            view.update(cx, |this, cx| {
                let entry = this.sync.block("blk-md-grow").unwrap().clone();
                let key = this.card_layout_key(&entry, BlockViewMode::Source, false, true, true, false, false);
                this.measured_card_heights.borrow_mut().insert(
                    "blk-md-grow".to_string(),
                    MeasuredCardHeight {
                        key,
                        height_px: 420.0,
                    },
                );
                cx.notify();
            });
        });
        settle(vcx, 4);
        let h_after_overalloc = vcx.update(|_, cx| {
            assert!(view.read(cx).pending_measured_updates.borrow().is_empty());
            TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-md-grow").copied())
                .expect("blk-md-grow after overalloc")
                .size
                .height
        });
        assert!(
            (h_after_overalloc - h_two).abs() <= px(1.0),
            "focused block must converge back to intrinsic height instead of latching onto viewport height: expected ~{h_two:?}, got {h_after_overalloc:?}"
        );

        // Also check focused Rust code block converges with 0 runaway frames.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let _ = this.focus_block("blk-rs-grow", window, cx);
                cx.notify();
            });
        });
        settle(vcx, 4);
        let h_rs = vcx.update(|_, _| {
            TEST_CARD_BOUNDS
                .with(|m| m.borrow().get("blk-rs-grow").copied())
                .expect("blk-rs-grow card bounds")
                .size
                .height
        });
        for frame in 0..5 {
            vcx.update(|window, cx| {
                assert_eq!(
                    window.simulate_next_frame(cx),
                    0,
                    "focused code block frame {frame} must not schedule runaway next_frame callbacks"
                );
                TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                window.refresh();
                window.draw(cx).clear(cx);
                let cur_h = TEST_CARD_BOUNDS
                    .with(|m| m.borrow().get("blk-rs-grow").copied())
                    .expect("blk-rs-grow bounds")
                    .size
                    .height;
                assert!(
                    (cur_h - h_rs).abs() < px(0.5),
                    "focused code block height drifted on frame {frame}: h0={h_rs:?}, cur={cur_h:?}"
                );
            });
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    fn topbar_sync_status_changes_never_shift_search_pill_or_controls(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;

        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });
        let dir = std::env::temp_dir().join(format!(
            "mynote_topbar_shift_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();

        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.connected_port = Some(19876);
                let conn_gen = this.sync.generation();
                let boot = crate::protocol::BootstrapResponse {
                    buffers: vec![crate::protocol::BufferDto {
                        id: "buf-1".to_string(),
                        name: "Main".to_string(),
                        position: "a0".to_string(),
                        updated_at_ms: 1,
                        block_count: Some(1),
                    }],
                    initial_buffer_id: Some("buf-1".to_string()),
                    blocks: vec![BlockDto {
                        id: "blk-tb-1".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("Main".to_string()),
                        position: "a0".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".to_string()],
                        display_op_id: Some("op-1".to_string()),
                        has_conflict: false,
                        content: Some("Topbar shift regression fixture".to_string()),
                        versions: vec![],
                        updated_at_ms: 1,
                    }],
                    sync_status: crate::protocol::SyncStatusDto::default(),
                    vault_header: None,
                    recovery_pk_b64: None,
                    blocked_tier2_ops: Vec::new(),
                    trash_count: 0,
                    device_id: "dev-1".to_string(),
                    daemon_version: None,
                    device_revoked_at_ms: None,
                    latest_client_version: None,
                    min_client_version: None,
                    update_available: false,
                    upgrade_required: false,
                };
                let _ = this.sync.apply_bootstrap(conn_gen, boot);
                this.apply_theme_pref(ThemePreference::Light, window, cx);
                cx.notify();
            });
        });

        let cases: &[(&str, &str, usize, bool, Option<&str>)] = &[
            ("synced", "synced", 0, false, None),
            ("syncing", "syncing", 1, false, None),
            ("pending_offline(12)", "pending_offline", 12, false, None),
            ("conflict", "conflict", 0, false, None),
            ("unconfigured", "unconfigured", 0, false, None),
            ("update_available", "synced", 0, true, Some("0.8.0")),
        ];

        for &(vw, vh) in &[(1040.0_f32, 720.0_f32), (1280.0_f32, 800.0_f32)] {
            vcx.simulate_resize(size(px(vw), px(vh)));
            for &locale in &[Locale::En, Locale::ZhCn] {
                vcx.update(|window, cx| {
                    view.update(cx, |this, cx| {
                        this.apply_locale_pref(locale, window, cx);
                    });
                });

                let mut baseline_cmd: Option<Bounds<Pixels>> = None;
                let mut baseline_new: Option<Bounds<Pixels>> = None;

                for &(label, sync_state, pending_ops, update_available, latest) in cases {
                    vcx.update(|window, cx| {
                        view.update(cx, |this, cx| {
                            let conn_gen = this.sync.generation();
                            let _ = this.sync.on_ws_frame(
                                conn_gen,
                                crate::protocol::LocalWsFrame::SyncStatus {
                                    state: sync_state.to_string(),
                                    last_seq: 42,
                                    pending_ops: Some(pending_ops),
                                    latest_client_version: latest.map(ToOwned::to_owned),
                                    min_client_version: None,
                                    update_available: Some(update_available),
                                    upgrade_required: Some(false),
                                },
                            );
                            this.pending_offline_since = None;
                            cx.notify();
                        });
                        TEST_CARD_BOUNDS.with(|m| m.borrow_mut().clear());
                        window.refresh();
                        window.draw(cx).clear(cx);
                    });

                    let (cmd_bounds, new_bounds) = TEST_CARD_BOUNDS.with(|m| {
                        let map = m.borrow();
                        (
                            map.get("tb-cmd-pill").copied(),
                            map.get("tb-new-block").copied(),
                        )
                    });
                    let cmd_bounds = cmd_bounds.unwrap_or_else(|| {
                        panic!("missing tb-cmd-pill bounds for {label} ({locale:?} {vw}x{vh})")
                    });
                    let new_bounds = new_bounds.unwrap_or_else(|| {
                        panic!("missing tb-new-block bounds for {label} ({locale:?} {vw}x{vh})")
                    });

                    match (baseline_cmd, baseline_new) {
                        (None, None) => {
                            baseline_cmd = Some(cmd_bounds);
                            baseline_new = Some(new_bounds);
                        }
                        (Some(base_cmd), Some(base_new)) => {
                            assert!(
                                (f32::from(cmd_bounds.origin.x) - f32::from(base_cmd.origin.x)).abs()
                                    < 0.1
                                    && (f32::from(cmd_bounds.size.width)
                                        - f32::from(base_cmd.size.width))
                                    .abs()
                                        < 0.1,
                                "tb-cmd-pill shifted on state {label} ({locale:?} {vw}x{vh}): base={base_cmd:?}, cur={cmd_bounds:?}"
                            );
                            assert!(
                                (f32::from(new_bounds.origin.x) - f32::from(base_new.origin.x)).abs()
                                    < 0.1
                                    && (f32::from(new_bounds.size.width)
                                        - f32::from(base_new.size.width))
                                    .abs()
                                        < 0.1,
                                "tb-new-block shifted on state {label} ({locale:?} {vw}x{vh}): base={base_new:?}, cur={new_bounds:?}"
                            );
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    fn english_locale_drawers_and_helpers_render_without_cjk_or_errors(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;
        fn contains_cjk(s: &str) -> bool {
            s.chars()
                .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
        }

        // 1. Verify English i18n catalog & platform helpers contain zero CJK characters.
        let s = crate::i18n::t(Locale::En);
        assert!(!contains_cjk(s.clip_drawer_title));
        assert!(!contains_cjk(s.clip_lightbox_copy));
        assert!(!contains_cjk(s.plugins_panel_title));
        assert!(!contains_cjk(s.trash_panel_title));
        assert!(!contains_cjk(s.devices_panel_title));
        assert!(!contains_cjk(s.history_panel_title));
        assert!(!contains_cjk(
            crate::platform_shell::HotkeyPreset::Disabled.macos_label_for(Locale::En)
        ));
        assert!(!contains_cjk(&crate::vault_biometric::BiometricAuthError::NotEnrolled.localized_message(Locale::En)));
        assert!(!contains_cjk(
            &crate::vault_biometric::BiometricAvailability::default().unlock_label_for(Locale::En)
        ));
        if let crate::platform_shell::LifecycleDecision::QuitBlocked { message, .. } =
            crate::platform_shell::evaluate_window_close_localized(
                true,
                crate::sync_engine::ExitGuard::PendingInFlight { count: 2 },
                Locale::En,
            )
        {
            assert!(!contains_cjk(&message));
        } else {
            panic!("expected QuitBlocked");
        }

        // 2. Render Clipboard, History, Trash, Devices, Plugins drawers + Lightbox under Locale::En.
        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });
        let dir = std::env::temp_dir().join(format!(
            "mynote_en_drawers_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        vcx.simulate_resize(size(px(1200.0), px(800.0)));
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.apply_locale_pref(Locale::En, window, cx);
                this.clipboard_drawer.items = vec![crate::protocol::ClipItemDto {
                    clip_id: "c1".into(),
                    clip_kid: "kid-1".into(),
                    device_id: "dev-1".into(),
                    kind: "text".into(),
                    mime: "text/plain;charset=utf-8".into(),
                    source_mode: "auto".into(),
                    created_at_ms: 1_700_000_000_000,
                    expires_at_ms: 1_700_100_000_000,
                    text_preview: Some("hello english clipboard".into()),
                    has_blob: false,
                    blob_bytes: Some(23),
                    blob_sha256: None,
                    width: None,
                    height: None,
                    thumb_mime: None,
                    thumb_data_url: None,
                    cached_locally: true,
                }];
                this.clipboard_drawer.total_count = 1;
                this.clipboard_drawer.lightbox_clip_id = Some("c1".into());
                this.clipboard_drawer.lightbox_loading = true;
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });

        for drawer in [
            ActiveDrawer::Clipboard,
            ActiveDrawer::History,
            ActiveDrawer::Trash,
            ActiveDrawer::DevicesAndSpace,
        ] {
            vcx.update(|window, cx| {
                view.update(cx, |this, cx| {
                    this.clipboard_drawer.lightbox_clip_id = None;
                    this.active_drawer = drawer;
                    cx.notify();
                });
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }

        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.active_drawer = ActiveDrawer::None;
                this.active_modal = ActiveModal::PluginsManager;
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn classify_clipboard_and_paths_handles_images_companion_text_and_plain_text() {
        use crate::piclist::PasteboardImageProbe;

        let png = b"\x89PNG\r\n\x1a\npayload".to_vec();
        let img_clip = ClipboardItem::new_image(&gpui_kit::Image {
            format: ImageFormat::Png,
            bytes: png.clone(),
            id: 1,
        });
        assert_eq!(
            classify_clipboard_for_piclist(Some(&img_clip), PasteboardImageProbe::None),
            Some(PastedImagePayload::RasterBytes {
                mime: "image/png",
                filename: "clipboard.png",
                bytes: png,
            })
        );

        let svg_clip = ClipboardItem::new_image(&gpui_kit::Image {
            format: ImageFormat::Svg,
            bytes: b"<svg/>".to_vec(),
            id: 2,
        });
        assert_eq!(
            classify_clipboard_for_piclist(Some(&svg_clip), PasteboardImageProbe::None),
            Some(PastedImagePayload::SvgBlocked)
        );

        let finder_img = ClipboardItem {
            entries: vec![
                ClipboardEntry::ExternalPaths(ExternalPaths(
                    [PathBuf::from("/tmp/screenshot 2026.png")]
                        .into_iter()
                        .collect(),
                )),
                ClipboardEntry::String(gpui_kit::ClipboardString::new(
                    "screenshot 2026.png".to_string(),
                )),
            ],
        };
        assert_eq!(
            classify_clipboard_for_piclist(Some(&finder_img), PasteboardImageProbe::None),
            Some(PastedImagePayload::RasterFiles(vec![PathBuf::from(
                "/tmp/screenshot 2026.png"
            )]))
        );

        let finder_non_image = ClipboardItem {
            entries: vec![
                ClipboardEntry::ExternalPaths(ExternalPaths(
                    [PathBuf::from("/tmp/notes.rs")].into_iter().collect(),
                )),
                ClipboardEntry::String(gpui_kit::ClipboardString::new("notes.rs".to_string())),
            ],
        };
        assert_eq!(
            classify_clipboard_for_piclist(Some(&finder_non_image), PasteboardImageProbe::None),
            None
        );

        // macOS browser Copy Image puts URL text + public.png / public.tiff on generalPasteboard.
        let browser_url = ClipboardItem::new_string("https://cdn.example.com/a/b.png".to_string());
        assert_eq!(
            classify_clipboard_for_piclist(
                Some(&browser_url),
                PasteboardImageProbe::RasterExplicit
            ),
            Some(PastedImagePayload::SystemClipboardImage)
        );

        // Multiline copied prose/table must NOT trigger image upload even if app attaches TIFF.
        let table_prose = ClipboardItem::new_string("col1\tcol2\nrow1\trow2".to_string());
        assert_eq!(
            classify_clipboard_for_piclist(Some(&table_prose), PasteboardImageProbe::TiffOnly),
            None
        );

        let plain = ClipboardItem::new_string("plain text".to_string());
        assert_eq!(
            classify_clipboard_for_piclist(Some(&plain), PasteboardImageProbe::None),
            None
        );
    }

    #[gpui_kit::test]
    fn piclist_paste_and_drop_upload_feedback_and_editor_roundtrip(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;

        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let dir = std::env::temp_dir().join(format!(
            "mynote-desktop-piclist-paste-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        let blocks = vec![
            BlockDto {
                id: "blk-md".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Main".to_string()),
                position: "a0".to_string(),
                lang: "markdown".to_string(),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec!["op-1".to_string()],
                display_op_id: Some("op-1".to_string()),
                has_conflict: false,
                content: Some("Hello ".to_string()),
                versions: vec![],
                updated_at_ms: 1,
            },
            BlockDto {
                id: "blk-txt".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Main".to_string()),
                position: "a1".to_string(),
                lang: "text".to_string(),
                is_locked: false,
                has_unlocked_concurrent_version: false,
                public_hint: None,
                head_op_ids: vec!["op-2".to_string()],
                display_op_id: Some("op-2".to_string()),
                has_conflict: false,
                content: Some("plain block".to_string()),
                versions: vec![],
                updated_at_ms: 2,
            },
            BlockDto {
                id: "blk-locked".to_string(),
                buffer_id: "buf-1".to_string(),
                buffer_name: Some("Main".to_string()),
                position: "a2".to_string(),
                lang: "markdown".to_string(),
                is_locked: true,
                has_unlocked_concurrent_version: false,
                public_hint: Some("secret".to_string()),
                head_op_ids: vec!["op-3".to_string()],
                display_op_id: Some("op-3".to_string()),
                has_conflict: false,
                content: None,
                versions: vec![],
                updated_at_ms: 3,
            },
        ];

        vcx.simulate_resize(size(px(1080.0), px(760.0)));
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.connected_port = Some(19876);
                let conn_gen = this.sync.generation();
                let _ = this.sync.on_ws_frame(
                    conn_gen,
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![crate::protocol::BufferDto {
                            id: "buf-1".to_string(),
                            name: "Main".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(blocks.len()),
                            updated_at_ms: 1,
                        }],
                        deleted_ids: vec![],
                    },
                );
                let (cg, req_seq) = this.sync.begin_buffer_load("buf-1".to_string());
                let fx = this.sync.apply_buffer_blocks(cg, "buf-1", req_seq, blocks).unwrap();
                this.apply_sync_effects(fx, window, cx);
                this.bridge.piclist.apply_config(crate::protocol::PiclistConfigViewDto {
                    installed: true,
                    endpoint: "http://127.0.0.1:36677/upload".to_string(),
                    auto_upload_paste: true,
                    trusted_image_hosts: vec!["127.0.0.1:36677".to_string()],
                    picbed: String::new(),
                    config_name: String::new(),
                    server_key_configured: false,
                });
                let ed = this.focus_block("blk-md", window, cx).expect("focus md");
                ed.update(cx, |st, cx| {
                    st.set_cursor_position(Position::new(0, 6), window, cx);
                });
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // 1. Pasting PNG image via Paste action inserts placeholder and completes on upload outcome.
        let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
        vcx.update(|window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_image(&gpui_kit::Image {
                format: ImageFormat::Png,
                bytes: png_bytes.clone(),
                id: 101,
            }));
            window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let placeholder = vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let text = this.sync.block("blk-md").unwrap().draft_text.clone();
                let start = text.find("![Uploading piclist-").expect("placeholder inserted");
                let ph = text[start..].to_string();
                this.apply_piclist_upload_outcome(
                    "blk-md",
                    &ph,
                    Ok(crate::protocol::PiclistUploadResponse {
                        url: "https://cdn.example.com/2026/shot.png".to_string(),
                        mime: "image/png".to_string(),
                        byte_size: png_bytes.len(),
                        host: "cdn.example.com".to_string(),
                    }),
                    window,
                    cx,
                );
                let replaced = this.sync.block("blk-md").unwrap().draft_text.clone();
                assert_eq!(replaced, "Hello ![image](https://cdn.example.com/2026/shot.png)");
                assert!(this
                    .bridge
                    .piclist
                    .config()
                    .trusted_image_hosts
                    .contains(&"cdn.example.com".to_string()));
                ph
            })
        });
        assert!(placeholder.starts_with("![Uploading piclist-"));

        // 2. Plain text paste still lands in Editor normally.
        vcx.update(|window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(" ok".to_string()));
            window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.update(|_, cx| {
            let text = view.read(cx).sync.block("blk-md").unwrap().draft_text.clone();
            assert!(
                text.contains(" ok") && text.contains("https://cdn.example.com/2026/shot.png"),
                "plain text paste must pass through: {text}"
            );
        });

        // 3. Pasting SVG emits actionable SEC-09 toast instead of silent no-op.
        vcx.update(|window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_image(&gpui_kit::Image {
                format: ImageFormat::Svg,
                bytes: b"<svg/>".to_vec(),
                id: 102,
            }));
            window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
        });
        vcx.update(|_, cx| {
            let note = view.read(cx).status_note.to_string();
            assert!(note.contains("SVG"), "expected SVG toast, got: {note}");
        });

        // 4. Pasting PNG into a `text` block emits actionable Markdown-only toast.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let _ = this.focus_block("blk-txt", window, cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
            cx.write_to_clipboard(ClipboardItem::new_image(&gpui_kit::Image {
                format: ImageFormat::Png,
                bytes: png_bytes.clone(),
                id: 103,
            }));
            window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
        });
        vcx.update(|_, cx| {
            let note = view.read(cx).status_note.to_string();
            assert!(note.contains("Markdown"), "expected Markdown toast on text block, got: {note}");
            assert_eq!(view.read(cx).sync.block("blk-txt").unwrap().draft_text, "plain block");
        });

        // 5. Dropping PNG onto unlocked Markdown block inserts placeholder; locked block rejects with toast.
        let drop_png = dir.join("dropped.png");
        std::fs::write(&drop_png, &png_bytes).unwrap();
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                assert!(this.handle_block_external_paths_drop(
                    "blk-locked",
                    &ExternalPaths([drop_png.clone()].into_iter().collect()),
                    window,
                    cx,
                ));
                assert!(
                    this.status_note.contains("保险库") || this.status_note.contains("Vault"),
                    "expected Vault guard toast, got: {}",
                    this.status_note
                );

                assert!(this.handle_block_external_paths_drop(
                    "blk-md",
                    &ExternalPaths([drop_png.clone()].into_iter().collect()),
                    window,
                    cx,
                ));
                let md_text = this.sync.block("blk-md").unwrap().draft_text.clone();
                assert!(
                    md_text.contains("![Uploading piclist-"),
                    "drop should insert placeholder: {md_text}"
                );
            });
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    async fn block_overflow_menu_plugins_submenu_opens_filters_and_dismisses(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;

        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let dir = std::env::temp_dir().join(format!(
            "mn-gpui-plugins-sub-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        let report: crate::protocol::PluginDiscoveryReportDto = serde_json::from_value(serde_json::json!({
            "plugins_dir": "/tmp/plugins",
            "plugins": [
                {
                    "id": "piclist",
                    "name": "PicList Image Auto-Uploader",
                    "version": "0.1.0",
                    "runtime": "exec",
                    "tier2_capable": false,
                    "slots": ["transform", "command", "inspector"],
                    "contributes": {
                        "transforms": [{ "id": "localize-images", "title": "Localize", "languages": ["markdown", "md"] }],
                        "commands": [
                            { "id": "localize-images", "title": "Localize", "languages": ["markdown", "md"] },
                            { "id": "check-health", "title": "Check Health", "languages": [] }
                        ],
                        "inspectors": [{ "id": "inspect-images", "title": "Inspect", "languages": ["markdown", "md"] }]
                    }
                },
                {
                    "id": "calc",
                    "name": "Scratchpad Calculator",
                    "version": "0.1.0",
                    "runtime": "wasm",
                    "tier2_capable": true,
                    "slots": ["command", "inspector"],
                    "contributes": {
                        "commands": [
                            { "id": "eval-replace", "title": "Eval Replace", "languages": ["markdown"] },
                            { "id": "eval-table", "title": "Eval Table", "languages": ["markdown"] }
                        ],
                        "inspectors": [{ "id": "eval-gutter", "title": "Eval Gutter", "languages": ["markdown"] }]
                    }
                }
            ],
            "errors": []
        }))
        .unwrap();

        let block = BlockDto {
            id: "blk-md".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Main".to_string()),
            position: "a0".to_string(),
            lang: "markdown".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-1".to_string()],
            display_op_id: Some("op-1".to_string()),
            has_conflict: false,
            content: Some("Hello".to_string()),
            versions: vec![],
            updated_at_ms: 1,
        };

        vcx.simulate_resize(size(px(1080.0), px(760.0)));
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.connected_port = Some(19876);
                this.plugin_manager.apply_discovery_report(&report);
                let (conn_gen, _) = this.sync.on_daemon_reconnected();
                let _ = this.sync.on_ws_frame(
                    conn_gen,
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![crate::protocol::BufferDto {
                            id: "buf-1".to_string(),
                            name: "Main".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(1),
                            updated_at_ms: 1,
                        }],
                        deleted_ids: vec![],
                    },
                );
                let (cg, req_seq) = this.sync.begin_buffer_load("buf-1".to_string());
                let fx = this.sync.apply_buffer_blocks(cg, "buf-1", req_seq, vec![block]).unwrap();
                this.apply_sync_effects(fx, window, cx);
                let _ = this.focus_block("blk-md", window, cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        // Click `...` button to open block overflow menu
        let trigger_pt = vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            view.read(cx)
                .overflow_anchor_bounds
                .borrow()
                .get("blk-md")
                .copied()
                .expect("blk-md overflow anchor bounds")
                .center()
        });
        vcx.simulate_click(trigger_pt, gpui_kit::Modifiers::default());
        vcx.run_until_parked();

        // Draw primary menu to populate `overflow_plugins_trigger_bounds`, then click `Plugins` row
        let plugins_row_pt = vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(view.read(cx).overflow_menu_block_id.as_deref(), Some("blk-md"));
            assert!(!view.read(cx).overflow_plugins_submenu_open);
            view.read(cx)
                .overflow_plugins_trigger_bounds
                .borrow()
                .expect("plugins trigger bounds captured")
                .center()
        });
        vcx.simulate_click(plugins_row_pt, gpui_kit::Modifiers::default());
        vcx.run_until_parked();

        // Secondary submenu is now open and captures bounds
        let sub_bounds = vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let r = view.read(cx);
            assert!(r.overflow_plugins_submenu_open, "submenu must open on click");
            r.overflow_plugins_submenu_bounds
                .borrow()
                .expect("submenu bounds captured")
        });
        assert!(sub_bounds.size.width > px(250.0));

        // Clicking inside the submenu filter input does NOT dismiss either menu and accepts real input
        vcx.simulate_click(
            point(sub_bounds.center().x, sub_bounds.top() + px(14.0)),
            gpui_kit::Modifiers::default(),
        );
        vcx.run_until_parked();
        vcx.simulate_input("心跳");
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let r = view.read(cx);
            assert_eq!(r.overflow_menu_block_id.as_deref(), Some("blk-md"));
            assert!(r.overflow_plugins_submenu_open);
            assert_eq!(r.overflow_plugin_filter_query, "心跳");
        });

        // First Escape closes the submenu (and clears filter), second Escape closes the primary menu
        vcx.update(|window, cx| {
            window.dispatch_action(Box::new(DismissTopOverlay), cx);
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let r = view.read(cx);
            assert!(!r.overflow_plugins_submenu_open);
            assert_eq!(r.overflow_menu_block_id.as_deref(), Some("blk-md"));
            window.dispatch_action(Box::new(DismissTopOverlay), cx);
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            assert_eq!(view.read(cx).overflow_menu_block_id, None);
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    async fn block_overflow_plugins_submenu_hover_shows_wrapped_full_description_tooltip(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::Root;

        let _prefs_guard = PrefsBackupGuard::capture();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::actions::register_default_keybindings(cx);
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        let dir = std::env::temp_dir().join(format!(
            "mn-gpui-plugins-sub-hover-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let (_root_handle, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        let report: crate::protocol::PluginDiscoveryReportDto = serde_json::from_value(serde_json::json!({
            "plugins_dir": "/tmp/plugins",
            "plugins": [
                {
                    "id": "query-runner",
                    "name": "Query Runner",
                    "version": "0.1.0",
                    "runtime": "wasm",
                    "tier2_capable": false,
                    "slots": ["command"],
                    "contributes": {
                        "commands": [
                            { "id": "run-http", "title": "Run HTTP", "languages": ["markdown"] }
                        ]
                    }
                },
                {
                    "id": "calc",
                    "name": "Scratchpad Calculator",
                    "version": "0.1.0",
                    "runtime": "wasm",
                    "tier2_capable": true,
                    "slots": ["command"],
                    "contributes": {
                        "commands": [
                            { "id": "eval-replace", "title": "Eval Replace", "languages": ["markdown"] }
                        ]
                    }
                }
            ],
            "errors": []
        }))
        .unwrap();

        let unlocked_block = BlockDto {
            id: "blk-md".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Main".to_string()),
            position: "a0".to_string(),
            lang: "markdown".to_string(),
            is_locked: false,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-1".to_string()],
            display_op_id: Some("op-1".to_string()),
            has_conflict: false,
            content: Some("Hello".to_string()),
            versions: vec![],
            updated_at_ms: 1,
        };

        vcx.simulate_resize(size(px(1080.0), px(760.0)));
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.connected_port = Some(19876);
                this.plugin_manager.apply_discovery_report(&report);
                let (conn_gen, _) = this.sync.on_daemon_reconnected();
                let _ = this.sync.on_ws_frame(
                    conn_gen,
                    crate::protocol::LocalWsFrame::BuffersChanged {
                        upserted: vec![crate::protocol::BufferDto {
                            id: "buf-1".to_string(),
                            name: "Main".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(1),
                            updated_at_ms: 1,
                        }],
                        deleted_ids: vec![],
                    },
                );
                let (cg, req_seq) = this.sync.begin_buffer_load("buf-1".to_string());
                let fx = this
                    .sync
                    .apply_buffer_blocks(cg, "buf-1", req_seq, vec![unlocked_block])
                    .unwrap();
                this.apply_sync_effects(fx, window, cx);
                let _ = this.focus_block("blk-md", window, cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        // Open overflow menu and Plugins submenu on unlocked block
        let trigger_pt = vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            view.read(cx)
                .overflow_anchor_bounds
                .borrow()
                .get("blk-md")
                .copied()
                .expect("blk-md overflow anchor bounds")
                .center()
        });
        vcx.simulate_click(trigger_pt, gpui_kit::Modifiers::default());
        vcx.run_until_parked();

        let plugins_row_pt = vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            view.read(cx)
                .overflow_plugins_trigger_bounds
                .borrow()
                .expect("plugins trigger bounds captured")
                .center()
        });
        vcx.simulate_click(plugins_row_pt, gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let row_pt = vcx
            .debug_bounds("ov-plug-act:query-runner:command:run-http")
            .expect("query-runner command row bounds")
            .center();
        assert!(
            vcx.debug_bounds("cmd-desc-tooltip").is_none(),
            "tooltip must not be visible before hovering"
        );

        // Hover over the command row: should wait for COMMAND_TOOLTIP_SHOW_DELAY
        vcx.simulate_mouse_move(row_pt, None, gpui_kit::Modifiers::default());
        vcx.executor().advance_clock(Duration::from_millis(100));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            vcx.debug_bounds("cmd-desc-tooltip").is_none(),
            "tooltip must wait for show delay before appearing"
        );

        vcx.executor().advance_clock(Duration::from_millis(150));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let tip_bounds = vcx
            .debug_bounds("cmd-desc-tooltip")
            .expect("hovering plugin command row should display full description tooltip");
        assert!(
            tip_bounds.size.width <= px(crate::workbench_overlays::COMMAND_TOOLTIP_MAX_WIDTH),
            "tooltip width should be clamped to max width, got {:?}",
            tip_bounds.size
        );
        assert!(
            tip_bounds.size.height > px(36.0),
            "tooltip should wrap title + full description across multiple lines, got {:?}",
            tip_bounds.size
        );

        // Moving pointer away hides the tooltip
        vcx.simulate_mouse_move(point(px(4.0), px(4.0)), None, gpui_kit::Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            vcx.debug_bounds("cmd-desc-tooltip").is_none(),
            "tooltip must hide after moving pointer away"
        );

        // Hovering a second plugin row in the same submenu also shows its tooltip
        let second_row_pt = vcx
            .debug_bounds("ov-plug-act:calc:command:eval-replace")
            .expect("second plugin row bounds")
            .center();
        vcx.simulate_mouse_move(second_row_pt, None, gpui_kit::Modifiers::default());
        vcx.executor()
            .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(30));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            vcx.debug_bounds("cmd-desc-tooltip").is_some(),
            "hovering second plugin command row should display tooltip"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    async fn quick_excerpt_workbench_delivers_success_warning_and_vault_refusal_feedback(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use std::cell::RefCell;
        use crate::platform_shell::{HudTone, ShellCommand};
        use crate::protocol::{BufferDto, LocalWsFrame};

        let dir = std::env::temp_dir().join(format!(
            "mynote-qe-wb-feedback-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create tmp dir");

        cx.update(|cx| {
            gpui_kit::init(cx);
        });

        let (shell_tx, mut shell_rx) = tokio::sync::mpsc::unbounded_channel::<ShellCommand>();
        let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(RefCell::new(None));
        let slot_init = view_slot.clone();
        let data_dir = dir.clone();
        let (_root, vcx) = cx.add_window_view(|window, cx| {
            crate::theme::apply_editorial_theme(
                crate::prefs::ThemePreference::Light,
                Some(window),
                cx,
            );
            let view = cx.new(|cx| {
                let mut v = DaemonWorkbenchView::new(data_dir, window, cx);
                v.prefs.locale = Locale::ZhCn;
                v.set_shell_command_sender(shell_tx);
                v
            });
            *slot_init.borrow_mut() = Some(view.clone());
            gpui_kit::component::Root::new(view, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view");

        // 1. Fresh onboarding refuses quick excerpt with Error feedback.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.fresh_onboarding = true;
                this.apply_shell_command_from_bus(
                    ShellCommand::QuickExcerpt("hello".to_string()),
                    window,
                    cx,
                );
                this.fresh_onboarding = false;
            });
        });
        match shell_rx.try_recv().expect("fresh_onboarding must emit HUD") {
            ShellCommand::ShowFloatingHud { tone, message } => {
                assert_eq!(tone, HudTone::Error);
                assert!(
                    message.contains("初始化"),
                    "expected init error feedback, got: {message}"
                );
            }
            other => panic!("unexpected shell command: {other:?}"),
        }

        // 2. Locked Vault block refusal emits Error feedback.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let sync = this.sync_engine_mut();
                let (cg, _) = sync.on_daemon_reconnected();
                let _ = sync.on_ws_frame(
                    cg,
                    LocalWsFrame::BuffersChanged {
                        upserted: vec![BufferDto {
                            id: "buf-1".to_string(),
                            name: "notes".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(1),
                            updated_at_ms: 1,
                        }],
                        deleted_ids: vec![],
                    },
                );
                let (cg, req_seq) = sync.begin_buffer_load("buf-1".to_string());
                let _ = sync.apply_buffer_blocks(
                    cg,
                    "buf-1",
                    req_seq,
                    vec![BlockDto {
                        id: "blk-locked".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("notes".to_string()),
                        position: "a0".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: true,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".to_string()],
                        display_op_id: Some("op-1".to_string()),
                        has_conflict: false,
                        content: None,
                        versions: vec![],
                        updated_at_ms: 1,
                    }],
                );
                this.focused_block_id = Some("blk-locked".to_string());
                this.add_selection_to_default_buffer(window, cx);
                assert!(
                    this.status_note.contains("保险库"),
                    "expected status_note vault refusal, got: {}",
                    this.status_note
                );
            });
        });
        match shell_rx.try_recv().expect("vault refusal must emit HUD") {
            ShellCommand::ShowFloatingHud { tone, message } => {
                assert_eq!(tone, HudTone::Error);
                assert!(
                    message.contains("保险库"),
                    "expected vault refusal HUD, got: {message}"
                );
            }
            other => panic!("unexpected shell command: {other:?}"),
        }

        // 3. Async BgEvent::QuickExcerptFinished delivers both Success and Error feedback.
        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.handle_bg_event(
                    BgEvent::QuickExcerptFinished {
                        tone: HudTone::Success,
                        message: "已摘录至「inbox」（rust）".to_string(),
                        from_background: true,
                    },
                    window,
                    cx,
                );
                this.handle_bg_event(
                    BgEvent::QuickExcerptFinished {
                        tone: HudTone::Error,
                        message: "一键摘录失败：本地后台服务未连接".to_string(),
                        from_background: true,
                    },
                    window,
                    cx,
                );
            });
        });
        match shell_rx.try_recv().expect("success event must emit HUD") {
            ShellCommand::ShowFloatingHud { tone, message } => {
                assert_eq!(tone, HudTone::Success);
                assert!(
                    message.contains("inbox") && message.contains("rust"),
                    "unexpected success HUD: {message}"
                );
            }
            other => panic!("unexpected shell command: {other:?}"),
        }
        match shell_rx.try_recv().expect("error event must emit HUD") {
            ShellCommand::ShowFloatingHud { tone, message } => {
                assert_eq!(tone, HudTone::Error);
                assert!(
                    message.contains("一键摘录失败"),
                    "unexpected error HUD: {message}"
                );
            }
            other => panic!("unexpected shell command: {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    fn new_block_menu_resets_across_modals_and_continues_tier2_after_unlock(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use std::cell::RefCell;
        use crate::protocol::{BlockDto, BufferDto, LocalWsFrame, VaultHeaderDto};

        let dir = std::env::temp_dir().join(format!(
            "mynote-gpui-nb-menu-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create tmp dir");

        cx.update(|cx| {
            gpui_kit::init(cx);
        });

        let view_slot: Rc<RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(RefCell::new(None));
        let slot_init = view_slot.clone();
        let data_dir = dir.clone();
        let (_root, vcx) = cx.add_window_view(|window, cx| {
            crate::theme::apply_editorial_theme(
                crate::prefs::ThemePreference::Light,
                Some(window),
                cx,
            );
            let view = cx.new(|cx| DaemonWorkbenchView::new(data_dir, window, cx));
            *slot_init.borrow_mut() = Some(view.clone());
            gpui_kit::component::Root::new(view, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view");

        vcx.update(|window, cx| {
            view.update(cx, |this, cx| {
                // Cross-modal reset: drawer, vault panel, command palette, blur all clear new_block_menu_open
                this.new_block_menu_open = true;
                this.open_drawer(ActiveDrawer::Clipboard, cx);
                assert!(!this.new_block_menu_open, "open_drawer must close new_block_menu");

                this.new_block_menu_open = true;
                this.open_vault_panel(window, cx);
                assert!(!this.new_block_menu_open, "open_vault_panel must close new_block_menu");
                this.close_vault_panel(window, cx);

                this.new_block_menu_open = true;
                this.open_command_palette(window, cx);
                assert!(
                    !this.new_block_menu_open,
                    "open_command_palette must close new_block_menu"
                );
                this.active_modal = ActiveModal::None;

                this.new_block_menu_open = true;
                this.blur_focused_block(window, cx);
                assert!(
                    !this.new_block_menu_open,
                    "blur_focused_block must close new_block_menu"
                );

                // Cancelling locked Vault dialog clears pending_new_tier2_after_unlock
                this.pending_new_tier2_after_unlock = Some(Some("blk-1".to_string()));
                this.open_vault_panel(window, cx);
                this.close_vault_panel(window, cx);
                assert!(
                    this.pending_new_tier2_after_unlock.is_none(),
                    "closing locked vault dialog must clear pending Tier 2 creation"
                );

                // Unlocking with a pending Tier 2 intent clears it and queues creation with after_id
                let sync = this.sync_engine_mut();
                let (cg, _) = sync.on_daemon_reconnected();
                let _ = sync.on_ws_frame(
                    cg,
                    LocalWsFrame::BuffersChanged {
                        upserted: vec![BufferDto {
                            id: "buf-1".to_string(),
                            name: "notes".to_string(),
                            position: "a0".to_string(),
                            block_count: Some(1),
                            updated_at_ms: 1,
                        }],
                        deleted_ids: vec![],
                    },
                );
                let (cg, req_seq) = sync.begin_buffer_load("buf-1".to_string());
                let _ = sync.apply_buffer_blocks(
                    cg,
                    "buf-1",
                    req_seq,
                    vec![BlockDto {
                        id: "blk-1".to_string(),
                        buffer_id: "buf-1".to_string(),
                        buffer_name: Some("notes".to_string()),
                        position: "a0".to_string(),
                        lang: "markdown".to_string(),
                        is_locked: false,
                        has_unlocked_concurrent_version: false,
                        public_hint: None,
                        head_op_ids: vec!["op-1".to_string()],
                        display_op_id: Some("op-1".to_string()),
                        has_conflict: false,
                        content: Some("hello".to_string()),
                        versions: vec![],
                        updated_at_ms: 1,
                    }],
                );
                let recovery_pk = [7u8; 32];
                let req = this
                    .vault
                    .build_init_vault_header("test-passphrase-123", &recovery_pk)
                    .expect("build header");
                this.vault.update_vault_header(VaultHeaderDto {
                    header_gen: req.header_gen,
                    blob_b64: req.blob_b64,
                    updated_at_ms: 1,
                });
                this.pending_new_tier2_after_unlock = Some(Some("blk-1".to_string()));
                this.unlock_vault_with_passphrase("test-passphrase-123", window, cx)
                    .expect("unlock vault");
                assert!(
                    this.pending_new_tier2_after_unlock.is_none(),
                    "pending Tier 2 creation must be consumed on unlock"
                );
                assert!(
                    this.pending_focus_block_id.is_some(),
                    "new Tier 2 block should be queued for focus after unlock"
                );
            });
        });

        let _ = std::fs::remove_dir_all(&dir);
    }
}
