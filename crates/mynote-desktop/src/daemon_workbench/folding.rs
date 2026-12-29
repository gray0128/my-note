use super::*;

impl DaemonWorkbenchView {
    pub(super) fn apply_line_numbers_pref(
        &mut self,
        mode: LineNumberMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prefs.line_numbers = mode;
        self.prefs.save();
        self.blocks.editor_pool.apply_line_number_mode(mode, window, cx);
        self.measure.measured_card_heights.borrow_mut().clear();
        self.measure.pending_measured_updates.borrow_mut().clear();
        cx.notify();
    }

    pub(super) fn snapshot_editor_folds(&mut self, block_id: &str, cx: &App) {
        let Some(&lid) = self.blocks.id_map.get(block_id) else {
            return;
        };
        let Some(editor) = self.blocks.editor_pool.get(lid) else {
            return;
        };
        let ed = editor.read(cx);
        if ed.fold_candidates().is_empty() {
            return;
        }
        let mut lines: Vec<usize> = ed
            .display_map()
            .folded_ranges()
            .iter()
            .map(|r| r.start_line)
            .collect();
        lines.sort_unstable();
        lines.dedup();
        if lines.is_empty() {
            self.blocks.folded_source_lines.remove(block_id);
        } else {
            self.blocks
                .folded_source_lines
                .insert(block_id.to_string(), lines);
        }
    }

    pub(super) fn sync_observed_editor_folds(
        &mut self,
        block_id: &str,
        editor: &Entity<gpui_kit::component::input::EditorState>,
        cx: &mut Context<Self>,
    ) {
        let ed = editor.read(cx);
        if ed.fold_candidates().is_empty() {
            return;
        }
        let mut current: Vec<usize> = ed
            .display_map()
            .folded_ranges()
            .iter()
            .map(|r| r.start_line)
            .collect();
        current.sort_unstable();
        current.dedup();
        let prev = self.blocks.folded_source_lines.get(block_id);
        let changed = match prev {
            Some(p) => *p != current,
            None => !current.is_empty(),
        };
        if changed {
            if current.is_empty() {
                self.blocks.folded_source_lines.remove(block_id);
            } else {
                self.blocks
                    .folded_source_lines
                    .insert(block_id.to_string(), current);
            }
            cx.notify();
        }
    }

    pub(super) fn set_block_collapsed(
        &mut self,
        block_id: &str,
        collapsed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_sealed = self
            .sync
            .block(block_id)
            .is_some_and(|e| e.is_locked() && self.vault.is_locked());
        if is_sealed {
            return;
        }
        if collapsed {
            if self.blocks.focused_block_id.as_deref() == Some(block_id) {
                self.snapshot_editor_folds(block_id, cx);
                self.blur_focused_block(window, cx);
            }
            self.blocks.collapsed_blocks.insert(block_id.to_string());
        } else {
            self.blocks.collapsed_blocks.remove(block_id);
        }
        cx.notify();
    }

    pub fn toggle_block_collapsed(&mut self, block_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.blocks.collapsed_blocks.contains(block_id);
        self.set_block_collapsed(block_id, next, window, cx);
    }

    pub(super) fn active_collapsible_block_ids(&self) -> Vec<String> {
        let vault_locked = self.vault.is_locked();
        self.sync
            .ordered_blocks()
            .into_iter()
            .filter(|e| !(e.is_locked() && vault_locked))
            .map(|e| e.confirmed.id.clone())
            .collect()
    }

    pub fn active_collapse_summary(&self) -> (usize, usize) {
        let vault_locked = self.vault.is_locked();
        let mut total = 0usize;
        let mut collapsed = 0usize;
        for entry in self.sync.ordered_blocks() {
            if entry.is_locked() && vault_locked {
                continue;
            }
            total += 1;
            if self.blocks.collapsed_blocks.contains(&entry.confirmed.id) {
                collapsed += 1;
            }
        }
        (collapsed, total)
    }

