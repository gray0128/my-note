use super::*;

impl DaemonWorkbenchView {
    pub(super) fn note_activity(&mut self) {
        self.last_activity_at = Instant::now();
    }

    pub(super) fn push_toast(&mut self, msg: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) {
        let s = msg.into();
        self.conn.status_note = SharedString::from(s.clone());
        if window.root::<gpui_kit::base::Root>().is_some() {
            window.push_notification(Notification::info(s), cx);
        }
    }

    pub(super) fn push_typed_toast(
        &mut self,
        tone: crate::platform_shell::HudTone,
        msg: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::platform_shell::HudTone;
        let s = msg.into();
        self.conn.status_note = SharedString::from(s.clone());
        if window.root::<gpui_kit::base::Root>().is_some() {
            let note = match tone {
                HudTone::Success => Notification::success(s),
                HudTone::Warning => Notification::warning(s),
                HudTone::Error => Notification::error(s),
            };
            window.push_notification(note, cx);
        }
    }

    pub(super) fn is_main_window_visible_and_active(window: &Window) -> bool {
        #[cfg(target_os = "macos")]
        {
            crate::macos_shell::is_ns_window_visible_and_active(window)
        }
        #[cfg(not(target_os = "macos"))]
        {
            window.is_window_active()
        }
    }

