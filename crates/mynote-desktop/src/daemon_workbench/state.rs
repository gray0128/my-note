use super::*;

pub(super) const VAULT_IDLE_AUTOLOCK_SECS: u64 = 300;
pub(super) const ALERT_BANNER_AUTO_DISMISS_SECS: u64 = 5;
pub(super) const DEBOUNCE_NORMAL_MS: u64 = 300;
pub(super) const DEBOUNCE_PASTE_MS: u64 = 50;
pub(super) const DEBOUNCE_LARGE_MS: u64 = 3500;
pub(super) const LARGE_BLOCK_BYTES: usize = 65_536;
pub(super) const READER_TOC_DOCK_MIN_WIDTH: f32 = 1020.0;
pub(super) const READER_TOC_RAIL_WIDTH: f32 = 236.0;

/// Exact block body insets in physical/CSS pixels (independent of `rem_size = 14px`).
/// Matches focused `d-ed-host` + `gpui-component` `Editor`'s internal `Size::Medium`
/// paddings (`left = 6px`, `right = 10px`, `top/bottom = 8px`) so focusing/blurring
/// prose blocks produces 0.0px horizontal and vertical shift.
pub(super) const BLOCK_BODY_PX: f32 = 16.0;
pub(super) const BLOCK_BODY_PY: f32 = 8.0;
/// Small buffer on focused editor body height so fractional-DPI border rounding
/// (e.g. Hyprland 1.25x/1.5x) never triggers a spurious internal scrollbar.
pub(super) const FOCUSED_EDITOR_BOTTOM_HEADROOM: f32 = 2.0;

