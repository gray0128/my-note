use super::*;

impl DaemonWorkbenchView {
    pub fn copy_block_id_to_clipboard(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if block_id.trim().is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(block_id.to_string()));
        let short_id = format_short_block_id(block_id);
        let msg = format_placeholders(
            t(self.prefs.locale).block_toast_copied_id,
            &[("id", short_id.as_str())],
        );
        self.push_toast(msg, window, cx);
        true
    }

    pub(super) fn target_block_id_for_copy_id(&self) -> Option<String> {
        if self.is_reader_open() {
            self.overlays.reader.block_id.clone()
        } else {
            self.blocks.focused_block_id.clone()
        }
    }

    pub(super) fn local_id_for(&mut self, block_id: &str) -> BlockId {
        if let Some(id) = self.blocks.id_map.get(block_id) {
            return *id;
        }
        let id = BlockId(self.blocks.next_local_id);
        self.blocks.next_local_id += 1;
        self.blocks.id_map.insert(block_id.to_string(), id);
        self.blocks.reverse_id_map.insert(id, block_id.to_string());
        id
    }

    pub(super) fn scroll_to_block(&mut self, block_id: &str) {
        if let Some(idx) = self
            .sync
            .ordered_blocks()
            .iter()
            .position(|e| e.confirmed.id == block_id)
        {
            self.blocks
                .scroll_handle
                .scroll_to_item(idx, ScrollStrategy::Nearest);
        }
    }

    pub(super) fn refresh_pending_offline_grace(&mut self, from_bootstrap: bool) {
        let state = self.sync.sync_status().sync_state.as_str();
        if state == "pending_offline" {
            if from_bootstrap {
                self.conn.pending_offline_since = Instant::now().checked_sub(Duration::from_secs(10));
                self.conn.pending_offline_notified = true;
            } else if self.conn.pending_offline_since.is_none() {
                self.conn.pending_offline_since = Some(Instant::now());
                self.conn.pending_offline_notified = false;
            }
        } else {
            self.conn.pending_offline_since = None;
            self.conn.pending_offline_notified = false;
        }
    }

    pub(super) fn adjust_scroll_for_focused_caret(&mut self, cx: &mut Context<Self>) {
        self.blocks.pending_scroll_caret_into_view = false;
        let Some(focused_id) = self.blocks.focused_block_id.clone() else {
            return;
        };
        let Some(stream_bounds) = *self.blocks.stream_canvas_bounds.borrow() else {
            return;
        };
        if stream_bounds.size.height <= px(64.0) {
            return;
        }
        let caret_bounds = self
            .blocks
            .id_map
            .get(&focused_id)
            .and_then(|&lid| self.blocks.editor_pool.get(lid))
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
            let cur = self.blocks.scroll_handle.offset();
            self.blocks.scroll_handle.set_offset(point(cur.x, cur.y - delta));
            cx.notify();
        } else if caret.top() < safe_top {
            let delta = safe_top - caret.top();
            let cur = self.blocks.scroll_handle.offset();
            self.blocks
                .scroll_handle
                .set_offset(point(cur.x, (cur.y + delta).min(px(0.0))));
            cx.notify();
        }
    }

    pub fn retry_connect(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        let (new_gen, _fx) = self.sync.on_daemon_reconnected();
        self.conn.offline_guidance = None;
        self.conn.fresh_onboarding = false;
        self.bridge.send(BgCommand::ConnectAndBootstrap {
            conn_gen: new_gen,
            try_autostart: self.conn.autostart_daemon,
        });
        self.bridge.send(BgCommand::BiometricProbe);
        self.bridge.send(BgCommand::LoadPluginCatalog);
        cx.notify();
    }

    pub fn switch_buffer(&mut self, buffer_id: String, cx: &mut Context<Self>) {
        self.note_activity();
        self.flush_dirty_blocks();
        let (conn_gen, req_seq) = self.sync.begin_buffer_load(buffer_id.clone());
        self.blocks.editor_pool.clear();
        self.blocks.focused_block_id = None;
        self.drag.clear_for_buffer_switch();
        self.clear_overflow_menu_state();
        self.clear_all_plugin_state_for_buffer_switch();
        self.menus.sidebar_menu_buffer_id = None;
        self.menus.overflow_anchor_bounds.borrow_mut().clear();
        self.measure.measured_card_heights.borrow_mut().clear();
        self.measure.pending_measured_updates.borrow_mut().clear();
        self.blocks.pending_scroll_reset_buffer_id = Some(buffer_id.clone());
        self.overlays.reader.reset_for_buffer_switch();
        self.blocks.scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.bridge.send(BgCommand::LoadBuffer {
            conn_gen,
            buffer_id,
            req_seq,
        });
        cx.notify();
    }

    pub fn create_new_block(&mut self, cx: &mut Context<Self>) {
        let after_id = self.blocks.focused_block_id.clone();
        self.create_new_block_after(after_id, cx);
    }

    pub fn create_new_block_with_lang(&mut self, lang: &str, cx: &mut Context<Self>) {
        let after_id = self.blocks.focused_block_id.clone();
        self.note_activity();
        self.clear_overflow_menu_state();
        self.menus.sidebar_menu_buffer_id = None;
        self.menus.new_block_menu_open = false;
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
        self.menus.sidebar_menu_buffer_id = None;
        self.menus.new_block_menu_open = false;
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
        if let Some(prev_id) = self.blocks.focused_block_id.take() {
            self.snapshot_editor_folds(&prev_id, cx);
            if self.blocks.pending_debounces.remove(&prev_id).is_some() {
                self.dispatch_save_for_block(&prev_id);
            }
            changed = true;
        }
        if self.clear_overflow_menu_state() {
            changed = true;
        }
        if self.menus.sidebar_menu_buffer_id.take().is_some() {
            changed = true;
        }
        if changed {
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    pub fn flush_dirty_blocks(&mut self) {
        self.blocks.pending_debounces.clear();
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

    pub(super) fn clear_overflow_menu_state(&mut self) -> bool {
        let was_open = self.menus.overflow_menu_block_id.take().is_some();
        let was_nb_open = std::mem::replace(&mut self.menus.new_block_menu_open, false);
        self.menus.overflow_menu_open_scroll_y = None;
        self.menus.overflow_plugins_submenu_open = false;
        self.menus.overflow_plugins_opened_by_click = false;
        self.menus.overflow_plugin_filter_query.clear();
        self.menus.overflow_plugin_selected_index = 0;
        *self.menus.overflow_menu_bounds.borrow_mut() = None;
        *self.menus.overflow_plugins_trigger_bounds.borrow_mut() = None;
        *self.menus.overflow_plugins_submenu_bounds.borrow_mut() = None;
        was_open || was_nb_open
    }

    pub(super) fn dismiss_menus(&mut self) -> bool {
        let mut changed = false;
        if self.clear_overflow_menu_state() {
            changed = true;
        }
        if self.menus.sidebar_menu_buffer_id.take().is_some() {
            changed = true;
        }
        if self.menus.new_block_menu_open {
            self.menus.new_block_menu_open = false;
            changed = true;
        }
        if self.overlays.reader.actions_menu_open {
            self.overlays.reader.actions_menu_open = false;
            changed = true;
        }
        changed
    }

    pub(super) fn effective_view_mode(&self, entry: &BlockSyncEntry) -> BlockViewMode {
        if entry.is_locked() || !supports_rich_view_mode(&entry.confirmed.lang) {
            return BlockViewMode::Source;
        }
        *self
            .blocks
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
        // Flush previously focused dirty block on blur and snapshot its fold state.
        if let Some(prev_id) = self.blocks.focused_block_id.clone()
            && prev_id != block_id
        {
            self.snapshot_editor_folds(&prev_id, cx);
            if self.blocks.pending_debounces.remove(&prev_id).is_some() {
                self.dispatch_save_for_block(&prev_id);
            }
        }
        self.blocks.collapsed_blocks.remove(block_id);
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
            self.blocks.focused_block_id = Some(block_id.to_string());
            self.focus_handle.focus(window, cx);
            cx.notify();
            return None;
        }
        self.blocks
            .last_draft_lens
            .insert(block_id.to_string(), draft_text.chars().count());
        let lid = self.local_id_for(block_id);
        let record = BlockRecord::new(lid, lang, draft_text, BlockViewMode::Source);
        let view_entity = cx.entity().clone();
        let blk_id_owned = block_id.to_string();
        let obs_blk_id = block_id.to_string();
        let obs_view = cx.entity().clone();
        let editor_opts = EditorInitOptions {
            show_line_numbers: self.prefs.line_numbers.show_for_language(lang),
            enable_folding: supports_source_folding(lang),
            initial_folded_lines: self
                .blocks
                .folded_source_lines
                .get(block_id)
                .cloned()
                .unwrap_or_default(),
        };

        let editor = self.blocks.editor_pool.ensure_editor_configured(
            &record,
            block_editor_placeholder(self.prefs.locale),
            editor_opts,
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
                                view.blocks.pending_scroll_caret_into_view = true;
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
            |editor_entity: &Entity<gpui_kit::component::input::EditorState>,
             app: &mut App|
             -> Option<Subscription> {
                let weak_view = obs_view.downgrade();
                Some(app.observe(editor_entity, move |editor, app| {
                    let _ = weak_view.update(app, |view, cx| {
                        view.sync_observed_editor_folds(&obs_blk_id, &editor, cx);
                    });
                }))
            },
        );

        // Enforce capacity-16 LRU eviction without dropping dirty/focused editors,
        // snapshotting fold state before clean editors are dropped.
        let flush_ids: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(Vec::new());
        let evicted_folds: std::cell::RefCell<Vec<(String, Vec<usize>)>> =
            std::cell::RefCell::new(Vec::new());
        {
            let reverse_map = &self.blocks.reverse_id_map;
            let sync_ref = &self.sync;
            self.blocks
                .editor_pool
                .evict_lru_with(Some(lid), cx, |cand_lid, ed_state| {
                    if let Some(bid) = reverse_map.get(&cand_lid) {
                        if sync_ref.block(bid).is_some_and(|e| e.is_dirty()) {
                            flush_ids.borrow_mut().push(bid.clone());
                            return true;
                        }
                        if !ed_state.fold_candidates().is_empty() {
                            let mut lines: Vec<usize> = ed_state
                                .display_map()
                                .folded_ranges()
                                .iter()
                                .map(|r| r.start_line)
                                .collect();
                            lines.sort_unstable();
                            lines.dedup();
                            evicted_folds.borrow_mut().push((bid.clone(), lines));
                        }
                    }
                    false
                });
        }
        for (bid, lines) in evicted_folds.into_inner() {
            if lines.is_empty() {
                self.blocks.folded_source_lines.remove(&bid);
            } else {
                self.blocks.folded_source_lines.insert(bid, lines);
            }
        }
        for bid in flush_ids.into_inner() {
            self.dispatch_save_for_block(&bid);
        }

        self.blocks.focused_block_id = Some(block_id.to_string());
        editor.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
        Some(editor)
    }

    pub(super) fn on_editor_text_changed(&mut self, block_id: &str, new_text: String) {
        self.blocks.pending_scroll_caret_into_view = true;
        let new_chars = new_text.chars().count();
        let prev_chars = self
            .blocks
            .last_draft_lens
            .insert(block_id.to_string(), new_chars)
            .unwrap_or(0);
        let delta = new_chars.abs_diff(prev_chars);
        let byte_len = new_text.len();

        let is_tier1 = self.sync.block(block_id).is_some_and(|b| !b.is_locked());
        if is_tier1
            && delta >= 10
            && !self.blocks.dismissed_secret_blocks.contains(block_id)
            && detect_secret_pattern_fast(&new_text).is_some()
        {
            self.blocks.secret_nudge_block_id = Some(block_id.to_string());
        }

        if new_text.is_empty() {
            self.clear_fold_state_for_block(block_id);
        }
        if self.sync.on_local_edit(block_id, new_text) {
            let delay_ms = if byte_len > LARGE_BLOCK_BYTES {
                DEBOUNCE_LARGE_MS
            } else if delta >= 12 {
                DEBOUNCE_PASTE_MS
            } else {
                DEBOUNCE_NORMAL_MS
            };
            self.blocks.pending_debounces.insert(
                block_id.to_string(),
                Instant::now() + Duration::from_millis(delay_ms),
            );
        }
    }

    pub(super) fn resolve_conflict_merge(&mut self, block_id: &str, merged: String, cx: &mut Context<Self>) {
        self.note_activity();
        if let Some(entry) = self.sync.block(block_id).cloned() {
            let request = if entry.is_locked() {
                match self.vault.seal_resolve_tier2_fork(
                    block_id,
                    entry.confirmed.head_op_ids.clone(),
                    &merged,
                ) {
                    Ok(req) => {
                        self.blocks
                            .pending_resolve_plaintexts
                            .insert(block_id.to_string(), Zeroizing::new(merged));
                        req
                    }
                    Err(err) => {
                        self.conn.status_note = SharedString::from(err.message().to_string());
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

    pub(super) fn recompute_find_matches(&mut self) {
        let locked_vault = self.vault.is_locked();
        let active_reader_bid = self
            .is_reader_open()
            .then(|| self.overlays.reader.block_id.clone())
            .flatten();
        let pairs: Vec<(String, String)> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| {
                !(e.is_locked() && locked_vault)
                    && active_reader_bid
                        .as_deref()
                        .is_none_or(|rid| e.confirmed.id == rid)
            })
            .map(|e| (e.confirmed.id.clone(), e.draft_text.clone()))
            .collect();
        self.overlays
            .find_bar
            .recompute(pairs.iter().map(|(id, t)| (id.as_str(), t.as_str())));
    }

    pub(super) fn jump_find_match(&mut self, forward: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.find_bar.matches.is_empty() {
            self.recompute_find_matches();
        }
        let target = if forward {
            self.overlays.find_bar.step_next().cloned()
        } else {
            self.overlays.find_bar.step_prev().cloned()
        };
        if let Some(m) = target {
            if self.is_reader_open() {
                self.close_reader_mode();
            }
            self.blocks.collapsed_blocks.remove(&m.block_id);
            // If the hit block is in pure Preview mode, switch to Split so the match is visible
            // without losing the preview context, while NEVER stealing focus away from find_input.
            if self.blocks.view_modes.get(&m.block_id).copied() == Some(BlockViewMode::Preview) {
                self.blocks
                    .view_modes
                    .insert(m.block_id.clone(), BlockViewMode::Split);
            }
            self.scroll_to_block(&m.block_id);
            if let Some(&lid) = self.blocks.id_map.get(&m.block_id)
                && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
            {
                editor.update(cx, |state, cx| {
                    state.set_selections(vec![(m.byte_start..m.byte_end, false)], cx);
                });
            }
        }
        cx.notify();
    }

    pub(super) fn replace_all_find_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.find_bar.query.is_empty() {
            return;
        }
        let query = self.overlays.find_bar.query.clone();
        let rep = self.overlays.find_bar.replace_text.clone();
        let case_sensitive = self.overlays.find_bar.case_sensitive;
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
                    if let Some(&lid) = self.blocks.id_map.get(&bid)
                        && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
                    {
                        editor.update(cx, |state, cx| {
                            state.set_value(new_text, window, cx);
                        });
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

    pub(super) fn begin_new_vault_block(
        &mut self,
        after_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.vault.has_vault_header() || self.vault.is_locked() {
            self.menus.pending_vault_action_after_unlock = Some(PendingVaultAction::CreateNew { after_id });
            self.open_vault_panel(window, cx);
            return;
        }
        self.open_vault_block_hint_modal(VaultBlockHintMode::CreateNew { after_id }, "", window, cx);
    }

    pub(super) fn lock_block_by_id(&mut self, block_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.sync.block(block_id) else {
            return;
        };
        if entry.is_locked() {
            return;
        }
        if self.overlays.reader.block_id.as_deref() == Some(block_id) {
            self.close_reader_mode();
        }
        if !self.vault.has_vault_header() || self.vault.is_locked() {
            self.menus.pending_vault_action_after_unlock = Some(PendingVaultAction::LockExisting {
                block_id: block_id.to_string(),
            });
            self.open_vault_panel(window, cx);
            return;
        }
        self.open_vault_block_hint_modal(
            VaultBlockHintMode::LockExisting {
                block_id: block_id.to_string(),
            },
            "",
            window,
            cx,
        );
    }

    pub(super) fn open_edit_vault_hint_modal(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(initial) = self.sync.block(block_id).and_then(|entry| {
            entry
                .is_locked()
                .then(|| entry.effective_public_hint().unwrap_or("").to_string())
        }) else {
            return;
        };
        if self.vault.is_locked() {
            self.open_vault_panel(window, cx);
            return;
        }
        self.open_vault_block_hint_modal(
            VaultBlockHintMode::EditHint {
                block_id: block_id.to_string(),
            },
            &initial,
            window,
            cx,
        );
    }

    pub(super) fn open_vault_block_hint_modal(
        &mut self,
        mode: VaultBlockHintMode,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        self.dismiss_menus();
        let initial_owned = initial.to_string();
        let sel_len = initial_owned.len();
        self.inputs.vault_hint_input.update(cx, |st, cx| {
            st.set_value(initial_owned, window, cx);
            st.focus(window, cx);
            if sel_len > 0 {
                st.set_selections(vec![(0..sel_len, false)], cx);
            }
        });
        self.overlays.active_modal = ActiveModal::VaultBlockHint { mode };
        cx.notify();
    }

    pub(super) fn close_vault_block_hint_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inputs
            .vault_hint_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        if matches!(self.overlays.active_modal, ActiveModal::VaultBlockHint { .. }) {
            self.overlays.active_modal = ActiveModal::None;
        }
        self.restore_editor_focus(window, cx);
        cx.notify();
    }

    pub(super) fn submit_vault_block_hint_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = match &self.overlays.active_modal {
            ActiveModal::VaultBlockHint { mode } => mode.clone(),
            _ => return,
        };
        let raw_hint = self.inputs.vault_hint_input.read(cx).value().trim().to_string();
        self.inputs
            .vault_hint_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.overlays.active_modal = ActiveModal::None;
        let public_hint = (!raw_hint.is_empty()).then_some(raw_hint);

        if self.vault.is_locked() {
            match mode {
                VaultBlockHintMode::CreateNew { after_id } => {
                    self.menus.pending_vault_action_after_unlock =
                        Some(PendingVaultAction::CreateNew { after_id });
                }
                VaultBlockHintMode::LockExisting { block_id } => {
                    self.menus.pending_vault_action_after_unlock =
                        Some(PendingVaultAction::LockExisting { block_id });
                }
                VaultBlockHintMode::EditHint { .. } => {}
            }
            self.open_vault_panel(window, cx);
            return;
        }

        match mode {
            VaultBlockHintMode::CreateNew { after_id } => {
                match self.create_tier2_block_after("", "markdown", public_hint, after_id, cx) {
                    Ok(_) => {
                        self.push_toast(t(self.prefs.locale).new_block_kind_vault, window, cx);
                    }
                    Err(err) => {
                        self.push_toast(err.message().to_string(), window, cx);
                    }
                }
            }
            VaultBlockHintMode::LockExisting { block_id } => {
                let Some(entry) = self.sync.block(&block_id).cloned() else {
                    cx.notify();
                    return;
                };
                if entry.is_locked() {
                    cx.notify();
                    return;
                }
                self.blocks.pending_debounces.remove(&block_id);
                match self.vault.seal_lock_tier1_block(
                    &block_id,
                    entry.confirmed.head_op_ids.clone(),
                    &entry.draft_text,
                    public_hint,
                ) {
                    Ok(req) => {
                        self.blocks.dismissed_secret_blocks.insert(block_id.clone());
                        if self.blocks.secret_nudge_block_id.as_deref() == Some(block_id.as_str()) {
                            self.blocks.secret_nudge_block_id = None;
                        }
                        self.bridge.send(BgCommand::LockBlock {
                            block_id,
                            request: req,
                        });
                    }
                    Err(err) => self.push_toast(err.message().to_string(), window, cx),
                }
            }
            VaultBlockHintMode::EditHint { block_id } => {
                if self.sync.on_local_hint_edit(&block_id, public_hint) {
                    self.blocks.pending_debounces.remove(&block_id);
                    self.dispatch_save_for_block(&block_id);
                    self.push_toast(t(self.prefs.locale).block_vault_hint_saved, window, cx);
                }
                self.restore_editor_focus(window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn unlock_block_to_tier1(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn focus_adjacent_block(&mut self, dir: isize, window: &mut Window, cx: &mut Context<Self>) {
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
            .blocks
            .focused_block_id
            .as_deref()
            .and_then(|id| ordered.iter().position(|x| x == id))
        {
            Some(cur) => (cur as isize + dir).clamp(0, (ordered.len() - 1) as isize) as usize,
            None => 0,
        };
        let target_id = ordered[target_idx].clone();
        self.scroll_to_block(&target_id);
        let _ = self.focus_block(&target_id, window, cx);
    }

    pub(super) fn cleanup_removed_block_ui_state(
        &mut self,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(&lid) = self.blocks.id_map.get(block_id) {
            self.blocks.editor_pool.remove_and_scrub(lid, window, cx);
        }
        if self.blocks.focused_block_id.as_deref() == Some(block_id) {
            self.blocks.focused_block_id = None;
        }
        if self.menus.overflow_menu_block_id.as_deref() == Some(block_id) {
            self.clear_overflow_menu_state();
        }
        if self.overlays.reader.block_id.as_deref() == Some(block_id) {
            self.close_reader_mode();
        }
        self.clear_plugin_state_for_block(block_id);
        self.menus.overflow_anchor_bounds.borrow_mut().remove(block_id);
        self.blocks.view_modes.remove(block_id);
        self.blocks.collapsed_blocks.remove(block_id);
        self.blocks.folded_source_lines.remove(block_id);
        self.blocks.collapsed_md_sections.remove(block_id);
        self.blocks.frontmatter_expanded_overrides.remove(block_id);
        self.measure.measured_card_heights.borrow_mut().remove(block_id);
        self.measure
            .pending_measured_updates
            .borrow_mut()
            .remove(block_id);
    }

    pub(super) fn move_block_relative(&mut self, block_id: &str, dir: isize) {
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
                target_buffer_id: None,
                after_id: None,
                before_id,
            });
        } else if dir > 0 && idx + 1 < ordered.len() {
            let after_id = Some(ordered[idx + 1].clone());
            self.bridge.send(BgCommand::MoveBlock {
                block_id: block_id.to_string(),
                target_buffer_id: None,
                after_id,
                before_id: None,
            });
        }
    }
}