    pub fn focused_block_id(&self) -> Option<&str> {
        self.blocks.focused_block_id.as_deref()
    }

    pub fn stream_scroll_offset_y(&self) -> f32 {
        f32::from(self.blocks.scroll_handle.offset().y)
    }

    pub fn set_stream_scroll_offset_y(&mut self, y: f32) {
        let x = self.blocks.scroll_handle.offset().x;
        self.blocks.scroll_handle.set_offset(point(x, px(y)));
    }

    pub fn collapse_all_blocks(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let dismissed = self.dismiss_menus();
        let collapsible = self.active_collapsible_block_ids();
        if collapsible.is_empty() {
            if dismissed {
                cx.notify();
            }
            return 0;
        }
        let prev_focused_idx = self.blocks.focused_block_id.as_deref().and_then(|fid| {
            self.sync
                .ordered_blocks()
                .iter()
                .position(|e| e.confirmed.id == fid)
        });
        if self.blocks.focused_block_id.is_some() {
            self.blur_focused_block(window, cx);
        }
        let mut newly_collapsed = 0usize;
        for id in collapsible {
            if self.blocks.collapsed_blocks.insert(id) {
                newly_collapsed += 1;
            }
        }
        if newly_collapsed > 0 {
            self.blocks.scroll_handle.set_offset(point(px(0.0), px(0.0)));
            if let Some(idx) = prev_focused_idx {
                self.blocks
                    .scroll_handle
                    .scroll_to_item(idx, ScrollStrategy::Nearest);
            } else if !self.sync.ordered_blocks().is_empty() {
                self.blocks.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
            }
            let s = t(self.prefs.locale);
            let msg = if newly_collapsed == 1 {
                s.block_toast_collapsed_all_one.to_string()
            } else {
                format_count(s.block_toast_collapsed_all, newly_collapsed)
            };
            self.push_toast(msg, window, cx);
            cx.notify();
        } else if dismissed {
            cx.notify();
        }
        newly_collapsed
    }

    pub fn expand_all_blocks(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let dismissed = self.dismiss_menus();
        let collapsible = self.active_collapsible_block_ids();
        if collapsible.is_empty() {
            if dismissed {
                cx.notify();
            }
            return 0;
        }
        let mut newly_expanded = 0usize;
        for id in collapsible {
            if self.blocks.collapsed_blocks.remove(&id) {
                newly_expanded += 1;
            }
        }
        if newly_expanded > 0 {
            let s = t(self.prefs.locale);
            let msg = if newly_expanded == 1 {
                s.block_toast_expanded_all_one.to_string()
            } else {
                format_count(s.block_toast_expanded_all, newly_expanded)
            };
            self.push_toast(msg, window, cx);
            cx.notify();
        } else if dismissed {
            cx.notify();
        }
        newly_expanded
    }

    pub fn toggle_collapse_all_blocks(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let (collapsed, total) = self.active_collapse_summary();
        if total == 0 {
            return 0;
        }
        if collapsed == total {
            self.expand_all_blocks(window, cx)
        } else {
            self.collapse_all_blocks(window, cx)
        }
    }

    pub(super) fn is_frontmatter_expanded(
        &self,
        block_id: &str,
        fm: &crate::frontmatter::ParsedFrontmatter,
        has_body: bool,
    ) -> bool {
        self.blocks
            .frontmatter_expanded_overrides
            .get(block_id)
            .copied()
            .unwrap_or_else(|| crate::frontmatter::frontmatter_default_expanded(fm, has_body))
    }

    pub(super) fn toggle_frontmatter_expanded(
        &mut self,
        block_id: &str,
        current_expanded: bool,
        cx: &mut Context<Self>,
    ) {
        self.blocks
            .frontmatter_expanded_overrides
            .insert(block_id.to_string(), !current_expanded);
        cx.notify();
    }

