use super::*;

impl DaemonWorkbenchView {
    pub(super) fn target_block_for_palette(&self) -> Option<&BlockSyncEntry> {
        self.blocks
            .focused_block_id
            .as_deref()
            .and_then(|id| self.sync.block(id))
            .or_else(|| self.sync.ordered_blocks().first().copied())
    }

    pub(super) fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.overlays.recording_hotkey_slot = None;
        self.dismiss_menus();
        self.overlays.reader.close_toc_popover();
        let target_entry = self.target_block_for_palette();
        let focused_lang = target_entry.map(|e| e.confirmed.lang.as_str());
        let focused_locked = target_entry.is_some_and(|e| e.is_locked());
        self.overlays.command_palette.entries = build_command_palette_entries(
            self.prefs.locale,
            focused_lang,
            focused_locked,
            !self.vault.is_locked(),
            &self.drawers.plugin_manager.catalog,
        );
        self.overlays.command_palette.query.clear();
        self.overlays.command_palette.selected_index = 0;
        self.overlays.command_palette.clamp_selection();
        self.overlays
            .command_palette_scroll_handle
            .set_offset(point(px(0.0), px(0.0)));
        self.inputs.cmd_palette_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        self.overlays.active_modal = ActiveModal::CommandPalette;
        cx.notify();
    }

    pub(super) fn open_buffer_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.overlays.recording_hotkey_slot = None;
        self.dismiss_menus();
        self.overlays.reader.close_toc_popover();
        self.overlays.buffer_switcher.query.clear();
        let active_id = self.sync.active_buffer_id().map(str::to_string);
        let ranked = self.overlays.buffer_switcher.rank_buffers(self.sync.buffers());
        self.overlays.buffer_switcher.selected_index = active_id
            .as_deref()
            .and_then(|aid| ranked.iter().position(|(_, b)| b.id == aid))
            .unwrap_or(0);
        self.inputs.buffer_switcher_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        self.overlays.active_modal = ActiveModal::BufferSwitcher;
        cx.notify();
    }

    pub(super) fn restore_editor_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_reader_open() {
            self.focus_handle.focus(window, cx);
            return;
        }
        if let Some(bid) = self.blocks.focused_block_id.clone() {
            if self
                .sync
                .block(&bid)
                .is_some_and(|e| self.effective_view_mode(e) == BlockViewMode::Preview)
            {
                self.focus_handle.focus(window, cx);
                return;
            }
            if let Some(&lid) = self.blocks.id_map.get(&bid)
                && let Some(ed) = self.blocks.editor_pool.get(lid).cloned()
            {
                ed.update(cx, |st, cx| st.focus(window, cx));
                return;
            }
        }
        self.focus_handle.focus(window, cx);
    }

    pub(super) fn sync_plugin_option_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_plugin_option_inputs_preserving_drafts(true, window, cx);
    }

    pub(super) fn execute_command_palette_action(
        &mut self,
        act: CommandPaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.active_modal = ActiveModal::None;
        match act {
            CommandPaletteAction::NewBlock => self.create_new_block(cx),
            CommandPaletteAction::NewBuffer => self.open_new_buffer_modal(window, cx),
            CommandPaletteAction::OpenBufferSwitcher => self.open_buffer_switcher(window, cx),
            CommandPaletteAction::ToggleFindBar => self.toggle_find_bar_action(window, cx),
            CommandPaletteAction::ToggleSidebar => {
                if self.is_reader_open() {
                    self.toggle_reader_toc(cx);
                } else {
                    self.sidebar_open = !self.sidebar_open;
                    self.prefs.sidebar_collapsed = !self.sidebar_open;
                    self.prefs.save();
                }
            }
            CommandPaletteAction::ToggleClipboard => self.open_drawer(ActiveDrawer::Clipboard, cx),
            CommandPaletteAction::OpenHistory => self.open_drawer(ActiveDrawer::History, cx),
            CommandPaletteAction::OpenTrash => self.open_drawer(ActiveDrawer::Trash, cx),
            CommandPaletteAction::OpenDevices => self.open_drawer(ActiveDrawer::DevicesAndSpace, cx),
            CommandPaletteAction::OpenPlugins => self.open_plugins_modal(cx),
            CommandPaletteAction::ShareFocusedBlock => {
                if let Some(bid) = self.blocks.focused_block_id.clone() {
                    self.open_share_block_modal(bid, cx);
                }
            }
            CommandPaletteAction::OpenSharesManager => {
                self.open_shares_manager_modal(SharesManagerTab::Links, cx);
            }
            CommandPaletteAction::OpenShortcuts => {
                self.overlays.active_modal = ActiveModal::Shortcuts;
            }
            CommandPaletteAction::ToggleVault => {
                if !self.vault.is_locked() {
                    let _ = self.hide_or_lock_atomic(window, cx);
                } else {
                    self.open_vault_panel(window, cx);
                }
            }
            CommandPaletteAction::FormatFocusedBlock => {
                if let Some(bid) = self.blocks.focused_block_id.clone() {
                    self.format_any_block_in_memory(&bid, window, cx);
                }
            }
            CommandPaletteAction::CopyFocusedBlock => {
                if let Some(bid) = self.blocks.focused_block_id.clone()
                    && let Some(entry) = self.sync.block(&bid)
                    && !(entry.is_locked() && self.vault.is_locked())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(entry.draft_text.clone()));
                    self.push_toast(t(self.prefs.locale).block_toast_copied, window, cx);
                }
            }
            CommandPaletteAction::CopyFocusedBlockId => {
                if let Some(bid) = self
                    .target_block_id_for_copy_id()
                    .or_else(|| self.target_block_for_palette().map(|e| e.confirmed.id.clone()))
                {
                    self.copy_block_id_to_clipboard(&bid, window, cx);
                }
            }
            CommandPaletteAction::CycleViewMode => {
                self.set_or_cycle_focused_block_view_mode(None, false, window, cx);
            }
            CommandPaletteAction::ToggleBlockSplitMode => {
                self.set_or_cycle_focused_block_view_mode(None, true, window, cx);
            }
            CommandPaletteAction::SetBlockModeSource => {
                self.set_or_cycle_focused_block_view_mode(Some(BlockViewMode::Source), false, window, cx);
            }
            CommandPaletteAction::SetBlockModeSplit => {
                self.set_or_cycle_focused_block_view_mode(Some(BlockViewMode::Split), false, window, cx);
            }
            CommandPaletteAction::SetBlockModePreview => {
                self.set_or_cycle_focused_block_view_mode(Some(BlockViewMode::Preview), false, window, cx);
            }
            CommandPaletteAction::CycleLineNumbers => {
                let next = self.prefs.line_numbers.cycle();
                self.apply_line_numbers_pref(next, window, cx);
            }
            CommandPaletteAction::ToggleCollapseBlock => {
                if let Some(bid) = self.target_block_for_palette().map(|e| e.confirmed.id.clone()) {
                    self.toggle_block_collapsed(&bid, window, cx);
                }
            }
            CommandPaletteAction::CollapseAllBlocks => {
                if self.is_reader_open() {
                    self.close_reader_mode();
                }
                self.collapse_all_blocks(window, cx);
            }
            CommandPaletteAction::ExpandAllBlocks => {
                if self.is_reader_open() {
                    self.close_reader_mode();
                }
                self.expand_all_blocks(window, cx);
            }
            CommandPaletteAction::FoldAllBlock => {
                if let Some(bid) = self.target_block_for_palette().map(|e| e.confirmed.id.clone()) {
                    self.fold_all_in_block(&bid, cx);
                }
            }
            CommandPaletteAction::UnfoldAllBlock => {
                if let Some(bid) = self.target_block_for_palette().map(|e| e.confirmed.id.clone()) {
                    self.unfold_all_in_block(&bid, cx);
                }
            }
            CommandPaletteAction::FoldBlockLevel(level) => {
                if let Some(bid) = self.target_block_for_palette().map(|e| e.confirmed.id.clone()) {
                    self.fold_block_at_level(&bid, level, cx);
                }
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
                if let Some(bid) = self.blocks.focused_block_id.clone() {
                    self.overlays.active_modal = ActiveModal::LanguagePicker { block_id: bid };
                }
            }
            CommandPaletteAction::MoveBlockToBuffer => {
                if self.sync.buffers().len() > 1
                    && let Some(bid) = self.blocks.focused_block_id.clone()
                {
                    self.overlays.active_modal = ActiveModal::MoveBlockToBuffer { block_id: bid };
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
                self.blocks.vim.set_enabled(next);
            }
            CommandPaletteAction::InvokePlugin {
                plugin_id,
                slot,
                action_id,
                requires_vault,
            } => {
                let target_bid = self.target_block_for_palette().map(|e| e.confirmed.id.clone());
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
                    let req_seq = self.next_plugin_req_seq();
                    self.bridge.send(BgCommand::InvokeTier1Plugin {
                        req_seq,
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
    pub(super) fn invoke_plugin_for_block(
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
        if self.plugins.in_flight_plugins.contains_key(block_id) {
            let msg = if matches!(self.prefs.locale, Locale::ZhCn) {
                "当前块已有插件正在执行，请稍候或先取消。"
            } else {
                "A plugin is already running on this block. Wait or cancel it first."
            };
            self.push_toast(msg, window, cx);
            return;
        }
        if entry.is_locked() && self.vault.is_locked() {
            self.open_vault_panel(window, cx);
            return;
        }

        let req_seq = self.next_plugin_req_seq();
        let action_title = self.localized_action_title_for(plugin_id, slot, action_id);
        self.plugins.plugin_errors.remove(block_id);
        self.plugins.last_invoked_actions.insert(
            block_id.to_string(),
            (plugin_id.to_string(), slot, action_id.to_string()),
        );
        self.plugins.in_flight_plugins.insert(
            block_id.to_string(),
            InFlightPluginJob {
                request_seq: req_seq,
                plugin_id: plugin_id.to_string(),
                action_title,
                started_at: Instant::now(),
            },
        );
        self.bump_plugin_output_rev(block_id);
        self.ensure_plugin_loading_ticker(window, cx);

        if entry.is_locked() {
            if let Err(err) =
                self.run_tier2_plugin_on_block_with_seq(req_seq, block_id, plugin_id, slot, action_id, cx)
            {
                self.plugins.in_flight_plugins.remove(block_id);
                let msg = err.message().to_string();
                let needs_config = classify_plugin_error_needs_config(&msg);
                self.plugins.plugin_errors.insert(
                    block_id.to_string(),
                    InlinePluginError {
                        plugin_id: plugin_id.to_string(),
                        slot,
                        action_id: action_id.to_string(),
                        message: msg,
                        needs_config,
                    },
                );
                self.bump_plugin_output_rev(block_id);
            }
        } else {
            if entry.is_dirty() && entry.in_flight.is_none() {
                self.blocks.pending_debounces.remove(block_id);
                self.dispatch_save_for_block(block_id);
            }
            let after_flush = self.sync.block(block_id).cloned().unwrap_or(entry);
            if after_flush.in_flight.is_some() {
                self.plugins.pending_plugin_invoke.insert(
                    block_id.to_string(),
                    PendingPluginInvoke {
                        request_seq: req_seq,
                        block_id: block_id.to_string(),
                        plugin_id: plugin_id.to_string(),
                        slot,
                        action_id: action_id.to_string(),
                    },
                );
                cx.notify();
                return;
            }
            self.bridge.send(BgCommand::InvokeTier1Plugin {
                req_seq,
                plugin_id: plugin_id.to_string(),
                block_id: Some(block_id.to_string()),
                slot,
                action: action_id.to_string(),
                content: Some(after_flush.draft_text),
                lang: Some(after_flush.confirmed.lang),
                expected_heads: after_flush.confirmed.head_op_ids,
            });
            cx.notify();
        }
    }

    pub(super) fn apply_theme_pref(
        &mut self,
        pref: ThemePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prefs.theme = pref;
        self.prefs.save();
        apply_desktop_theme(pref, self.prefs.palette, Some(window), cx);
        cx.notify();
    }

    pub(super) fn apply_palette_pref(
        &mut self,
        palette: ThemePalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prefs.palette = palette;
        self.prefs.save();
        apply_desktop_theme(self.prefs.theme, palette, Some(window), cx);
        cx.notify();
    }

    pub(super) fn apply_locale_pref(&mut self, locale: Locale, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.locale = locale;
        self.prefs.save();
        self.bridge.set_locale(locale);
        #[cfg(target_os = "macos")]
        crate::macos_shell::set_tray_locale(locale);
        self.drawers.clipboard_drawer.locale = locale;
        self.drawers.history_panel.locale = locale;
        self.drawers.trash_panel.locale = locale;
        self.drawers.devices_panel.locale = locale;
        self.drawers.plugin_manager.locale = locale;
        let s = t(locale);
        self.bridge.vault_passphrase_input.update(cx, |st, cx| {
            st.set_placeholder(s.vault_pass_placeholder, window, cx)
        });
        self.inputs.cmd_palette_input.update(cx, |st, cx| {
            st.set_placeholder(s.cmd_filter_placeholder, window, cx)
        });
        self.inputs.quick_capture_input.update(cx, |st, cx| {
            st.set_placeholder(s.quick_capture_placeholder, window, cx)
        });
        self.inputs.default_buffer_pref_input.update(cx, |st, cx| {
            st.set_placeholder(s.prefs_default_buffer_placeholder, window, cx)
        });
        self.inputs.buffer_switcher_input.update(cx, |st, cx| {
            st.set_placeholder(s.sidebar_filter_placeholder, window, cx)
        });
        self.inputs.buffer_name_input.update(cx, |st, cx| {
            st.set_placeholder(s.sidebar_new_placeholder, window, cx)
        });
        self.inputs
            .find_input
            .update(cx, |st, cx| st.set_placeholder(s.find_placeholder, window, cx));
        self.inputs.replace_input.update(cx, |st, cx| {
            st.set_placeholder(s.find_replace_placeholder, window, cx)
        });
        self.inputs.clip_search_input.update(cx, |st, cx| {
            st.set_placeholder(s.clip_search_placeholder, window, cx)
        });
        self.inputs.vault_new_pass_input.update(cx, |st, cx| {
            st.set_placeholder(s.vault_new_pass_label, window, cx)
        });
        self.inputs.vault_confirm_pass_input.update(cx, |st, cx| {
            st.set_placeholder(s.vault_confirm_pass_label, window, cx)
        });
        self.inputs.vault_recovery_input.update(cx, |st, cx| {
            st.set_placeholder(s.vault_words_placeholder, window, cx)
        });
        self.inputs.vault_hint_input.update(cx, |st, cx| {
            st.set_placeholder(s.block_lock_modal_hint_placeholder, window, cx)
        });
        self.inputs.device_invite_input.update(cx, |st, cx| {
            st.set_placeholder(s.onboard_invite_placeholder, window, cx)
        });
        self.inputs.device_name_input.update(cx, |st, cx| {
            st.set_placeholder(s.devices_name_placeholder, window, cx)
        });
        self.inputs.device_pairing_input.update(cx, |st, cx| {
            st.set_placeholder(s.onboard_pair_placeholder, window, cx)
        });
        self.inputs.device_locator_input.update(cx, |st, cx| {
            st.set_placeholder(s.onboard_locator_placeholder, window, cx)
        });
        self.inputs.device_recovery_input.update(cx, |st, cx| {
            st.set_placeholder(s.onboard_words_placeholder, window, cx)
        });
        self.inputs.plugin_search_input.update(cx, |st, cx| {
            st.set_placeholder(s.plugins_filter_placeholder, window, cx)
        });
        self.inputs.overflow_plugin_filter_input.update(cx, |st, cx| {
            st.set_placeholder(s.block_plugins_filter_placeholder, window, cx)
        });
        self.sync_plugin_option_inputs(window, cx);
        self.blocks
            .editor_pool
            .set_all_placeholders(block_editor_placeholder(locale), window, cx);
        cx.notify();
    }

    pub(super) fn toggle_find_bar_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menus();
        self.overlays.reader.close_toc_popover();
        if !self.overlays.find_bar.open {
            self.overlays.find_bar.open = true;
            self.recompute_find_matches();
        }
        self.inputs.find_input.update(cx, |state, cx| {
            state.focus(window, cx);
            let len = state.value().len();
            if len > 0 {
                state.set_selections(vec![(0..len, false)], cx);
            }
        });
        cx.notify();
    }

    pub(super) fn open_new_buffer_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_overflow_menu_state();
        self.menus.sidebar_menu_buffer_id = None;
        self.inputs.buffer_name_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        self.overlays.active_modal = ActiveModal::NewBuffer;
        cx.notify();
    }

    pub(super) fn submit_buffer_name_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let val = self.inputs.buffer_name_input.read(cx).value().trim().to_string();
        if val.is_empty() {
            return;
        }
        match &self.overlays.active_modal {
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
        self.overlays.active_modal = ActiveModal::None;
        let _ = window;
        cx.notify();
    }

    pub(super) fn open_plugins_modal(&mut self, cx: &mut Context<Self>) {
        self.overlays.recording_hotkey_slot = None;
        self.dismiss_menus();
        self.overlays.reader.close_toc_popover();
        self.drawers.plugin_manager.error_message = None;
        self.drawers.plugin_manager.status_message = None;
        self.overlays.active_modal = ActiveModal::PluginsManager;
        self.bridge.send(BgCommand::LoadPluginCatalog);
        cx.notify();
    }

    pub fn recording_hotkey_slot(&self) -> Option<GlobalHotkeySlot> {
        self.overlays.recording_hotkey_slot
    }

    pub fn begin_or_toggle_hotkey_recording(
        &mut self,
        slot: GlobalHotkeySlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        if self.overlays.recording_hotkey_slot == Some(slot) {
            self.overlays.recording_hotkey_slot = None;
        } else {
            self.overlays.recording_hotkey_slot = Some(slot);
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
        self.overlays.recording_hotkey_slot = None;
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
        let Some(slot) = self.overlays.recording_hotkey_slot else {
            return;
        };
        let s = t(self.prefs.locale);
        match record_hotkey_from_keystroke(ks) {
            RecordKeyOutcome::IgnoreModifierOnly => {}
            RecordKeyOutcome::Cancel => {
                self.overlays.recording_hotkey_slot = None;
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
                let _ = self.set_global_hotkey_binding(slot, GlobalHotkeyBinding::Disabled, window, cx);
            }
            RecordKeyOutcome::Recorded(binding) => {
                let _ = self.set_global_hotkey_binding(slot, binding, window, cx);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Features 1-4: Tier-1 View Modes, Focus Reader, Quick Capture & Excerpt
    // -----------------------------------------------------------------------

    pub(super) fn set_or_cycle_focused_block_view_mode(
        &mut self,
        explicit_mode: Option<BlockViewMode>,
        toggle_split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dismissed = self.dismiss_menus();
        let Some(bid) = self.blocks.focused_block_id.clone().or_else(|| {
            let first = self
                .sync
                .ordered_blocks()
                .into_iter()
                .find(|e| !e.is_locked() && supports_rich_view_mode(&e.confirmed.lang))
                .map(|e| e.confirmed.id.clone());
            if let Some(ref id) = first {
                self.blocks.focused_block_id = Some(id.clone());
            }
            first
        }) else {
            if dismissed {
                cx.notify();
            }
            return;
        };

        // Guard active IME preedit composition so switching view modes never corrupts CJK input.
        if let Some(&lid) = self.blocks.id_map.get(&bid)
            && let Some(editor) = self.blocks.editor_pool.get(lid)
            && editor.read(cx).is_composing()
        {
            return;
        }

        let Some(entry) = self.sync.block(&bid) else {
            if dismissed {
                cx.notify();
            }
            return;
        };

        // Hard Tier-1-only constraint: refuse Vault blocks (locked or unlocked in memory).
        if entry.is_locked() {
            self.push_toast(t(self.prefs.locale).block_mode_standard_only_toast, window, cx);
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

        let cur = *self.blocks.view_modes.get(&bid).unwrap_or(&BlockViewMode::Source);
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

        if self.blocks.pending_debounces.remove(&bid).is_some() {
            self.dispatch_save_for_block(&bid);
        }

        self.blocks.view_modes.insert(bid.clone(), next);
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
        self.overlays.reader.block_id.as_deref()
    }

    pub fn reader_active_section(&self) -> usize {
        self.overlays.reader.active_section
    }

    pub fn reader_toc_collapsed(&self) -> bool {
        self.overlays.reader.toc_collapsed
    }

    pub fn reader_toc_popover_open(&self) -> bool {
        self.overlays.reader.toc_popover_open
    }

    pub fn reader_actions_menu_open(&self) -> bool {
        self.overlays.reader.actions_menu_open
    }

    pub fn reader_scroll_offset_y(&self) -> f32 {
        f32::from(self.overlays.reader.article_scroll_handle.offset().y)
    }

    pub(super) fn is_reader_open(&self) -> bool {
        self.overlays
            .reader
            .block_id
            .as_deref()
            .and_then(|bid| self.sync.block(bid))
            .is_some_and(|entry| !entry.is_locked())
    }

    pub(super) fn close_reader_mode(&mut self) {
        let was_open = self.overlays.reader.close().is_some();
        if was_open && self.overlays.find_bar.open {
            self.recompute_find_matches();
        }
    }

    pub fn open_reader_for_block(&mut self, block_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menus();
        let Some(entry) = self.sync.block(block_id) else {
            return;
        };
        if entry.is_locked() {
            self.push_toast(t(self.prefs.locale).reader_vault_redacted_card, window, cx);
            return;
        }
        self.flush_dirty_blocks();
        if self.blocks.vim.enabled {
            self.blocks.vim.mode = VimMode::Normal;
        }
        self.overlays.find_bar.open = false;
        self.drawers.active_drawer = ActiveDrawer::None;
        self.blocks.focused_block_id = Some(block_id.to_string());
        self.overlays.reader.open(block_id.to_string());
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub fn toggle_reader_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menus();
        if let Some(prev_bid) = self.overlays.reader.close() {
            if self.overlays.find_bar.open {
                self.recompute_find_matches();
            }
            self.blocks.focused_block_id = Some(prev_bid);
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        if let Some(bid) = self.blocks.focused_block_id.clone()
            && let Some(entry) = self.sync.block(&bid)
        {
            if entry.is_locked() {
                self.push_toast(t(self.prefs.locale).reader_vault_redacted_card, window, cx);
                return;
            }
            self.open_reader_for_block(&bid, window, cx);
            return;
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

    pub(super) fn exit_reader_and_edit_block(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_reader_mode();
        if self.blocks.view_modes.get(block_id) == Some(&BlockViewMode::Preview) {
            self.blocks.view_modes.remove(block_id);
        }
        self.scroll_to_block(block_id);
        let _ = self.focus_block(block_id, window, cx);
        cx.notify();
    }

    pub(super) fn project_reader_entry(entry: &BlockSyncEntry) -> crate::reader_capture::ReaderProjection {
        // SECURITY HARD INVARIANT: never read `draft_text` for Tier 2 (`entry.is_locked()`) blocks.
        let is_tier2 = entry.is_locked();
        crate::reader_capture::reader_mode_helpers::project_single_block(
            crate::reader_capture::ReaderBlockInput {
                block_id: entry.confirmed.id.as_str(),
                lang: entry.confirmed.lang.as_str(),
                is_tier2,
                content: if is_tier2 { "" } else { entry.draft_text.as_str() },
            },
        )
    }

    fn active_reader_projection(&self) -> Option<crate::reader_capture::ReaderProjection> {
        let bid = self.overlays.reader.block_id.as_deref()?;
        let entry = self.sync.block(bid)?;
        (!entry.is_locked()).then(|| Self::project_reader_entry(entry))
    }

    pub(super) fn is_reader_toc_popover_visible(&self) -> bool {
        if !self.overlays.reader.toc_popover_open {
            return false;
        }
        let Some(projection) = self.active_reader_projection() else {
            return false;
        };
        ReaderTocMode::resolve(
            projection.toc.len(),
            self.measure.last_viewport_width,
            self.overlays.reader.toc_collapsed,
        ) == ReaderTocMode::Popover
    }

    pub(super) fn scroll_reader_to_section(
        &mut self,
        target_section: usize,
        toc_entries: &[crate::reader_capture::TocEntry],
        has_plugin_output: bool,
        close_popover: bool,
        cx: &mut Context<Self>,
    ) {
        self.overlays.reader.active_section = target_section;
        if close_popover {
            self.overlays.reader.close_toc_popover();
        }
        self.overlays.reader.close_actions_menu();
        let has_article_header = self.active_reader_projection().is_some_and(|proj| {
            render_reader::reader_has_article_header(&proj.segments, proj.has_tier2_blocks)
        });
        let child_ix = render_reader::reader_segment_child_offset(has_article_header, has_plugin_output)
            + target_section;
        let handle = &self.overlays.reader.article_scroll_handle;
        let bounds = handle.bounds();
        if bounds.size.height > px(1.0)
            && let Some(item_bounds) = handle.bounds_for_item(child_ix)
        {
            let target_y = render_reader::resolve_toc_target_scroll_y(
                f32::from(bounds.top()),
                f32::from(item_bounds.top()),
                f32::from(handle.max_offset().y),
                target_section == 0,
            );
            handle.set_offset(point(px(0.0), px(target_y)));
            self.overlays.reader.last_observed_scroll_y.set(target_y);
            self.overlays.reader.scroll_spy_locked_y = Some(px(target_y));
            self.overlays.reader.scrolled_past_top = target_y < -24.0;
            self.overlays.reader.pending_scroll_section = None;
        } else {
            self.overlays.reader.pending_scroll_section = Some(target_section);
        }
        if let Some(toc_ix) = toc_entries.iter().position(|e| e.block_idx == target_section) {
            self.overlays.reader.toc_scroll_handle.scroll_to_item(toc_ix);
        }
        cx.notify();
    }

    pub(super) fn scroll_reader_to_top(
        &mut self,
        first_toc_section: usize,
        close_popover: bool,
        cx: &mut Context<Self>,
    ) {
        self.overlays.reader.active_section = first_toc_section;
        if close_popover {
            self.overlays.reader.close_toc_popover();
        }
        self.overlays.reader.pending_scroll_section = None;
        self.overlays.reader.scroll_spy_locked_y = None;
        self.overlays.reader.scrolled_past_top = false;
        self.overlays.reader.last_observed_scroll_y.set(0.0);
        self.overlays
            .reader
            .article_scroll_handle
            .set_offset(point(px(0.0), px(0.0)));
        self.overlays.reader.toc_scroll_handle.scroll_to_item(0);
        cx.notify();
    }

    pub(super) fn toggle_reader_toc(&mut self, cx: &mut Context<Self>) {
        self.overlays.reader.close_actions_menu();
        let Some(projection) = self.active_reader_projection() else {
            return;
        };
        if projection.toc.len() < 2 {
            return;
        }
        if self.measure.last_viewport_width >= READER_TOC_DOCK_MIN_WIDTH {
            let next_collapsed = !self.overlays.reader.toc_collapsed;
            self.overlays.reader.set_toc_collapsed(next_collapsed);
        } else if self.overlays.reader.toc_popover_open {
            self.overlays.reader.close_toc_popover();
        } else {
            let active_pos = projection
                .toc
                .iter()
                .position(|e| e.block_idx == self.overlays.reader.active_section)
                .unwrap_or(0);
            self.overlays.reader.toc_popover_open = true;
            self.overlays.reader.toc_popover_selected = Some(active_pos);
            self.overlays.reader.toc_scroll_handle.scroll_to_item(active_pos);
        }
        cx.notify();
    }

    pub(super) fn step_reader_toc_section(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(projection) = self.active_reader_projection() else {
            return;
        };
        let Some(next_sec) =
            render_reader::step_toc_section(&projection.toc, self.overlays.reader.active_section, delta)
        else {
            return;
        };
        let has_plugin = self.overlays.reader.plugin_output.is_some();
        self.scroll_reader_to_section(next_sec, &projection.toc, has_plugin, false, cx);
    }

    pub(super) fn step_reader_adjacent_block(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cur_id) = self.overlays.reader.block_id.clone() else {
            return;
        };
        let unlocked_ids: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| !e.is_locked())
            .map(|e| e.confirmed.id.clone())
            .collect();
        let Some(pos) = unlocked_ids.iter().position(|id| id == &cur_id) else {
            return;
        };
        let next_pos =
            (pos as isize + delta).clamp(0, (unlocked_ids.len().saturating_sub(1)) as isize) as usize;
        if next_pos != pos {
            self.open_reader_for_block(&unlocked_ids[next_pos], window, cx);
        }
    }

    pub(super) fn handle_reader_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_reader_open()
            || self.overlays.active_modal != ActiveModal::None
            || self.overlays.find_bar.open
            || self.drawers.active_drawer != ActiveDrawer::None
        {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let m = &event.keystroke.modifiers;

        if self.is_reader_toc_popover_visible()
            && let Some(projection) = self.active_reader_projection()
            && !projection.toc.is_empty()
        {
            let total = projection.toc.len();
            let cur_pos = self.overlays.reader.toc_popover_selected.unwrap_or_else(|| {
                projection
                    .toc
                    .iter()
                    .position(|e| e.block_idx == self.overlays.reader.active_section)
                    .unwrap_or(0)
            });
            match key {
                "down" => {
                    let next = (cur_pos + 1) % total;
                    self.overlays.reader.toc_popover_selected = Some(next);
                    self.overlays.reader.toc_scroll_handle.scroll_to_item(next);
                    cx.notify();
                    return true;
                }
                "up" => {
                    let next = if cur_pos == 0 { total - 1 } else { cur_pos - 1 };
                    self.overlays.reader.toc_popover_selected = Some(next);
                    self.overlays.reader.toc_scroll_handle.scroll_to_item(next);
                    cx.notify();
                    return true;
                }
                "enter" => {
                    let target = projection.toc[cur_pos.min(total - 1)].block_idx;
                    let has_plugin = self.overlays.reader.plugin_output.is_some();
                    self.scroll_reader_to_section(target, &projection.toc, has_plugin, true, cx);
                    return true;
                }
                _ => {}
            }
        }

        if !m.platform && !m.control && !m.alt {
            match key {
                "o" if !m.shift => {
                    self.toggle_reader_toc(cx);
                    return true;
                }
                "e" if !m.shift && !self.overlays.reader.actions_menu_open => {
                    if let Some(bid) = self.overlays.reader.block_id.clone() {
                        self.exit_reader_and_edit_block(&bid, window, cx);
                        return true;
                    }
                }
                "[" => {
                    self.step_reader_toc_section(-1, cx);
                    return true;
                }
                "]" => {
                    self.step_reader_toc_section(1, cx);
                    return true;
                }
                _ => {}
            }
        }
        false
    }
}
