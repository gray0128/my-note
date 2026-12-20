use super::*;

impl DaemonWorkbenchView {
    pub(super) fn render_focus_reader_surface(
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
            .drawers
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
                    crate::reader_capture::ReaderSegment::CodeBlock { fenced_markdown, .. } => {
                        Some(fenced_markdown.as_str())
                    }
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
                                    this.overlays.reader_plugin_output = None;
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
            if self.overlays.reader_anchor_idx > 0 {
                toc_row = toc_row.child(
                    UiButton::new("reader-toc-reset")
                        .secondary()
                        .compact()
                        .pill()
                        .icon(IconName::ArrowUp)
                        .label(s.reader_toc_top)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overlays.reader_anchor_idx = 0;
                            cx.notify();
                        })),
                );
            }
            for (t_ix, item) in projection.toc.iter().take(18).enumerate() {
                let target_idx = item.block_idx;
                let is_active = self.overlays.reader_anchor_idx == target_idx;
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
                            this.overlays.reader_anchor_idx = target_idx;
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

        if let Some((ref plugin_id, ref result)) = self.overlays.reader_plugin_output {
            let e_dis = cx.entity().clone();
            let e_cpy = cx.entity().clone();
            let callbacks = PluginActionCallbacks::default()
                .with_dismiss(move |_win, cx| {
                    e_dis.update(cx, |this, cx| {
                        this.overlays.reader_plugin_output = None;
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
                self.blocks.mermaid_cache.clone(),
                self.blocks.security_audit.clone(),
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
                .overlays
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
                        let piclist_resolver =
                            self.bridge.piclist.markdown_resolver(self.bridge.cmd_tx.clone());
                        let md_view = build_safe_markdown_view_with_piclist(
                            ("reader-md", *block_idx as u64),
                            markdown,
                            self.blocks.mermaid_cache.clone(),
                            self.blocks.security_audit.clone(),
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
                            self.blocks.mermaid_cache.clone(),
                            self.blocks.security_audit.clone(),
                            pal.is_dark,
                            self.prefs.locale,
                        )
                        .selectable(true);
                        let bid_dbl = block_id.clone();
                        article =
                            article.child(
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
                                    .child(div().w_full().flex().items_center().pb_1().child(
                                        div().text_xs().text_color(pal.text_muted).child(lang.clone()),
                                    ))
                                    .child(md_view),
                            );
                    }
                }
            }
        }

        page.child(
            div()
                .id(("focus-reader-scroll", self.overlays.reader_anchor_idx))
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
        self.overlays.recording_hotkey_slot = None;
        self.clear_overflow_menu_state();
        self.menus.sidebar_menu_buffer_id = None;
        self.overlays.quick_capture.scrub();
        self.overlays.quick_capture.summoned_from_hidden = summoned_from_hidden;
        self.inputs.quick_capture_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });
        self.overlays.active_modal = ActiveModal::QuickCapture;
        cx.notify();
    }

    pub(super) fn close_quick_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hide_after = self.overlays.quick_capture.summoned_from_hidden;
        self.overlays.quick_capture.scrub();
        self.inputs
            .quick_capture_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.overlays.active_modal = ActiveModal::None;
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

    pub(super) fn on_quick_capture_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        self.overlays.quick_capture.query = query.clone();
        self.overlays.quick_capture.selected_index = 0;
        self.overlays.quick_capture.local_hits.clear();
        self.overlays.quick_capture.remote_hits.clear();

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
                self.overlays.quick_capture.local_hits.push(QuickCaptureHit {
                    block_id: entry.confirmed.id.clone(),
                    buffer_id: entry.confirmed.buffer_id.clone(),
                    buffer_name: active_buf_name.clone(),
                    lang: entry.confirmed.lang.clone(),
                    preview,
                });
                if self.overlays.quick_capture.local_hits.len() >= 8 {
                    break;
                }
            }
        }

        // 2. Cross-notebook Tier-1 FTS5 query via Daemon `/v1/local/search`.
        self.overlays.quick_capture.search_req_seq =
            self.overlays.quick_capture.search_req_seq.wrapping_add(1);
        self.bridge.send(BgCommand::SearchBlocks {
            req_seq: self.overlays.quick_capture.search_req_seq,
            query: trimmed.to_string(),
            limit: 12,
        });
        cx.notify();
    }

    pub(super) fn jump_from_quick_capture(
        &mut self,
        buffer_id: &str,
        block_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.quick_capture.scrub();
        self.inputs
            .quick_capture_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.overlays.active_modal = ActiveModal::None;
        self.close_reader_mode();
        if self.blocks.view_modes.get(block_id) == Some(&BlockViewMode::Preview) {
            self.blocks.view_modes.remove(block_id);
        }

        if self.sync.active_buffer_id() == Some(buffer_id) {
            self.scroll_to_block(block_id);
            let _ = self.focus_block(block_id, window, cx);
        } else {
            self.overlays.pending_jump_after_buffer_load = Some(block_id.to_string());
            self.switch_buffer(buffer_id.to_string(), cx);
        }
        cx.notify();
    }

    pub(super) fn submit_quick_capture(
        &mut self,
        force_append: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.overlays.quick_capture.query.clone();
        let Some(payload) = crate::reader_capture::parse_quick_capture_input(&query) else {
            return;
        };
        let hits = if payload.force_capture {
            Vec::new()
        } else {
            self.overlays.quick_capture.merged_hits()
        };

        if !force_append && !payload.force_capture && self.overlays.quick_capture.selected_index < hits.len()
        {
            let target = hits[self.overlays.quick_capture.selected_index].clone();
            self.jump_from_quick_capture(&target.buffer_id, &target.block_id, window, cx);
            return;
        }

        let target_buf = self.prefs.effective_default_buffer();
        let notice = format_placeholders(
            t(self.prefs.locale).quick_capture_saved_toast,
            &[("buffer", target_buf.as_str())],
        );
        let hide_after = self.overlays.quick_capture.summoned_from_hidden;
        self.bridge.send(BgCommand::AppendTier1ToNamedBuffer {
            buffer_name: target_buf,
            lang: payload.lang,
            content: payload.body,
            switch_and_focus: !hide_after,
            notice: Some(notice),
        });
        self.close_quick_capture(window, cx);
    }

    pub(super) fn save_default_buffer_pref(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.inputs.default_buffer_pref_input.read(cx).value().to_string();
        let clean = DesktopPrefs::sanitize_default_buffer_name(&raw);
        self.prefs.default_buffer = clean.clone();
        self.prefs.save();
        self.inputs
            .default_buffer_pref_input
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
        let Some(bid) = self.blocks.focused_block_id.as_ref() else {
            return Ok(None);
        };
        let Some(entry) = self.sync.block(bid) else {
            return Ok(None);
        };
        let selected_slice: Option<String> = self
            .blocks
            .id_map
            .get(bid)
            .and_then(|&lid| self.blocks.editor_pool.get(lid))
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

    pub fn add_selection_to_default_buffer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_menus();
        let s = t(self.prefs.locale);
        let Some(bid) = self.blocks.focused_block_id.clone() else {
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
            .blocks
            .id_map
            .get(&bid)
            .and_then(|&lid| self.blocks.editor_pool.get(lid))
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

    pub(super) fn append_raw_excerpt_to_default_buffer(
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

        if self.conn.fresh_onboarding {
            self.deliver_excerpt_feedback(HudTone::Error, s.excerpt_not_initialized_toast, bg, window, cx);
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

    pub(super) fn handle_dismiss_top_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        // 9-layer Escape dismissal stack:
        // 1) Vim Visual/Insert -> Normal
        if self.blocks.vim.enabled && !matches!(self.blocks.vim.mode, VimMode::Normal) {
            self.blocks.vim.mode = VimMode::Normal;
            cx.notify();
            return;
        }
        // 2a) Block overflow Plugins submenu -> primary overflow menu
        if self.menus.overflow_plugins_submenu_open {
            self.menus.overflow_plugins_submenu_open = false;
            self.menus.overflow_plugin_filter_query.clear();
            self.inputs
                .overflow_plugin_filter_input
                .update(cx, |st, cx| st.set_value("", window, cx));
            *self.menus.overflow_plugins_submenu_bounds.borrow_mut() = None;
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        // 2b) Inline block overflow menu, sidebar buffer menu & new-block type menu
        if self.clear_overflow_menu_state()
            || self.menus.sidebar_menu_buffer_id.take().is_some()
            || std::mem::take(&mut self.menus.new_block_menu_open)
        {
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        // 3) Clipboard image lightbox
        if self.drawers.clipboard_drawer.lightbox_clip_id.take().is_some() {
            self.drawers.clipboard_drawer.lightbox_loading = false;
            self.drawers.clipboard_drawer.lightbox_error = None;
            cx.notify();
            return;
        }
        // 4) Trash / Device pending confirmations
        if self.drawers.trash_panel.pending_confirm.take().is_some()
            || self.drawers.devices_panel.pending_confirm.take().is_some()
        {
            cx.notify();
            return;
        }
        // 5) Active modal (CommandPalette, QuickCapture, BufferSwitcher, Shortcuts, Plugins, Vault, Appearance, etc.)
        if self.overlays.active_modal != ActiveModal::None {
            if self.overlays.active_modal == ActiveModal::QuickCapture {
                self.close_quick_capture(window, cx);
                return;
            }
            if self.overlays.active_modal == ActiveModal::VaultDialog {
                self.close_vault_panel(window, cx);
            } else {
                self.overlays.recording_hotkey_slot = None;
                self.overlays.active_modal = ActiveModal::None;
            }
            if let Some(bid) = self.blocks.focused_block_id.clone() {
                if let Some(&lid) = self.blocks.id_map.get(&bid)
                    && let Some(ed) = self.blocks.editor_pool.get(lid).cloned()
                {
                    ed.update(cx, |st, cx| st.focus(window, cx));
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
        if self.overlays.find_bar.open {
            self.overlays.find_bar.open = false;
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        // 8) Active right drawer
        if self.drawers.active_drawer != ActiveDrawer::None {
            self.drawers.active_drawer = ActiveDrawer::None;
            cx.notify();
            return;
        }
        // 8b) Focus Reader Mode -> return to editing that block
        if let Some(prev_bid) = self.overlays.reader_block_id.take() {
            self.overlays.reader_anchor_idx = 0;
            self.overlays.reader_plugin_output = None;
            self.blocks.focused_block_id = Some(prev_bid);
            self.restore_editor_focus(window, cx);
            cx.notify();
            return;
        }
        // 9) Clear block focus
        if self.blocks.focused_block_id.take().is_some() {
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn handle_root_key_down(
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
        if self.overlays.active_modal == ActiveModal::QuickCapture {
            let parsed = crate::reader_capture::parse_quick_capture_input(&self.overlays.quick_capture.query);
            let hit_len = if parsed.as_ref().is_some_and(|p| p.force_capture) {
                0
            } else {
                self.overlays.quick_capture.merged_hits().len()
            };
            let total_rows = hit_len + usize::from(parsed.is_some());
            if total_rows > 0 && key == "down" {
                self.overlays.quick_capture.selected_index =
                    (self.overlays.quick_capture.selected_index + 1) % total_rows;
                cx.stop_propagation();
                cx.notify();
                return;
            } else if total_rows > 0 && key == "up" {
                self.overlays.quick_capture.selected_index =
                    if self.overlays.quick_capture.selected_index == 0 {
                        total_rows - 1
                    } else {
                        self.overlays.quick_capture.selected_index - 1
                    };
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        // Command palette arrow / Enter navigation (auto-skipping disabled items)
        if self.overlays.active_modal == ActiveModal::CommandPalette {
            if key == "down" {
                self.overlays.command_palette.step_selection(1);
                cx.stop_propagation();
                cx.notify();
                return;
            } else if key == "up" {
                self.overlays.command_palette.step_selection(-1);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        // Buffer switcher navigation + Alt+Up/Down reorder + F2 rename + keyboard-selectable create row
        if self.overlays.active_modal == ActiveModal::BufferSwitcher {
            let buffers = self.sync.buffers();
            let ranked = self.overlays.buffer_switcher.rank_buffers(buffers);
            let q_trimmed = self.overlays.buffer_switcher.query.trim();
            let has_create =
                !q_trimmed.is_empty() && !buffers.iter().any(|b| b.name.eq_ignore_ascii_case(q_trimmed));
            let total_rows = ranked.len() + usize::from(has_create);
            if m.alt && (key == "up" || key == "down") && q_trimmed.is_empty() {
                if let Some((_, buf)) = ranked.get(self.overlays.buffer_switcher.selected_index) {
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
                            self.overlays.buffer_switcher.selected_index =
                                (self.overlays.buffer_switcher.selected_index as isize + dir)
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
                self.overlays.buffer_switcher.selected_index =
                    (self.overlays.buffer_switcher.selected_index + 1) % total_rows;
                cx.stop_propagation();
                cx.notify();
                return;
            } else if key == "up" && total_rows > 0 {
                self.overlays.buffer_switcher.selected_index =
                    if self.overlays.buffer_switcher.selected_index == 0 {
                        total_rows - 1
                    } else {
                        self.overlays.buffer_switcher.selected_index - 1
                    };
                cx.stop_propagation();
                cx.notify();
                return;
            } else if key == "f2"
                && let Some((_, buf)) = ranked.get(self.overlays.buffer_switcher.selected_index)
            {
                let bid = buf.id.clone();
                let bname = buf.name.clone();
                self.inputs.buffer_name_input.update(cx, |state, cx| {
                    state.set_value(bname.clone(), window, cx);
                    state.focus(window, cx);
                });
                self.overlays.active_modal = ActiveModal::RenameBuffer {
                    buffer_id: bid,
                    current_name: bname,
                };
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        // Soft-wrap cross-block Up/Down + Vim modal routing when a block editor is focused
        if self.overlays.active_modal == ActiveModal::None
            && let Some(focused_id) = self.blocks.focused_block_id.clone()
            && let Some(&lid) = self.blocks.id_map.get(&focused_id)
            && let Some(editor) = self.blocks.editor_pool.get(lid).cloned()
        {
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

            if self.blocks.vim.enabled {
                let cmd = self.blocks.vim.handle_key(
                    key, m.shift, m.control, m.platform, m.alt, false, cursor, at_top, at_bottom,
                );
                if self.apply_vim_command(cmd, &focused_id, &editor, &text_val, cursor, window, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            } else if !m.platform && !m.control && !m.alt && !m.shift {
                if key == "up" && at_top {
                    self.blocks.goal_column = Some(pos.character as usize);
                    self.focus_adjacent_block(-1, window, cx);
                    cx.stop_propagation();
                } else if key == "down" && at_bottom {
                    self.blocks.goal_column = Some(pos.character as usize);
                    self.focus_adjacent_block(1, window, cx);
                    cx.stop_propagation();
                }
            }
        }
    }

    pub(super) fn handle_capture_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.active_modal != ActiveModal::None || self.overlays.find_bar.open {
            return;
        }
        let Some(focused_id) = self.blocks.focused_block_id.clone() else {
            return;
        };
        let Some(&lid) = self.blocks.id_map.get(&focused_id) else {
            return;
        };
        let Some(editor) = self.blocks.editor_pool.get(lid).cloned() else {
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

        if self.blocks.vim.enabled && !matches!(self.blocks.vim.mode, VimMode::Insert) {
            if !m.platform && !m.control && !m.alt {
                let cmd = self.blocks.vim.handle_key(
                    key, m.shift, m.control, m.platform, m.alt, false, cursor, at_top, at_bottom,
                );
                if self.apply_vim_command(cmd, &focused_id, &editor, &text_val, cursor, window, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        } else if !m.platform && !m.control && !m.alt && !m.shift {
            if key == "up" && at_top {
                self.blocks.goal_column = Some(pos.character as usize);
                self.focus_adjacent_block(-1, window, cx);
                cx.stop_propagation();
            } else if key == "down" && at_bottom {
                self.blocks.goal_column = Some(pos.character as usize);
                self.focus_adjacent_block(1, window, cx);
                cx.stop_propagation();
            }
        }
    }

    pub(super) fn handle_block_editor_paste(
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

    pub(super) fn handle_block_external_paths_drop(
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
            .blocks
            .id_map
            .get(block_id)
            .and_then(|&lid| self.blocks.editor_pool.get(lid).cloned())
            .filter(|_| self.blocks.focused_block_id.as_deref() == Some(block_id));
        self.dispatch_piclist_payload(block_id, live_editor.as_ref(), payload, window, cx)
    }

    pub(super) fn dispatch_piclist_payload(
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
            if let Some(&lid) = self.blocks.id_map.get(block_id)
                && let Some(ed) = self.blocks.editor_pool.get(lid).cloned()
            {
                ed.update(cx, |state, cx| {
                    state.set_value(buf.clone(), window, cx);
                });
            }
            buf
        };

        self.on_editor_text_changed(block_id, updated);
        self.measure.measured_card_heights.borrow_mut().clear();
        self.conn.status_note = SharedString::from(if is_zh {
            "正在上传图片至 PicList…"
        } else {
            "Uploading image to PicList…"
        });
        for cmd in commands {
            self.bridge.send(cmd);
        }
        true
    }

    pub(super) fn piclist_block_eligibility_error(&self, entry: &BlockSyncEntry) -> Option<String> {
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

    pub(super) fn apply_piclist_upload_outcome(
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
            .blocks
            .id_map
            .get(block_id)
            .and_then(|&lid| self.blocks.editor_pool.get(lid).cloned());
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
            self.blocks.pending_debounces.remove(block_id);
            self.dispatch_save_for_block(block_id);
            self.measure.measured_card_heights.borrow_mut().clear();
        }
        self.push_toast(toast_msg, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_vim_command(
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
                    self.blocks.vim.yank_register = slice.clone();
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
                    self.blocks.vim.yank_register = line.clone();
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
                if !self.blocks.vim.yank_register.is_empty() {
                    let mut updated = text.to_string();
                    let insert_at = cursor.min(updated.len());
                    updated.insert_str(insert_at, &self.blocks.vim.yank_register);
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
}