    pub(super) fn toggle_markdown_section_collapsed(
        &mut self,
        block_id: &str,
        heading_line: usize,
        cx: &mut Context<Self>,
    ) {
        let entry = self
            .blocks
            .collapsed_md_sections
            .entry(block_id.to_string())
            .or_default();
        if !entry.remove(&heading_line) {
            entry.insert(heading_line);
        }
        if entry.is_empty() {
            self.blocks.collapsed_md_sections.remove(block_id);
        }
        cx.notify();
    }

    pub(super) fn fold_all_in_block(&mut self, block_id: &str, cx: &mut Context<Self>) {
        let Some((lang, draft_text, is_sealed)) = self.sync.block(block_id).map(|e| {
            (
                e.confirmed.lang.clone(),
                e.draft_text.clone(),
                e.is_locked() && self.vault.is_locked(),
            )
        }) else {
            return;
        };
        if is_sealed {
            return;
        }
        self.blocks.collapsed_blocks.remove(block_id);
        if let Some(&lid) = self.blocks.id_map.get(block_id)
            && let Some(ed) = self.blocks.editor_pool.get(lid).cloned()
        {
            let lines = ed.update(cx, |state, cx| {
                state.fold_all(cx);
                let mut v: Vec<usize> = state
                    .display_map()
                    .folded_ranges()
                    .iter()
                    .map(|r| r.start_line)
                    .collect();
                v.sort_unstable();
                v.dedup();
                v
            });
            if lines.is_empty() {
                self.blocks.folded_source_lines.remove(block_id);
            } else {
                self.blocks
                    .folded_source_lines
                    .insert(block_id.to_string(), lines);
            }
        }
        if matches!(lang.trim().to_ascii_lowercase().as_str(), "markdown" | "md") {
            let parsed = parse_markdown_sections(&draft_text);
            if parsed.frontmatter.is_some() {
                self.blocks
                    .frontmatter_expanded_overrides
                    .insert(block_id.to_string(), false);
            }
            let set: BTreeSet<usize> = parsed.sections.iter().map(|s| s.heading_line).collect();
            if set.is_empty() {
                self.blocks.collapsed_md_sections.remove(block_id);
            } else {
                self.blocks
                    .collapsed_md_sections
                    .insert(block_id.to_string(), set);
            }
        }
        cx.notify();
    }

    pub(super) fn unfold_all_in_block(&mut self, block_id: &str, cx: &mut Context<Self>) {
        self.blocks.collapsed_blocks.remove(block_id);
        self.blocks.folded_source_lines.remove(block_id);
        self.blocks.collapsed_md_sections.remove(block_id);
        if let Some(entry) = self.sync.block(block_id)
            && matches!(
                entry.confirmed.lang.trim().to_ascii_lowercase().as_str(),
                "markdown" | "md"
            )
            && crate::frontmatter::parse_leading_frontmatter(&entry.draft_text).is_some()
        {
            self.blocks
                .frontmatter_expanded_overrides
                .insert(block_id.to_string(), true);
        } else {
            self.blocks.frontmatter_expanded_overrides.remove(block_id);
        }
        if let Some(&lid) = self.blocks.id_map.get(block_id)
            && let Some(ed) = self.blocks.editor_pool.get(lid).cloned()
        {
            ed.update(cx, |state, cx| {
                state.unfold_all(cx);
            });
        }
        cx.notify();
    }