    pub(super) fn deliver_excerpt_feedback(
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
            self.conn.status_note = SharedString::from(message.clone());
            if let Some(tx) = self.shell_cmd_tx.as_ref() {
                let _ = tx.send(ShellCommand::ShowFloatingHud { tone, message });
            }
        } else {
            self.push_typed_toast(tone, message, window, cx);
        }
        cx.notify();
    }

    pub fn is_fresh_onboarding(&self) -> bool {
        self.conn.fresh_onboarding
    }

    pub fn ensure_connected_on_activate(&mut self, cx: &mut Context<Self>) {
        if self.conn.connected_port.is_none() {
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
                if self.drawers.active_drawer != ActiveDrawer::Clipboard {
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
        self.blocks
            .view_modes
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
        self.drawers.active_drawer
    }

    pub fn clipboard_drawer(&self) -> &ClipboardDrawerState {
        &self.drawers.clipboard_drawer
    }

    pub fn clipboard_drawer_mut(&mut self) -> &mut ClipboardDrawerState {
        &mut self.drawers.clipboard_drawer
    }

    pub fn history_panel(&self) -> &HistoryPanelState {
        &self.drawers.history_panel
    }

    pub fn history_panel_mut(&mut self) -> &mut HistoryPanelState {
        &mut self.drawers.history_panel
    }

    pub fn trash_panel(&self) -> &TrashPanelState {
        &self.drawers.trash_panel
    }

    pub fn trash_panel_mut(&mut self) -> &mut TrashPanelState {
        &mut self.drawers.trash_panel
    }

    pub fn devices_panel(&self) -> &SpaceDevicePanelState {
        &self.drawers.devices_panel
    }

    pub fn devices_panel_mut(&mut self) -> &mut SpaceDevicePanelState {
        &mut self.drawers.devices_panel
    }

    pub fn active_modal(&self) -> &ActiveModal {
        &self.overlays.active_modal
    }

    pub fn open_appearance_popover(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        self.clear_overflow_menu_state();
        self.menus.sidebar_menu_buffer_id = None;
        self.overlays.recording_hotkey_slot = None;
        self.overlays.active_modal = ActiveModal::AppearancePopover;
        cx.notify();
    }

    pub fn prefs(&self) -> &DesktopPrefs {
        &self.prefs
    }

    pub fn set_shell_command_sender(&mut self, tx: tokio::sync::mpsc::UnboundedSender<ShellCommand>) {
        self.shell_cmd_tx = Some(tx);
    }

    pub fn quick_capture_state(&self) -> &QuickCaptureState {
        &self.overlays.quick_capture
    }

    pub fn reset_quick_capture_state(&mut self, cx: &mut Context<Self>) {
        self.overlays.quick_capture.scrub();
        cx.notify();
    }

    pub fn set_quick_capture_query(&mut self, raw: String, cx: &mut Context<Self>) {
        self.note_activity();
        self.on_quick_capture_query_changed(raw, cx);
    }

    pub fn quick_capture_has_selected_hit(&self) -> bool {
        let Some(sel) = self.overlays.quick_capture.selected_hit_index else {
            return false;
        };
        sel < self.overlays.quick_capture.visible_hits().len()
    }

    pub fn quick_capture_can_step_down(&self, at_bottom_line: bool) -> bool {
        let has_hits = !self.overlays.quick_capture.visible_hits().is_empty();
        has_hits && (self.overlays.quick_capture.selected_hit_index.is_some() || at_bottom_line)
    }

    pub fn move_quick_capture_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.overlays.quick_capture.move_hit_selection(delta);
        cx.notify();
    }

    pub fn execute_quick_capture_from_floating(
        &mut self,
        force_append: bool,
        switch_and_focus: bool,
        cx: &mut Context<Self>,
    ) -> Option<QuickCaptureFloatingOutcome> {
        let query = self.overlays.quick_capture.query.clone();
        let payload = crate::reader_capture::parse_quick_capture_input(&query)?;
        let hits = self.overlays.quick_capture.visible_hits();
        if !force_append
            && !payload.force_capture
            && let Some(sel) = self.overlays.quick_capture.selected_hit_index
            && let Some(target) = hits.get(sel).cloned()
        {
            self.overlays.quick_capture.scrub();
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
        self.overlays.quick_capture.scrub();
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
        self.menus.sidebar_menu_buffer_id = None;
        if drawer == ActiveDrawer::DevicesAndSpace {
            // Devices & Sync is a centered Modal (matching Web), not a narrow right drawer.
            if self.overlays.active_modal == ActiveModal::DevicesAndSpace {
                self.overlays.active_modal = ActiveModal::None;
            } else {
                self.overlays.recording_hotkey_slot = None;
                self.drawers.active_drawer = ActiveDrawer::None;
                self.drawers.devices_panel.loading = true;
                self.drawers.devices_panel.load_error = None;
                self.drawers.devices_panel.upgrade_gate = self.sync.upgrade_gate().clone();
                self.overlays.active_modal = ActiveModal::DevicesAndSpace;
                self.bridge.send(BgCommand::LoadDevices);
                self.bridge.send(BgCommand::LoadUpgradeStatus);
            }
            cx.notify();
            return;
        }
        self.drawers.active_drawer = if self.drawers.active_drawer == drawer {
            ActiveDrawer::None
        } else {
            drawer
        };
        match self.drawers.active_drawer {
            ActiveDrawer::Clipboard => {
                self.bridge.send(BgCommand::LoadClipboard {
                    before_id: None,
                    kind: self.drawers.clipboard_drawer.filter_kind.clone(),
                    query: (!self.drawers.clipboard_drawer.search_query.is_empty())
                        .then(|| self.drawers.clipboard_drawer.search_query.clone()),
                    append: false,
                });
            }
            ActiveDrawer::History => {
                if let Some(bid) = self
                    .blocks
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
        &self.blocks.mermaid_cache
    }

    pub fn editor_pool(&self) -> &EditorPool {
        &self.blocks.editor_pool
    }

    pub fn connected_port(&self) -> Option<u16> {
        self.conn.connected_port
    }

    pub fn offline_guidance(&self) -> Option<&str> {
        self.conn.offline_guidance.as_deref()
    }

    /// Initialize VaultHeaderV1 locally and submit to Daemon (`PUT /v1/local/vault/header`).
    pub fn initialize_vault_header(
        &mut self,
        passphrase: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CoreError> {
        let s = t(self.prefs.locale);
        let recovery_pk = *self.vault.recovery_pk().ok_or_else(|| {
            CoreError::new(ErrorCode::NotFound, s.err_missing_recovery_pk, s.err_wait_connect)
        })?;
        let request = self.vault.build_init_vault_header(passphrase, &recovery_pk)?;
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
        self.menus.sidebar_menu_buffer_id = None;
        self.bridge.vault_panel.open = true;
        self.overlays.active_modal = ActiveModal::VaultDialog;
        self.overlays.vault_dialog_tab = VaultDialogTab::UnlockOrStatus;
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
        if self.overlays.active_modal == ActiveModal::VaultDialog {
            self.overlays.active_modal = ActiveModal::None;
        }
        self.bridge.vault_panel.error_message = None;
        self.bridge.vault_panel.info_message = None;
        if self.vault.is_locked() {
            self.menus.pending_vault_action_after_unlock = None;
        }
        self.clear_vault_passphrase_input(window, cx);
        cx.notify();
    }

    pub(super) fn clear_vault_passphrase_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bridge
            .vault_passphrase_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.inputs
            .vault_new_pass_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.inputs
            .vault_confirm_pass_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.inputs
            .vault_recovery_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.inputs
            .vault_hint_input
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
        self.conn.status_note = SharedString::from(t(self.prefs.locale).vault_unlocking);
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
        let (vault_gen, record) = match self.vault.unlock_with_passphrase_and_export_pass_key(passphrase) {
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
        if self.overlays.active_modal == ActiveModal::VaultDialog {
            self.overlays.active_modal = ActiveModal::None;
        }
        self.clear_vault_passphrase_input(window, cx);
        if enable_biometric && self.bridge.vault_panel.availability.available {
            self.bridge.send(BgCommand::BiometricEnroll { record });
        }
        self.conn.status_note = SharedString::from(t(self.prefs.locale).vault_toast_unlocked);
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
        self.blocks.pending_focus_block_id = Some(block_id.clone());
        self.bridge.send(BgCommand::CreateTier2Block { request });
        cx.notify();
        Ok(block_id)
    }

    pub(super) fn run_pending_after_vault_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(action) = self.menus.pending_vault_action_after_unlock.take()
            && !self.vault.is_locked()
        {
            match action {
                PendingVaultAction::CreateNew { after_id } => {
                    self.open_vault_block_hint_modal(
                        VaultBlockHintMode::CreateNew { after_id },
                        "",
                        window,
                        cx,
                    );
                }
                PendingVaultAction::LockExisting { block_id } => {
                    if self.sync.block(&block_id).is_some_and(|e| !e.is_locked()) {
                        self.open_vault_block_hint_modal(
                            VaultBlockHintMode::LockExisting { block_id },
                            "",
                            window,
                            cx,
                        );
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
        if self.overlays.active_modal == ActiveModal::VaultDialog {
            self.overlays.active_modal = ActiveModal::None;
        }
        self.clear_vault_passphrase_input(window, cx);
        self.conn.status_note = SharedString::from(t(self.prefs.locale).vault_toast_unlocked);
        self.run_pending_after_vault_unlock(window, cx);
        cx.notify();
        Ok(vault_gen)
    }

    pub(super) fn decrypt_all_loaded_locked_blocks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                if self.sync.set_unlocked_tier2_plaintext(&dto.id, text.clone())
                    && let Some(&lid) = self.blocks.id_map.get(&dto.id)
                    && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
                {
                    editor.update(cx, |state, cx| {
                        state.set_value(text, window, cx);
                    });
                }
            }
        }
    }

    /// Execute the four-step synchronous hide-window / lock-vault atomic sequence (`.ael/system.k`).
    pub fn hide_or_lock_atomic(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AtomicLockOutcome {
        let locked_ids: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| e.is_locked())
            .map(|e| e.confirmed.id.clone())
            .collect();
        for bid in &locked_ids {
            if let Some(&lid) = self.blocks.id_map.get(bid)
                && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
            {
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
            self.blocks.pending_debounces.remove(bid);
            self.plugins.tier1_plugin_outputs.remove(bid);
            self.bump_plugin_output_rev(bid);
            self.blocks.last_draft_lens.remove(bid);
        }

        let dirty_snapshots = self.sync.collect_dirty_tier2_snapshots();
        let outcome = self.vault.atomic_seal_and_lock(dirty_snapshots);

        let scrubbed_ids = self.sync.scrub_all_locked_blocks_plaintext();
        for bid in scrubbed_ids {
            if let Some(&lid) = self.blocks.id_map.get(&bid) {
                self.blocks.editor_pool.remove_and_scrub(lid, window, cx);
            }
            if self.blocks.focused_block_id.as_deref() == Some(bid.as_str()) {
                self.blocks.focused_block_id = None;
            }
            self.blocks.view_modes.remove(&bid);
            self.blocks.collapsed_blocks.remove(&bid);
            self.blocks.folded_source_lines.remove(&bid);
            self.blocks.collapsed_md_sections.remove(&bid);
            self.blocks.frontmatter_expanded_overrides.remove(&bid);
        }
        for (_, mut pt) in self.blocks.pending_resolve_plaintexts.drain() {
            pt.zeroize();
        }
        self.blocks.pending_debounces.clear();
        self.overlays.recording_hotkey_slot = None;
        self.conn.search_hits.clear();
        self.measure.measured_card_heights.borrow_mut().clear();
        self.measure.pending_measured_updates.borrow_mut().clear();
        self.close_reader_mode();
        self.overlays.pending_jump_after_buffer_load = None;
        self.overlays.quick_capture.scrub();
        self.inputs
            .quick_capture_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.overlays.find_bar.scrub_on_vault_lock();
        self.inputs
            .find_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.inputs
            .replace_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        for inp in self.inputs.plugin_secret_inputs.values() {
            inp.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.drawers.history_panel.scrub_if_locked_block();
        self.drawers.devices_panel.clear_sensitive();
        self.bridge.vault_panel.open = false;
        self.overlays.active_modal = ActiveModal::None;
        self.clear_overflow_menu_state();
        self.inputs
            .overflow_plugin_filter_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.plugins.pending_plugin_invoke = None;
        self.menus.sidebar_menu_buffer_id = None;
        self.menus.pending_vault_action_after_unlock = None;
        self.blocks.secret_nudge_block_id = None;
        self.bridge.vault_panel.clear_sensitive();
        self.clear_vault_passphrase_input(window, cx);
        let _ = self.blocks.mermaid_cache.evict_all(Some(window), cx);

        if self.sync.daemon_connected() {
            for commit in &outcome.sealed_commits {
                self.bridge.send(BgCommand::FlushSealedCommit {
                    commit_id: commit.commit_id,
                    block_id: commit.block_id.clone(),
                    request: commit.request.clone(),
                });
            }
        }

        self.conn.status_note = SharedString::from(t(self.prefs.locale).vault_toast_locked);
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
            let entry = self.sync.block(block_id).ok_or_else(|| {
                CoreError::new(ErrorCode::NotFound, s.err_block_not_found, s.err_refresh_list)
            })?;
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
            if let Some(&lid) = self.blocks.id_map.get(block_id)
                && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
            {
                editor.update(cx, |state, cx| {
                    state.set_value(formatted.clone(), window, cx);
                });
            }
            self.blocks.pending_debounces.remove(block_id);
            self.dispatch_save_for_block(block_id);
        }
        cx.notify();
        Ok(formatted)
    }

    pub(super) fn format_any_block_in_memory(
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
                if let Some(&lid) = self.blocks.id_map.get(block_id)
                    && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
                {
                    editor.update(cx, |state, cx| {
                        state.set_value(formatted, window, cx);
                    });
                }
                self.blocks.pending_debounces.remove(block_id);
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
        if self
            .sync
            .set_unlocked_tier2_plaintext(block_id, text_copy.clone())
            && let Some(&lid) = self.blocks.id_map.get(block_id)
            && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
        {
            editor.update(cx, |state, cx| {
                state.set_value(text_copy, window, cx);
            });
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
        self.conn.search_hits = hits;
    }

    /// Full UI + model canary audit helper (proves zero plaintext retention after lock).
    pub fn contains_canary_in_reachable_state(&self, canary: &str, cx: &App) -> bool {
        self.vault.contains_canary_in_reachable_state(canary)
            || self.sync.contains_canary_in_reachable_state(canary)
            || self.blocks.editor_pool.contains_canary(canary, cx)
            || self.drawers.history_panel.contains_canary(canary)
            || self.conn.search_hits.iter().any(|h| h.contains(canary))
            || self.overlays.find_bar.query.contains(canary)
            || self.overlays.find_bar.replace_text.contains(canary)
            || self.inputs.find_input.read(cx).value().contains(canary)
            || self.inputs.replace_input.read(cx).value().contains(canary)
            || self
                .blocks
                .pending_resolve_plaintexts
                .values()
                .any(|z| z.contains(canary))
            || self
                .bridge
                .vault_passphrase_input
                .read(cx)
                .value()
                .contains(canary)
            || self.inputs.vault_new_pass_input.read(cx).value().contains(canary)
            || self
                .inputs
                .vault_confirm_pass_input
                .read(cx)
                .value()
                .contains(canary)
            || self.inputs.vault_recovery_input.read(cx).value().contains(canary)
            || self.inputs.vault_hint_input.read(cx).value().contains(canary)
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
            || self.conn.status_note.as_str().contains(canary)
            || self
                .conn
                .alert_banner
                .as_ref()
                .is_some_and(|b| b.message.as_str().contains(canary))
    }

    pub(super) fn dispatch_save_for_block(&mut self, block_id: &str) {
        self.blocks.pending_debounces.remove(block_id);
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
        let hint = entry
            .pending_public_hint
            .clone()
            .or_else(|| entry.confirmed.public_hint.clone());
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
                self.conn.status_note = SharedString::from(err.message().to_string());
            }
        }
    }

    pub(super) fn maybe_dispatch_pending_upgrade_commit(&mut self) {
        if self.conn.pending_upgrade_commit_nonce.is_some()
            && self.sync.exit_guard() == ExitGuard::Clean
            && self.vault.pending_sealed_commits().is_empty()
            && let Some((nonce, _)) = self.conn.pending_upgrade_commit_nonce.take()
        {
            self.bridge
                .send(BgCommand::UpgradeCommit { confirm_nonce: nonce });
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
            .blocks
            .pending_debounces
            .iter()
            .filter_map(|(id, deadline)| (*deadline <= now).then_some(id.clone()))
            .collect();
        for bid in expired {
            self.blocks.pending_debounces.remove(&bid);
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
        if let Some(pending_id) = self.blocks.pending_focus_block_id.clone()
            && self.sync.block(&pending_id).is_some()
        {
            self.blocks.pending_focus_block_id = None;
            self.scroll_to_block(&pending_id);
            let _ = self.focus_block(&pending_id, window, cx);
            self.blocks.pending_scroll_caret_into_view = true;
            count += 1;
        }

        // Upgrade transient `pending_offline` (normal post-save push queue) to visible `offline`
        // only if it persists past the 6-second grace window without transitioning to `synced`.
        if let Some(since) = self.conn.pending_offline_since
            && !self.conn.pending_offline_notified
            && since.elapsed() >= Duration::from_secs(6)
        {
            self.conn.pending_offline_notified = true;
            count += 1;
        }

        if self
            .conn
            .alert_banner
            .as_ref()
            .is_some_and(AlertBannerState::is_expired)
        {
            self.conn.alert_banner = None;
            count += 1;
        }

        // Timeout safety for pending save flush prior to committing an explicit upgrade.
        if let Some((_, queued_at)) = &self.conn.pending_upgrade_commit_nonce
            && queued_at.elapsed() >= Duration::from_secs(3)
        {
            self.conn.pending_upgrade_commit_nonce = None;
            self.drawers.devices_panel.upgrade_busy = false;
            self.drawers.devices_panel.upgrade_error = Some(if self.prefs.locale == Locale::ZhCn {
                "尚有未完成保存的草稿，已取消本次更新启动，请重试。".to_string()
            } else {
                "Unsaved drafts are still pending; cancelled upgrade start. Please retry.".to_string()
            });
            count += 1;
        }

        // Poll detached upgrade job status every 1s while active, and retry reconnect while restarting.
        if self.drawers.devices_panel.has_active_upgrade_job() {
            if self.conn.connected_port.is_some()
                && self
                    .conn
                    .last_upgrade_poll_at
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
            {
                self.conn.last_upgrade_poll_at = Some(Instant::now());
                self.bridge.send(BgCommand::LoadUpgradeStatus);
            } else if self.drawers.devices_panel.upgrade_reconnecting
                && self
                    .conn
                    .last_upgrade_reconnect_at
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
            {
                self.conn.last_upgrade_reconnect_at = Some(Instant::now());
                self.retry_connect(cx);
            }
        }

        if count > 0 {
            cx.notify();
        }
        count
    }
}
