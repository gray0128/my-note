//! Full live GPUI scratchpad & workbench bound to local `mynote` Daemon over IPC + SEC-05 HTTP/WS,
//! hosting the shared `mynote-core` VaultSession and dedicated-thread zero-import `wasmi` Tier 2 plugins.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::base::{Align, POPUP_PRIORITY, Positioner};
use gpui_kit::component::input::{
    Enter, GutterStyle, Input, InputEvent, InputState, MoveDown, MoveUp, Position, TextareaState,
};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Placement, Sizable as _, TitleBar, VirtualListScrollHandle, WindowExt as _,
    v_virtual_list, window_border,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext, Bounds, ClipboardEntry, ClipboardItem, Context, DragMoveEvent, Entity,
    EntityInputHandler, ExternalPaths, FocusHandle, FontWeight, ImageFormat, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Render, ScrollHandle, ScrollStrategy,
    SharedString, Size, StatefulInteractiveElement, Styled, Subscription, Window, canvas, deferred, div,
    linear_color_stop, linear_gradient, point, px, relative, size, transparent_black,
};
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::format::format_snippet;
use mynote_core::plugin::{PluginResult, PluginSlot};
use zeroize::{Zeroize, Zeroizing};

use crate::actions::{
    AddSelectionToDefaultBuffer, CollapseAllBlocks, CopyFocusedBlock, CopyFocusedBlockId, CycleViewMode,
    DismissTopOverlay, ExpandAllBlocks, FindNextMatch, FindPrevMatch, FocusNextBlock, FocusPrevBlock,
    FormatFocusedBlock, MoveBlockDown, MoveBlockUp, NewBlockBelow, NewBuffer, NextBuffer, OpenDevicesDialog,
    OpenHistorySheet, OpenLanguagePicker, OpenPluginsDialog, OpenTrashSheet, PrevBuffer, SaveNow,
    SelectAllOrBuffer, SetBlockModePreview, SetBlockModeSource, SetBlockModeSplit, SwitchPaletteQuartz,
    SwitchPaletteWarm, SwitchThemeDark, SwitchThemeLight, SwitchThemeSystem, ToggleBlockSplitMode,
    ToggleBufferSwitcher, ToggleClipboardDrawer, ToggleCommandPalette, ToggleFindBar, ToggleLocale,
    ToggleQuickCapture, ToggleReaderMode, ToggleShortcutsDialog, ToggleSidebar, ToggleVaultDialog,
    ToggleVimMode, TriggerSyncNow, format_shortcut,
};
use crate::buffer_match::detect_secret_pattern_fast;
use crate::corpus::{BlockId, BlockRecord, BlockViewMode};
use crate::daemon_bridge::{BgBridge, BgCommand, BgEvent};
use crate::editor_pool::{
    DEFAULT_EDITOR_LRU_CAPACITY, EditorInitOptions, EditorPool, is_code_language, supports_source_folding,
};
use crate::i18n::{format_count, format_placeholders, t};
use crate::markdown::{
    MarkdownSecurityAudit, build_safe_markdown_view_with_palette, build_safe_markdown_view_with_piclist,
    build_safe_markdown_view_with_piclist_and_body_px,
};
use crate::markdown_sections::{
    compute_visible_sections, extract_block_summary_line, fold_lines_for_level, parse_markdown_sections,
};
use crate::mermaid::MermaidTextureCache;
use crate::platform_shell::{
    DesktopPlatformPolicy, GlobalHotkeyBinding, GlobalHotkeyError, GlobalHotkeySlot, LifecycleDecision,
    RecordKeyOutcome, ShellCommand, apply_os_global_hotkey, record_hotkey_from_keystroke,
};
use crate::plugin_view::{PluginActionCallbacks, render_inline_word_diff_lines};
use crate::prefs::{DesktopPrefs, LineNumberMode, Locale, ThemePalette, ThemePreference};
use crate::protocol::{
    BlockDto, BlockedTier2OpDto, DeviceActionCommitRequest, DeviceActionPrepareRequest, PatchBufferRequest,
    PatchClipWatchRequest, PutPluginOptionsRequest, ResolveBlockRequest, RevertBlockRequest,
    SpaceClaimRequest, SpaceCreateRequest, SpaceRecoverRequest, Tier2RekeyPayload, TrashActionCommitRequest,
    TrashActionPrepareRequest, UnlockBlockRequest,
};
use crate::sync_engine::{BlockSyncEntry, ConflictState, ExitGuard, SyncEngine};
use crate::theme::{EditorialPalette, apply_desktop_theme, tnum_features};
use crate::tier2_plugin_host::Tier2PluginOutcome;
use crate::typography::{
    COLLAPSIBLE_CHEVRON_BOX_PX, GAP_ROW_PX, LH_BODY, LH_CODE, LH_DISPLAY, LH_READER, LH_UI,
    MEASURE_READER_PROSE_PX, MEASURE_READER_WIDE_PX, SIZE_CAPTION, SIZE_DISPLAY, SIZE_MICRO, SIZE_READER,
    SIZE_UI, heading_metrics,
};
use crate::ui::{
    ActionTone, R_CARD, R_CTRL_SM, R_POPOVER, UiButton, shadow_card_focus, shadow_card_hover,
    shadow_card_rest, shadow_control, shadow_control_active, shadow_control_hover, shadow_primary_cta,
    shadow_primary_cta_active, shadow_primary_cta_hover, shadow_vault_card, ui_close_button, ui_keycap,
    ui_keycap_pill, ui_menu_item, ui_modal_surface, ui_popover_surface, ui_segmented_item,
    ui_segmented_track, ui_status_dot,
};
use crate::vault_biometric::{BiometricAvailability, BiometricBackend, default_biometric_backend};
use crate::vault_runtime::{AtomicLockOutcome, VaultRuntime, extract_existing_key_material};
use crate::vim::{VimCommand, VimMode, VimState};
use crate::word_diff::compute_inline_word_diff;
use crate::workbench_overlays::{
    ActiveModal, AppearancePopoverActions, BufferSwitcherActions, BufferSwitcherState,
    COMMAND_TOOLTIP_SHOW_DELAY, CommandPaletteAction, CommandPaletteActions, CommandPaletteState,
    FindBarActions, FindBarState, OnboardingActions, QuickCaptureActions, QuickCaptureHit, QuickCaptureState,
    SUPPORTED_LANGUAGES, VaultBlockHintMode, VaultDialogActions, VaultDialogTab,
    build_command_description_tooltip, build_command_palette_entries, render_appearance_popover,
    render_buffer_name_modal, render_buffer_switcher_modal, render_command_palette_modal,
    render_confirm_delete_buffer_modal, render_find_bar, render_floating_hud_pill,
    render_fresh_onboarding_view, render_language_picker_modal, render_quick_capture_floating_card,
    render_quick_capture_modal, render_share_block_modal, render_shortcuts_modal, render_upgrade_gate_banner,
    render_vault_block_hint_modal, render_vault_dialog,
};
use crate::workbench_panels::{
    ActiveDrawer, ClipboardDrawerState, ClipboardPanelActions, DevicesPanelActions, HistoryPanelActions,
    HistoryPanelState, PluginManagerActions, PluginManagerState, SharesManagerTab, SharesPanelState,
    SpaceDevicePanelState, TrashPanelActions, TrashPanelState, build_block_plugin_menu_groups,
    build_device_confirm_alert_dialog, build_trash_confirm_alert_dialog, build_upgrade_confirm_alert_dialog,
    filter_block_plugin_menu_groups, format_bytes, render_clipboard_panel, render_devices_panel,
    render_history_panel, render_plugin_manager_panel, render_shares_manager_panel, render_trash_panel,
};