    pub(super) fn fold_block_at_level(&mut self, block_id: &str, level: usize, cx: &mut Context<Self>) {
        let Some((lang, draft_text, is_sealed)) = self.sync.block(block_id).map(|e| {
            (
                e.confirmed.lang.clone(),
                e.draft_text.clone(),
                e.is_locked() && self.vault.is_locked(),
            )
        }) else {
            return;
        };
        if is_sealed || level == 0 {
            return;
        }
        self.blocks.collapsed_blocks.remove(block_id);
        if let Some(&lid) = self.blocks.id_map.get(block_id)
            && let Some(ed) = self.blocks.editor_pool.get(lid).cloned()
        {
            let lines = ed.update(cx, |state, cx| {
                state.fold_at_level(level, cx);
                let mut v: Vec<usize> = state
                    .display_map()
                    .folded_ranges()
                    .iter()
                    .map(|r| r.start_line)
                    .collect();
                v.sort_unstable();
                v.dedup();
                v
            });
            if lines.is_empty() {
                self.blocks.folded_source_lines.remove(block_id);
            } else {
                self.blocks
                    .folded_source_lines
                    .insert(block_id.to_string(), lines);
            }
        }
        if matches!(lang.trim().to_ascii_lowercase().as_str(), "markdown" | "md") {
            let parsed = parse_markdown_sections(&draft_text);
            let set = fold_lines_for_level(&parsed.sections, level.min(6) as u8);
            if set.is_empty() {
                self.blocks.collapsed_md_sections.remove(block_id);
            } else {
                self.blocks
                    .collapsed_md_sections
                    .insert(block_id.to_string(), set);
            }
        }
        cx.notify();
    }

    pub(super) fn clear_fold_state_for_block(&mut self, block_id: &str) {
        self.blocks.folded_source_lines.remove(block_id);
        self.blocks.collapsed_md_sections.remove(block_id);
        self.blocks.frontmatter_expanded_overrides.remove(block_id);
    }