pub(super) fn measure_focused_editor_body_height(ed: &gpui_kit::component::input::EditorState) -> f32 {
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
pub(super) const CARD_OUTER_CHROME_Y: f32 = 10.0;
/// Total virtual-list row height for a whole-block collapsed summary card.
pub(super) const COLLAPSED_BLOCK_CARD_HEIGHT: f32 = 48.0;
/// Sanity ceiling for measured card heights (well above any 65,536-char preview).
pub(super) const MAX_MEASURED_CARD_HEIGHT: f32 = 200_000.0;
/// Focused block header bar horizontal padding: paired with `Button::xsmall()`'s
/// `px_1()` (`3.5px` at `rem_size = 14px`), the language label sits at exact `16.0px`.
pub(super) const BLOCK_HEADER_PX: f32 = 12.5;
pub(super) const EDITOR_HOST_PROSE_PL: f32 = 10.0;
pub(super) const EDITOR_HOST_CODE_PL: f32 = 6.0;
pub(super) const EDITOR_HOST_PR: f32 = 6.0;

#[cfg(test)]
thread_local! {
    pub(super) static TEST_CARD_BOUNDS: std::cell::RefCell<HashMap<String, Bounds<Pixels>>> =
        std::cell::RefCell::new(HashMap::new());
    pub(super) static TEST_BODY_CONTENT_BOUNDS: std::cell::RefCell<HashMap<String, Bounds<Pixels>>> =
        std::cell::RefCell::new(HashMap::new());
    pub(super) static TEST_FLOW_BOUNDS: std::cell::RefCell<HashMap<String, Bounds<Pixels>>> =
        std::cell::RefCell::new(HashMap::new());
}

#[cfg(test)]
pub(super) fn attach_test_content_probe(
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
pub(super) fn attach_test_content_probe(
    el: gpui_kit::Stateful<gpui_kit::Div>,
    _key: &str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    el
}

#[cfg(test)]
pub(super) fn attach_test_card_probe(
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
pub(super) fn attach_test_card_probe(
    el: gpui_kit::Stateful<gpui_kit::Div>,
    _key: &str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    el
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct CardLayoutKey {
    pub(super) draft_rev: u64,
    pub(super) draft_len: usize,
    pub(super) lang_hash: u64,
    pub(super) view_mode_tag: u8,
    pub(super) is_focused: bool,
    pub(super) show_header_bar: bool,
    pub(super) has_status_strip: bool,
    pub(super) is_sealed_locked: bool,
    pub(super) is_collapsed: bool,
    pub(super) fold_fp: u64,
    pub(super) line_number_tag: u8,
    pub(super) conflict_fp: u64,
    pub(super) plugin_fp: u64,
    pub(super) layout_width_px: u32,
    pub(super) rem_size_x10: u32,
    pub(super) is_dark: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MeasuredCardHeight {
    pub(super) key: CardLayoutKey,
    pub(super) height_px: f32,
}

#[derive(Default)]
pub(super) struct LiveCardMeasure {
    pub(super) conflict_h: f32,
    pub(super) plugin_h: f32,
    pub(super) preview_body_h: f32,
}

pub(super) fn fnv1a_lower(s: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in s.trim().bytes() {
        hash ^= u64::from(b.to_ascii_lowercase());
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(super) fn conflict_fingerprint(conflict: &Option<ConflictState>) -> u64 {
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

#[allow(clippy::too_many_arguments)]
pub(super) fn queue_measured_card_height(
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
pub(super) enum AlertBannerSeverity {
    Warn,
    Error,
}

#[derive(Clone, Debug)]
pub(super) struct AlertBannerState {
    pub(super) code: String,
    pub(super) message: SharedString,
    pub(super) severity: AlertBannerSeverity,
    pub(super) shown_at: Instant,
    pub(super) auto_dismiss_after: Option<Duration>,
}

impl AlertBannerState {
    pub(super) fn from_effect(
        code: String,
        raw_message: String,
        details: Option<serde_json::Value>,
        locale: Locale,
    ) -> Option<Self> {
        if matches!(code.as_str(), "CLIENT_UPGRADE_REQUIRED" | "SHRED_PENDING_CONFIRM") {
            return None;
        }
        let s = t(locale);
        let severity = if matches!(code.as_str(), "DEVICE_REVOKED" | "KEY_MISSING" | "AUTH_REQUIRED") {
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

    pub(super) fn is_expired(&self) -> bool {
        self.auto_dismiss_after
            .is_some_and(|ttl| self.shown_at.elapsed() >= ttl)
    }
}

/// Live Stage B/C/D GPUI workbench connected to an isolated/local `mynote` Daemon over IPC + SEC-05 HTTP/WS,
/// hosting the shared `mynote-core` VaultSession and dedicated-thread zero-import `wasmi` Tier 2 plugins.
#[derive(Clone, Debug)]
pub(super) struct PendingPluginInvoke {
    pub(super) request_seq: u64,
    pub(super) block_id: String,
    pub(super) plugin_id: String,
    pub(super) slot: PluginSlot,
    pub(super) action_id: String,
}

#[derive(Clone, Debug)]
pub(super) struct InFlightPluginJob {
    pub(super) request_seq: u64,
    pub(super) plugin_id: String,
    pub(super) action_title: String,
    pub(super) started_at: Instant,
}

#[derive(Clone, Debug)]
pub(super) struct InlinePluginError {
    pub(super) plugin_id: String,
    pub(super) slot: PluginSlot,
    pub(super) action_id: String,
    pub(super) message: String,
    pub(super) needs_config: bool,
}

// Native GPUI workbench view backed by local `mynote` daemon.

pub(super) struct ConnectionState {
    pub(super) connected_port: Option<u16>,
    pub(super) offline_guidance: Option<SharedString>,
    pub(super) alert_banner: Option<AlertBannerState>,
    pub(super) status_note: SharedString,
    pub(super) search_hits: Vec<String>,
    pub(super) pending_offline_since: Option<Instant>,
    pub(super) pending_offline_notified: bool,
    pub(super) autostart_daemon: bool,
    pub(super) fresh_onboarding: bool,
    pub(super) blocked_ops: Vec<BlockedTier2OpDto>,
    pub(super) pending_upgrade_commit_nonce: Option<(String, Instant)>,
    pub(super) last_upgrade_poll_at: Option<Instant>,
    pub(super) last_upgrade_reconnect_at: Option<Instant>,
}

pub(super) struct DrawerState {
    pub(super) active_drawer: ActiveDrawer,
    pub(super) clipboard_drawer: ClipboardDrawerState,
    pub(super) history_panel: HistoryPanelState,
    pub(super) trash_panel: TrashPanelState,
    pub(super) devices_panel: SpaceDevicePanelState,
    pub(super) plugin_manager: PluginManagerState,
    pub(super) shares_panel: crate::workbench_panels::SharesPanelState,
}

pub(super) struct BlockEditorState {
    pub(super) id_map: HashMap<String, BlockId>,
    pub(super) reverse_id_map: HashMap<BlockId, String>,
    pub(super) next_local_id: u64,
    pub(super) view_modes: HashMap<String, BlockViewMode>,
    pub(super) focused_block_id: Option<String>,
    pub(super) pending_scroll_reset_buffer_id: Option<String>,
    pub(super) pending_focus_block_id: Option<String>,
    pub(super) pending_scroll_caret_into_view: bool,
    pub(super) stream_canvas_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    pub(super) editor_pool: EditorPool,
    pub(super) scroll_handle: VirtualListScrollHandle,
    pub(super) mermaid_cache: MermaidTextureCache,
    pub(super) security_audit: MarkdownSecurityAudit,
    pub(super) vim: VimState,
    pub(super) pending_debounces: HashMap<String, Instant>,
    pub(super) last_draft_lens: HashMap<String, usize>,
    pub(super) pending_resolve_plaintexts: HashMap<String, Zeroizing<String>>,
    pub(super) secret_nudge_block_id: Option<String>,
    pub(super) dismissed_secret_blocks: HashSet<String>,
    pub(super) collapsed_blocks: HashSet<String>,
    pub(super) folded_source_lines: HashMap<String, Vec<usize>>,
    pub(super) collapsed_md_sections: HashMap<String, BTreeSet<usize>>,
    pub(super) frontmatter_expanded_overrides: HashMap<String, bool>,
    pub(super) goal_column: Option<usize>,
}

pub(super) struct CardMeasureState {
    pub(super) last_viewport_width: f32,
    pub(super) last_rem_size_x10: u32,
    pub(super) measured_card_heights: Rc<std::cell::RefCell<HashMap<String, MeasuredCardHeight>>>,
    pub(super) pending_measured_updates: Rc<std::cell::RefCell<HashMap<String, MeasuredCardHeight>>>,
    pub(super) measured_height_notify_queued: Rc<std::cell::Cell<bool>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PendingVaultAction {
    CreateNew { after_id: Option<String> },
    LockExisting { block_id: String },
}

pub(super) struct MenuOverlayState {
    pub(super) overflow_menu_block_id: Option<String>,
    pub(super) overflow_menu_open_scroll_y: Option<Pixels>,
    pub(super) overflow_plugins_submenu_open: bool,
    pub(super) overflow_plugins_opened_by_click: bool,
    pub(super) overflow_plugin_filter_query: String,
    pub(super) overflow_plugin_selected_index: usize,
    pub(super) overflow_plugins_scroll_handle: ScrollHandle,
    pub(super) overflow_menu_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    pub(super) overflow_plugins_trigger_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    pub(super) overflow_plugins_submenu_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    pub(super) sidebar_menu_buffer_id: Option<String>,
    pub(super) new_block_menu_open: bool,
    pub(super) new_block_anchor_bounds: Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    pub(super) pending_vault_action_after_unlock: Option<PendingVaultAction>,
    pub(super) overflow_anchor_bounds: Rc<std::cell::RefCell<HashMap<String, Bounds<Pixels>>>>,
    pub(super) sidebar_anchor_bounds: Rc<std::cell::RefCell<HashMap<String, Bounds<Pixels>>>>,
}

pub(super) struct PluginExecState {
    pub(super) plugin_output_revs: HashMap<String, u64>,
    pub(super) next_plugin_output_rev: u64,
    pub(super) next_plugin_request_seq: u64,
    pub(super) tier1_plugin_outputs: HashMap<String, (String, PluginResult)>,
    pub(super) pending_plugin_invoke: HashMap<String, PendingPluginInvoke>,
    pub(super) diff_raw_overrides: HashMap<String, bool>,
    pub(super) expanded_outputs: HashMap<String, bool>,
    pub(super) last_invoked_actions: HashMap<String, (String, PluginSlot, String)>,
    pub(super) in_flight_plugins: HashMap<String, InFlightPluginJob>,
    pub(super) cancelled_plugin_reqs: HashSet<u64>,
    pub(super) plugin_errors: HashMap<String, InlinePluginError>,
    pub(super) loading_ticker_active: bool,
    pub(super) option_inputs_plugin_id: Option<String>,
    pub(super) last_synced_option_values: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReaderTocMode {
    Hidden,
    Docked,
    Popover,
}

impl ReaderTocMode {
    pub(super) fn resolve(toc_len: usize, viewport_w: f32, toc_collapsed: bool) -> Self {
        if toc_len < 2 {
            Self::Hidden
        } else if viewport_w >= READER_TOC_DOCK_MIN_WIDTH && !toc_collapsed {
            Self::Docked
        } else {
            Self::Popover
        }
    }
}

pub(super) struct FocusReaderState {
    pub(super) block_id: Option<String>,
    pub(super) active_section: usize,
    pub(super) toc_collapsed: bool,
    pub(super) frontmatter_collapsed: bool,
    pub(super) toc_popover_open: bool,
    pub(super) toc_popover_selected: Option<usize>,
    pub(super) actions_menu_open: bool,
    pub(super) pending_scroll_section: Option<usize>,
    pub(super) scroll_spy_locked_y: Option<Pixels>,
    pub(super) scrolled_past_top: bool,
    pub(super) last_observed_scroll_y: Rc<std::cell::Cell<f32>>,
    pub(super) article_scroll_handle: ScrollHandle,
    pub(super) toc_scroll_handle: ScrollHandle,
    pub(super) plugin_output: Option<(String, PluginResult)>,
}

impl FocusReaderState {
    pub(super) fn new() -> Self {
        Self {
            block_id: None,
            active_section: 0,
            toc_collapsed: false,
            frontmatter_collapsed: false,
            toc_popover_open: false,
            toc_popover_selected: None,
            actions_menu_open: false,
            pending_scroll_section: None,
            scroll_spy_locked_y: None,
            scrolled_past_top: false,
            last_observed_scroll_y: Rc::new(std::cell::Cell::new(0.0)),
            article_scroll_handle: ScrollHandle::new(),
            toc_scroll_handle: ScrollHandle::new(),
            plugin_output: None,
        }
    }

    fn reset_transient(&mut self) {
        self.active_section = 0;
        self.frontmatter_collapsed = false;
        self.toc_popover_open = false;
        self.toc_popover_selected = None;
        self.actions_menu_open = false;
        self.pending_scroll_section = None;
        self.scroll_spy_locked_y = None;
        self.scrolled_past_top = false;
        self.last_observed_scroll_y.set(0.0);
        self.article_scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.toc_scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.plugin_output = None;
    }

    pub(super) fn open(&mut self, block_id: String) {
        self.block_id = Some(block_id);
        self.toc_collapsed = false;
        self.reset_transient();
    }

    pub(super) fn close(&mut self) -> Option<String> {
        let prev = self.block_id.take();
        self.reset_transient();
        prev
    }

    pub(super) fn close_toc_popover(&mut self) {
        self.toc_popover_open = false;
        self.toc_popover_selected = None;
    }

    pub(super) fn close_actions_menu(&mut self) {
        self.actions_menu_open = false;
    }

    pub(super) fn set_toc_collapsed(&mut self, collapsed: bool) {
        self.toc_collapsed = collapsed;
        self.close_toc_popover();
        self.close_actions_menu();
    }

    pub(super) fn reset_for_buffer_switch(&mut self) {
        let _ = self.close();
    }
}

pub(super) struct ModalOverlayState {
    pub(super) active_modal: ActiveModal,
    pub(super) vault_dialog_tab: VaultDialogTab,
    pub(super) command_palette: CommandPaletteState,
    pub(super) command_palette_scroll_handle: ScrollHandle,
    pub(super) quick_capture: QuickCaptureState,
    pub(super) reader: FocusReaderState,
    pub(super) pending_jump_after_buffer_load: Option<String>,
    pub(super) recording_hotkey_slot: Option<GlobalHotkeySlot>,
    pub(super) buffer_switcher: BufferSwitcherState,
    pub(super) find_bar: FindBarState,
}

pub(super) struct WorkbenchInputs {
    pub(super) cmd_palette_input: Entity<InputState>,
    pub(super) quick_capture_input: Entity<TextareaState>,
    pub(super) default_buffer_pref_input: Entity<InputState>,
    pub(super) buffer_switcher_input: Entity<InputState>,
    pub(super) buffer_name_input: Entity<InputState>,
    pub(super) find_input: Entity<InputState>,
    pub(super) replace_input: Entity<InputState>,
    pub(super) clip_search_input: Entity<InputState>,
    pub(super) vault_new_pass_input: Entity<InputState>,
    pub(super) vault_confirm_pass_input: Entity<InputState>,
    pub(super) vault_recovery_input: Entity<InputState>,
    pub(super) vault_hint_input: Entity<InputState>,
    pub(super) device_invite_input: Entity<InputState>,
    pub(super) device_name_input: Entity<InputState>,
    pub(super) device_pairing_input: Entity<InputState>,
    pub(super) device_locator_input: Entity<InputState>,
    pub(super) device_recovery_input: Entity<InputState>,
    pub(super) plugin_search_input: Entity<InputState>,
    pub(super) overflow_plugin_filter_input: Entity<InputState>,
    pub(super) plugin_option_inputs: BTreeMap<String, Entity<InputState>>,
    pub(super) plugin_secret_inputs: BTreeMap<String, Entity<InputState>>,
}