mod bg_events;
mod blocks_and_buffers;
mod commands_and_reader;
mod drag_drop;
mod floating;
mod folding;
mod helpers;
mod input_and_capture;
mod panel_actions;
mod plugin_cards;
mod render_card_views;
mod render_cards;
mod render_chrome;
mod render_main;
mod render_modals;
mod render_reader;
mod render_reader_chrome;
mod render_reader_toc;
mod render_titlebar;
mod share_actions;
mod state;
mod vault_and_sync;

use drag_drop::{BlockDragPreview, BlockDragState};
pub use drag_drop::{
    BlockDropTarget, DraggedBlock, ResolvedBlockMove, build_drag_preview_label,
    compute_drag_edge_scroll_delta, hit_test_drag_target, resolve_block_drop,
};
use floating::{
    PastedImagePayload, classify_clipboard_for_piclist, classify_paths_for_piclist,
    current_macos_pasteboard_probe,
};
pub use floating::{QuickCaptureFloatingOutcome, QuickCaptureFloatingView, QuickExcerptHudView};
pub use helpers::format_short_block_id;
use helpers::*;
pub use plugin_cards::{
    classify_plugin_error_needs_config, ordered_overflow_submenu_actions, partition_overflow_submenu_actions,
    plugin_language_matches,
};
use render_titlebar::{FocusTitleBarProps, TitleBarProps};
use state::*;