    pub(super) fn block_fold_fingerprint(&self, block_id: &str, is_focused: bool, cx: &App) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mix = |hash: &mut u64, v: u64| {
            *hash ^= v;
            *hash = hash.wrapping_mul(0x0100_0000_01b3);
        };
        if let Some(lines) = self.blocks.folded_source_lines.get(block_id) {
            mix(&mut h, 1);
            for &l in lines {
                mix(&mut h, l as u64);
            }
        }
        if is_focused
            && let Some(&lid) = self.blocks.id_map.get(block_id)
            && let Some(ed) = self.blocks.editor_pool.get(lid)
        {
            mix(&mut h, 2);
            mix(&mut h, ed.read(cx).display_map().display_row_count() as u64);
        }
        if let Some(secs) = self.blocks.collapsed_md_sections.get(block_id) {
            mix(&mut h, 3);
            for &l in secs {
                mix(&mut h, l as u64);
            }
        }
        if let Some(&fm_exp) = self.blocks.frontmatter_expanded_overrides.get(block_id) {
            mix(&mut h, 4);
            mix(&mut h, u64::from(fm_exp));
        }
        h
    }

    pub(super) fn render_overflow_fold_items<F, R>(
        &self,
        block_id: &str,
        lid: BlockId,
        pal: &EditorialPalette,
        hover_close_sub: F,
        cx: &Context<Self>,
    ) -> Vec<AnyElement>
    where
        F: Fn() -> R,
        R: Fn(&bool, &mut Window, &mut App) + 'static,
    {
        let Some(entry) = self.sync.block(block_id) else {
            return Vec::new();
        };
        let s = t(self.prefs.locale);
        let is_collapsed = self.blocks.collapsed_blocks.contains(block_id);
        let can_fold_inner =
            supports_source_folding(&entry.confirmed.lang) && !entry.draft_text.trim().is_empty();
        let b_col = block_id.to_string();
        let b_fold = block_id.to_string();
        let b_unfold = block_id.to_string();

        let mut items = vec![
            div()
                .w_full()
                .h(px(1.0))
                .my(px(2.0))
                .bg(pal.border_subtle)
                .into_any_element(),
            render_menu_item(
                ("ov-collapse", lid.0),
                if is_collapsed {
                    IconName::ChevronsUpDown
                } else {
                    IconName::ChevronsDownUp
                },
                if is_collapsed {
                    s.block_expand_card
                } else {
                    s.block_collapse_card
                },
                false,
                false,
                pal,
            )
            .on_hover(hover_close_sub())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.clear_overflow_menu_state();
                this.toggle_block_collapsed(&b_col, window, cx);
            }))
            .into_any_element(),
        ];
        if can_fold_inner {
            items.push(
                render_menu_item(
                    ("ov-fold-all", lid.0),
                    IconName::ChevronRight,
                    s.block_fold_all,
                    false,
                    false,
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    this.fold_all_in_block(&b_fold, cx);
                }))
                .into_any_element(),
            );
            items.push(
                render_menu_item(
                    ("ov-unfold-all", lid.0),
                    IconName::ChevronDown,
                    s.block_unfold_all,
                    false,
                    false,
                    pal,
                )
                .on_hover(hover_close_sub())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.clear_overflow_menu_state();
                    this.unfold_all_in_block(&b_unfold, cx);
                }))
                .into_any_element(),
            );
        }
        items
    }

    pub(super) fn compute_actual_layout_width_px(&self, viewport_w: f32) -> u32 {
        let sidebar_w = if self.sidebar_open && viewport_w >= 860.0 {
            self.prefs.sidebar_width.clamp(180.0, 320.0)
        } else {
            0.0
        };
        let drawer_w = if self.drawers.active_drawer != ActiveDrawer::None {
            420.0
        } else {
            0.0
        };
        (viewport_w - sidebar_w - drawer_w - 48.0)
            .clamp(120.0, 780.0)
            .round() as u32
    }

    pub(super) fn bump_plugin_output_rev(&mut self, block_id: &str) {
        let rev = self.plugins.next_plugin_output_rev;
        self.plugins.next_plugin_output_rev = self.plugins.next_plugin_output_rev.wrapping_add(1).max(1);
        self.plugins.plugin_output_revs.insert(block_id.to_string(), rev);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn card_layout_key(
        &self,
        entry: &BlockSyncEntry,
        mode: BlockViewMode,
        is_sealed_locked: bool,
        is_focused: bool,
        show_header_bar: bool,
        has_plugin_out: bool,
        is_dark: bool,
        cx: &App,
    ) -> CardLayoutKey {
        let has_quiet_status = !is_sealed_locked
            && (entry.conflict.is_some()
                || entry.unknown_outcome
                || entry.in_flight.is_some()
                || entry.is_dirty()
                || entry.is_locked());
        let has_status_strip = !show_header_bar && has_quiet_status;
        let plugin_fp = if has_plugin_out {
            self.plugins
                .plugin_output_revs
                .get(&entry.confirmed.id)
                .copied()
                .unwrap_or(1)
        } else {
            0
        };
        let is_collapsed = !is_sealed_locked && self.blocks.collapsed_blocks.contains(&entry.confirmed.id);
        let fold_fp = self.block_fold_fingerprint(&entry.confirmed.id, is_focused, cx);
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
            is_collapsed,
            fold_fp,
            line_number_tag: self.prefs.line_numbers.tag(),
            conflict_fp: conflict_fingerprint(&entry.conflict),
            plugin_fp,
            layout_width_px: self.compute_actual_layout_width_px(self.measure.last_viewport_width),
            rem_size_x10: self.measure.last_rem_size_x10,
            is_dark,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_card_height(
        &self,
        entry: &BlockSyncEntry,
        mode: BlockViewMode,
        pane_w: f32,
        is_sealed_locked: bool,
        is_focused: bool,
        show_header_bar: bool,
        has_plugin_out: bool,
        is_dark: bool,
        cx: &App,
    ) -> (CardLayoutKey, f32) {
        let key = self.card_layout_key(
            entry,
            mode,
            is_sealed_locked,
            is_focused,
            show_header_bar,
            has_plugin_out,
            is_dark,
            cx,
        );
        if key.is_collapsed {
            return (key, COLLAPSED_BLOCK_CARD_HEIGHT);
        }
        if !is_sealed_locked
            && let Some(cached) = self
                .measure
                .measured_card_heights
                .borrow()
                .get(&entry.confirmed.id)
            && cached.key == key
        {
            return (key, cached.height_px);
        }
        let fm_override = self
            .blocks
            .frontmatter_expanded_overrides
            .get(&entry.confirmed.id)
            .copied();
        let est = estimate_daemon_block_height_with_fm(
            entry,
            mode,
            pane_w,
            is_sealed_locked,
            is_focused,
            show_header_bar,
            has_plugin_out,
            fm_override,
        );
        (key, est)
    }

    pub(super) fn flush_pending_measured_heights(&mut self, cx: &mut Context<Self>) {
        let pending = std::mem::take(&mut *self.measure.pending_measured_updates.borrow_mut());
        if pending.is_empty() {
            return;
        }
        let pane_w = self.compute_center_pane_width(self.measure.last_viewport_width);
        let is_dark = EditorialPalette::from_cx(cx).is_dark;
        let ordered = self.sync.ordered_blocks();
        let scroll_offset = self.blocks.scroll_handle.offset();
        let viewport_top = (-f32::from(scroll_offset.y)).max(0.0);

        let mut cumulative_y = 0.0f32;
        let mut anchor_delta = 0.0f32;
        let mut focused_grew = false;
        let mut any_changed = false;

        for entry in ordered {
            let block_id = &entry.confirmed.id;
            let vm = self.effective_view_mode(entry);
            let is_sealed_locked = entry.is_locked() && self.vault.is_locked();
            let is_focused = self.blocks.focused_block_id.as_deref() == Some(block_id.as_str());
            let is_ov = self.menus.overflow_menu_block_id.as_deref() == Some(block_id.as_str());
            let has_header_bar = (is_focused || is_ov) && !is_sealed_locked;
            let has_plugin = self.has_block_plugin_footer(block_id, is_sealed_locked);
            let (cur_key, cur_h) = self.resolve_card_height(
                entry,
                vm,
                pane_w,
                is_sealed_locked,
                is_focused,
                has_header_bar,
                has_plugin,
                is_dark,
                cx,
            );
            if let Some(next) = pending.get(block_id)
                && next.key == cur_key
                && (next.height_px - cur_h).abs() >= 1.0
            {
                let delta = next.height_px - cur_h;
                if viewport_top > 0.5 && cumulative_y < viewport_top - 0.5 {
                    anchor_delta += delta;
                }
                if is_focused && delta > 0.5 {
                    focused_grew = true;
                }
                self.measure
                    .measured_card_heights
                    .borrow_mut()
                    .insert(block_id.clone(), *next);
                any_changed = true;
            }
            cumulative_y += cur_h;
        }

        if any_changed {
            if anchor_delta.abs() >= 1.0 && viewport_top > 0.5 {
                let next_y = (scroll_offset.y - px(anchor_delta)).min(px(0.0));
                self.blocks
                    .scroll_handle
                    .set_offset(point(scroll_offset.x, next_y));
                if let Some(open_y) = self.menus.overflow_menu_open_scroll_y.as_mut() {
                    *open_y = (*open_y - px(anchor_delta)).min(px(0.0));
                }
            }
            if focused_grew {
                self.blocks.pending_scroll_caret_into_view = true;
            }
            cx.notify();
        }
    }

    pub(super) fn compute_center_pane_width(&self, viewport_w: f32) -> f32 {
        let sidebar_w = if self.sidebar_open && viewport_w >= 860.0 {
            self.prefs.sidebar_width.clamp(180.0, 320.0)
        } else {
            0.0
        };
        let drawer_w = if self.drawers.active_drawer != ActiveDrawer::None {
            420.0
        } else {
            0.0
        };
        (viewport_w - sidebar_w - drawer_w).max(480.0)
    }
}