pub struct DaemonWorkbenchView {
    data_dir: PathBuf,
    bridge: BgBridge,
    sync: SyncEngine,
    vault: VaultRuntime,
    platform_policy: DesktopPlatformPolicy,
    prefs: DesktopPrefs,
    sidebar_open: bool,
    focus_handle: FocusHandle,
    last_activity_at: Instant,
    shell_cmd_tx: Option<tokio::sync::mpsc::UnboundedSender<ShellCommand>>,
    conn: ConnectionState,
    drawers: DrawerState,
    blocks: BlockEditorState,
    drag: BlockDragState,
    measure: CardMeasureState,
    menus: MenuOverlayState,
    plugins: PluginExecState,
    overlays: ModalOverlayState,
    inputs: WorkbenchInputs,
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
                        let _ =
                            this.unlock_vault_with_passphrase_and_biometric(&pass, enable_bio, window, cx);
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
        let quick_capture_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder(s.quick_capture_placeholder)
        });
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
        let replace_input = cx.new(|cx| InputState::new(window, cx).placeholder(s.find_replace_placeholder));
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
        let vault_hint_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.block_lock_modal_hint_placeholder));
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
        let plugin_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.plugins_filter_placeholder));
        let overflow_plugin_filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(s.block_plugins_filter_placeholder));

        let mut aux_subs = Vec::new();
        aux_subs.push(cx.subscribe_in(
            &cmd_palette_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                this.note_activity();
                match event {
                    InputEvent::Change => {
                        this.overlays.command_palette.query = input.read(cx).value().to_string();
                        this.overlays.command_palette.selected_index = 0;
                        this.overlays.command_palette.clamp_selection();
                        this.overlays
                            .command_palette
                            .scroll_selected_into_view(&this.overlays.command_palette_scroll_handle);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let sel = this.overlays.command_palette.selected_index;
                        let action = this
                            .overlays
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
                        this.overlays.buffer_switcher.query = input.read(cx).value().to_string();
                        this.overlays.buffer_switcher.selected_index = 0;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let sel = this.overlays.buffer_switcher.selected_index;
                        let ranked_id = this
                            .overlays
                            .buffer_switcher
                            .rank_buffers(this.sync.buffers())
                            .get(sel)
                            .map(|(_, b)| b.id.clone());
                        if let Some(bid) = ranked_id {
                            this.overlays.active_modal = ActiveModal::None;
                            this.switch_buffer(bid, cx);
                        } else {
                            let q = this.overlays.buffer_switcher.query.trim().to_string();
                            if !q.is_empty() {
                                this.overlays.active_modal = ActiveModal::None;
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
            &vault_hint_input,
            window,
            |this, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_vault_block_hint_modal(window, cx);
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
                        this.overlays.find_bar.query = input.read(cx).value().to_string();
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
                    this.overlays.find_bar.replace_text = input.read(cx).value().to_string();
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
                    this.drawers.clipboard_drawer.search_query = q.clone();
                    this.bridge.send(BgCommand::LoadClipboard {
                        before_id: None,
                        kind: this.drawers.clipboard_drawer.filter_kind.clone(),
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
                    this.drawers.plugin_manager.search_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        aux_subs.push(cx.subscribe_in(
            &overflow_plugin_filter_input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.menus.overflow_plugin_filter_query = input.read(cx).value().to_string();
                    this.menus.overflow_plugin_selected_index = 0;
                    this.clamp_overflow_submenu_selection();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } if this.menus.overflow_plugins_submenu_open => {
                    this.execute_selected_overflow_submenu_action(window, cx);
                }
                _ => {}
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
                    InputEvent::PressEnter { secondary, .. } if *secondary => {
                        this.submit_quick_capture(true, window, cx);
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
                    if this.overlays.active_modal == ActiveModal::AppearancePopover
                        && this.overlays.recording_hotkey_slot.is_some()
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
                cx.background_executor().timer(Duration::from_millis(50)).await;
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

        let mut view = Self {
            data_dir,
            bridge,
            sync,
            vault: VaultRuntime::new(),
            platform_policy: DesktopPlatformPolicy::detect_current(),
            prefs,
            sidebar_open,
            focus_handle,
            last_activity_at: Instant::now(),
            shell_cmd_tx: None,
            conn: ConnectionState {
                connected_port: None,
                offline_guidance: None,
                alert_banner: None,
                status_note: SharedString::new_static(""),
                search_hits: Vec::new(),
                pending_offline_since: None,
                pending_offline_notified: false,
                autostart_daemon,
                fresh_onboarding: false,
                blocked_ops: Vec::new(),
                pending_upgrade_commit_nonce: None,
                last_upgrade_poll_at: None,
                last_upgrade_reconnect_at: None,
            },
            drawers: DrawerState {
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
                plugin_manager,
                shares_panel: SharesPanelState {
                    locale: init_locale,
                    ..Default::default()
                },
            },
            blocks: BlockEditorState {
                id_map: HashMap::new(),
                reverse_id_map: HashMap::new(),
                next_local_id: 1,
                view_modes: HashMap::new(),
                focused_block_id: None,
                pending_scroll_reset_buffer_id: None,
                pending_focus_block_id: None,
                pending_scroll_caret_into_view: false,
                stream_canvas_bounds: Rc::new(std::cell::RefCell::new(None)),
                editor_pool: EditorPool::new(DEFAULT_EDITOR_LRU_CAPACITY),
                scroll_handle: VirtualListScrollHandle::new(),
                mermaid_cache: MermaidTextureCache::new(),
                security_audit: MarkdownSecurityAudit::new(),
                vim,
                pending_debounces: HashMap::new(),
                last_draft_lens: HashMap::new(),
                pending_resolve_plaintexts: HashMap::new(),
                secret_nudge_block_id: None,
                dismissed_secret_blocks: HashSet::new(),
                collapsed_blocks: HashSet::new(),
                folded_source_lines: HashMap::new(),
                collapsed_md_sections: HashMap::new(),
                frontmatter_expanded_overrides: HashMap::new(),
                goal_column: None,
            },
            drag: BlockDragState::new(),
            measure: CardMeasureState {
                last_viewport_width: 1180.0,
                last_rem_size_x10: 140,
                measured_card_heights: Rc::new(std::cell::RefCell::new(HashMap::new())),
                pending_measured_updates: Rc::new(std::cell::RefCell::new(HashMap::new())),
                measured_height_notify_queued: Rc::new(std::cell::Cell::new(false)),
            },
            menus: MenuOverlayState {
                overflow_menu_block_id: None,
                overflow_menu_open_scroll_y: None,
                overflow_plugins_submenu_open: false,
                overflow_plugins_opened_by_click: false,
                overflow_plugin_filter_query: String::new(),
                overflow_plugin_selected_index: 0,
                overflow_plugins_scroll_handle: ScrollHandle::new(),
                overflow_menu_bounds: Rc::new(std::cell::RefCell::new(None)),
                overflow_plugins_trigger_bounds: Rc::new(std::cell::RefCell::new(None)),
                overflow_plugins_submenu_bounds: Rc::new(std::cell::RefCell::new(None)),
                sidebar_menu_buffer_id: None,
                new_block_menu_open: false,
                new_block_anchor_bounds: Rc::new(std::cell::RefCell::new(None)),
                pending_vault_action_after_unlock: None,
                overflow_anchor_bounds: Rc::new(std::cell::RefCell::new(HashMap::new())),
                sidebar_anchor_bounds: Rc::new(std::cell::RefCell::new(HashMap::new())),
            },
            plugins: PluginExecState {
                plugin_output_revs: HashMap::new(),
                next_plugin_output_rev: 1,
                next_plugin_request_seq: 1,
                tier1_plugin_outputs: HashMap::new(),
                pending_plugin_invoke: HashMap::new(),
                diff_raw_overrides: HashMap::new(),
                expanded_outputs: HashMap::new(),
                last_invoked_actions: HashMap::new(),
                in_flight_plugins: HashMap::new(),
                cancelled_plugin_reqs: HashSet::new(),
                plugin_errors: HashMap::new(),
                loading_ticker_active: false,
                option_inputs_plugin_id: None,
                last_synced_option_values: BTreeMap::new(),
            },
            overlays: ModalOverlayState {
                active_modal: ActiveModal::None,
                vault_dialog_tab: VaultDialogTab::UnlockOrStatus,
                command_palette: CommandPaletteState::default(),
                command_palette_scroll_handle: ScrollHandle::new(),
                quick_capture: QuickCaptureState::default(),
                reader: FocusReaderState::new(),
                pending_jump_after_buffer_load: None,
                recording_hotkey_slot: None,
                buffer_switcher: BufferSwitcherState::default(),
                find_bar: FindBarState::default(),
            },
            inputs: WorkbenchInputs {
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
                vault_hint_input,
                device_invite_input,
                device_name_input,
                device_pairing_input,
                device_locator_input,
                device_recovery_input,
                plugin_search_input,
                overflow_plugin_filter_input,
                plugin_option_inputs: BTreeMap::new(),
                plugin_secret_inputs: BTreeMap::new(),
            },
            _aux_subs: aux_subs,
            _poll_task: poll_task,
        };
        view.init_share_inputs(window, cx);
        view
    }
}

#[cfg(test)]
mod tests;
