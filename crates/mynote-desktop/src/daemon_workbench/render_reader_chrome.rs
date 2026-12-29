use super::*;
use crate::reader_capture::ReaderSegment;

const MIN_VALID_ARTICLE_EPOCH_MS: i64 = 946_684_800_000;

pub(super) fn format_reader_civil_datetime_ms(ts_ms: i64) -> Option<String> {
    if ts_ms < MIN_VALID_ARTICLE_EPOCH_MS {
        return None;
    }
    let secs = ts_ms / 1000;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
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
    Some(format!("{year:04}-{m:02}-{d:02} {hh:02}:{mm:02}"))
}

pub(super) fn resolve_reader_article_header_info(
    notebook_title: &str,
    entry: &BlockSyncEntry,
    projection: &crate::reader_capture::ReaderProjection,
    locale: Locale,
) -> (Option<String>, String) {
    if entry.is_locked() || projection.has_tier2_blocks {
        return (None, notebook_title.trim().to_string());
    }
    let s = t(locale);
    let lang_lower = entry.confirmed.lang.trim().to_ascii_lowercase();
    let is_markdown = matches!(lang_lower.as_str(), "markdown" | "md");
    let is_prose = is_markdown || matches!(lang_lower.as_str(), "html" | "plaintext" | "text" | "txt" | "");

    let leading_fm = is_markdown
        .then(|| crate::frontmatter::parse_leading_frontmatter(&entry.draft_text))
        .flatten();
    let fm_title = leading_fm
        .as_ref()
        .and_then(crate::frontmatter::frontmatter_primary_title);

    let standalone_title = fm_title.filter(|title| {
        let duplicate_after_fm = leading_fm.as_ref().is_some_and(|fm| {
            let after_fm = entry.draft_text[fm.byte_len..].trim_start();
            after_fm.starts_with('#')
                && projection
                    .toc
                    .first()
                    .is_some_and(|first_h| first_h.clean_title == *title)
        });
        !duplicate_after_fm
    });

    let mut meta_parts: Vec<String> = Vec::with_capacity(5);
    let nb = notebook_title.trim();
    if !nb.is_empty() {
        meta_parts.push(nb.to_string());
    }
    if !is_markdown {
        meta_parts.push(lang_display_name(&entry.confirmed.lang).to_string());
    }

    let body_slice = match leading_fm.as_ref() {
        Some(fm) if !entry.draft_text[fm.byte_len..].trim().is_empty() => &entry.draft_text[fm.byte_len..],
        _ => entry.draft_text.as_str(),
    };
    if is_prose {
        let char_count = body_slice.chars().filter(|c| !c.is_whitespace()).count();
        if char_count > 0 {
            meta_parts.push(format_count(s.reader_meta_chars, char_count));
        }
    } else {
        let line_count = entry.draft_text.lines().count();
        if line_count > 0 {
            meta_parts.push(format_count(s.reader_meta_lines, line_count));
        }
    }

    if projection.toc.len() >= 2 {
        meta_parts.push(format_count(s.reader_meta_sections, projection.toc.len()));
    }
    if let Some(updated) = format_reader_civil_datetime_ms(entry.confirmed.updated_at_ms) {
        meta_parts.push(updated);
    }

    (standalone_title, meta_parts.join(" · "))
}

impl DaemonWorkbenchView {
    pub(super) fn render_reader_article_header(
        &self,
        notebook_title: &str,
        entry: &BlockSyncEntry,
        projection: &crate::reader_capture::ReaderProjection,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !render_reader::reader_has_article_header(
            &projection.segments,
            entry.is_locked() || projection.has_tier2_blocks,
        ) {
            return None;
        }
        let s = t(self.prefs.locale);
        let (standalone_title, meta_line) =
            resolve_reader_article_header_info(notebook_title, entry, projection, self.prefs.locale);
        let status_badge = block_quiet_status(entry, entry.is_locked(), s, pal)
            .filter(|(_, _, is_vault)| !is_vault)
            .map(|(label, color, _)| (label, color));
        let bid_hdr_dbl = entry.confirmed.id.clone();

        Some(
            div()
                .id("reader-article-header")
                .debug_selector(|| "reader-article-header".to_string())
                .w_full()
                .max_w(px(MEASURE_READER_PROSE_PX))
                .px_3()
                .pt_1()
                .pb_1()
                .flex()
                .flex_col()
                .gap_1p5()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        if ev.click_count >= 2 {
                            this.exit_reader_and_edit_block(&bid_hdr_dbl, window, cx);
                        }
                    }),
                )
                .when_some(standalone_title, |el, title| {
                    el.child(
                        div()
                            .id("reader-article-title")
                            .debug_selector(|| "reader-article-title".to_string())
                            .text_size(px(SIZE_DISPLAY))
                            .line_height(relative(LH_DISPLAY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(title),
                    )
                })
                .when(!meta_line.is_empty() || status_badge.is_some(), |el| {
                    el.child(
                        div()
                            .id("reader-article-meta")
                            .debug_selector(|| "reader-article-meta".to_string())
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .text_size(px(SIZE_CAPTION))
                            .line_height(relative(LH_UI))
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .when(!meta_line.is_empty(), |row| row.child(meta_line))
                            .when_some(status_badge, |row, (label, color)| {
                                row.child(
                                    div()
                                        .text_color(color)
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(label),
                                )
                            }),
                    )
                })
                .into_any_element(),
        )
    }

    pub(super) fn attach_focus_reader_actions_overlay(
        &self,
        reader_body: gpui_kit::Div,
        entry: &BlockSyncEntry,
        projection: &crate::reader_capture::ReaderProjection,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let s = t(self.prefs.locale);
        let block_id = entry.confirmed.id.clone();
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
                    ReaderSegment::Markdown { markdown, .. } => Some(markdown.as_str()),
                    ReaderSegment::CodeBlock { fenced_markdown, .. } => Some(fenced_markdown.as_str()),
                    ReaderSegment::Tier2Placeholder { .. } => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        });
        let can_share = !projection.has_tier2_blocks || !self.vault.is_locked();
        let bid_edit = block_id.clone();
        let bid_copy = block_id.clone();
        let bid_copy_id = block_id.clone();
        let bid_share = block_id.clone();
        let bid_hist = block_id;
        let is_blk_locked = entry.is_locked();

        let menu_sep = |pal: &EditorialPalette| div().w_full().h(px(1.0)).my(px(3.0)).bg(pal.border_subtle);

        let mut actions_card = ui_popover_surface("reader-actions-popover", R_POPOVER, pal)
            .debug_selector(|| "reader-actions-popover".to_string())
            .absolute()
            .top(px(4.0))
            .right(px(12.0))
            .w(px(236.0))
            .p(px(5.0))
            .flex()
            .flex_col()
            .gap(px(2.0));

        if !projection.has_tier2_blocks {
            actions_card = actions_card.child(
                ui_menu_item(
                    "reader-act-edit",
                    IconName::SquarePen,
                    s.reader_edit_block,
                    false,
                    false,
                    pal,
                )
                .debug_selector(|| "reader-act-edit".to_string())
                .child(div().flex_shrink_0().child(ui_keycap("E", pal)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.overlays.reader.close_actions_menu();
                    this.exit_reader_and_edit_block(&bid_edit, window, cx);
                })),
            );
        }

        actions_card = actions_card.child(
            ui_menu_item("reader-act-copy", IconName::Copy, s.block_copy, false, false, pal)
                .debug_selector(|| "reader-act-copy".to_string())
                .child(
                    div()
                        .flex_shrink_0()
                        .child(ui_keycap(format_shortcut("Mod+Shift+C"), pal)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.overlays.reader.close_actions_menu();
                    if let Some(e) = this.sync.block(&bid_copy)
                        && !e.is_locked()
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(e.draft_text.clone()));
                        this.push_toast(t(this.prefs.locale).block_toast_copied, window, cx);
                    }
                    cx.notify();
                })),
        );

        actions_card = actions_card.child(
            ui_menu_item(
                "reader-act-copy-id",
                IconName::Hash,
                s.block_copy_id,
                false,
                false,
                pal,
            )
            .debug_selector(|| "reader-act-copy-id".to_string())
            .child(
                div()
                    .flex_shrink_0()
                    .child(ui_keycap(format_shortcut("Mod+Alt+C"), pal)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.overlays.reader.close_actions_menu();
                this.copy_block_id_to_clipboard(&bid_copy_id, window, cx);
                cx.notify();
            })),
        );

        if can_share {
            actions_card = actions_card.child(
                ui_menu_item(
                    "reader-act-share",
                    IconName::Share2,
                    s.reader_share_block,
                    false,
                    false,
                    pal,
                )
                .debug_selector(|| "reader-act-share".to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.overlays.reader.close_actions_menu();
                    this.open_share_block_modal(bid_share.clone(), cx);
                })),
            );
        }

        if let Some(combined_md) = export_markdown {
            actions_card = actions_card.child(
                ui_menu_item(
                    "reader-act-export-html",
                    IconName::FileText,
                    s.reader_export_html,
                    false,
                    false,
                    pal,
                )
                .debug_selector(|| "reader-act-export-html".to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.overlays.reader.close_actions_menu();
                    this.flush_dirty_blocks();
                    this.overlays.reader.plugin_output = None;
                    let req_seq = this.next_plugin_req_seq();
                    this.bridge.send(BgCommand::InvokeTier1Plugin {
                        req_seq,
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
            );
        }

        actions_card = actions_card
            .child(menu_sep(pal))
            .child(
                ui_menu_item(
                    "reader-act-history",
                    IconName::Clock,
                    s.block_history,
                    false,
                    false,
                    pal,
                )
                .debug_selector(|| "reader-act-history".to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.overlays.reader.close_actions_menu();
                    this.blocks.focused_block_id = Some(bid_hist.clone());
                    this.drawers.active_drawer = ActiveDrawer::History;
                    this.bridge.send(BgCommand::LoadBlockHistory {
                        block_id: bid_hist.clone(),
                        is_locked: is_blk_locked,
                    });
                    cx.notify();
                })),
            )
            .child(
                ui_menu_item(
                    "reader-act-palette",
                    IconName::Search,
                    s.shortcuts_item_command_palette,
                    false,
                    false,
                    pal,
                )
                .debug_selector(|| "reader-act-palette".to_string())
                .child(
                    div()
                        .flex_shrink_0()
                        .child(ui_keycap(format_shortcut("Mod+K"), pal)),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.overlays.reader.close_actions_menu();
                    this.open_command_palette(window, cx);
                })),
            )
            .child(
                ui_menu_item(
                    "reader-act-prefs",
                    IconName::SlidersHorizontal,
                    s.reader_preferences,
                    false,
                    false,
                    pal,
                )
                .debug_selector(|| "reader-act-prefs".to_string())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.overlays.reader.close_actions_menu();
                    this.overlays.recording_hotkey_slot = None;
                    this.overlays.active_modal = ActiveModal::AppearancePopover;
                    cx.notify();
                })),
            )
            .child(menu_sep(pal))
            .child(
                ui_menu_item(
                    "reader-act-exit",
                    IconName::X,
                    s.topbar_reader_exit,
                    false,
                    false,
                    pal,
                )
                .debug_selector(|| "reader-act-exit".to_string())
                .child(div().flex_shrink_0().child(ui_keycap("Esc", pal)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.overlays.reader.close_actions_menu();
                    this.toggle_reader_mode(window, cx);
                })),
            );

        reader_body
            .child(
                div()
                    .id("reader-actions-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.overlays.reader.close_actions_menu();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .child(actions_card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_with(lang: &str, content: &str, updated_at_ms: i64, is_locked: bool) -> BlockSyncEntry {
        BlockSyncEntry::from_dto(BlockDto {
            id: "blk-meta".to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Reading Room".to_string()),
            position: "a0".to_string(),
            lang: lang.to_string(),
            is_locked,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-1".to_string()],
            display_op_id: Some("op-1".to_string()),
            has_conflict: false,
            content: Some(content.to_string()),
            versions: vec![],
            updated_at_ms,
        })
    }

    #[test]
    fn article_header_avoids_duplicate_h1_and_extracts_frontmatter_title_and_stats() {
        // 1. Leading ATX H1 -> no duplicate standalone title, clean prose stats + section count + date.
        let md_h1 = "# Architecture Overview\n\nBody paragraph.\n\n## Details\n\nMore prose.";
        let e1 = entry_with("markdown", md_h1, 1_760_000_000_000, false);
        let p1 = DaemonWorkbenchView::project_reader_entry(&e1);
        let (title1, meta1) = resolve_reader_article_header_info("Reading Room", &e1, &p1, Locale::ZhCn);
        assert_eq!(title1, None);
        assert!(meta1.contains("Reading Room"), "{meta1}");
        assert!(meta1.contains("2 节"), "{meta1}");
        assert!(meta1.contains("2025-10-09"), "{meta1}");
        assert!(
            !meta1.contains("Markdown"),
            "Markdown language badge omitted for prose: {meta1}"
        );

        // 2. Frontmatter title without matching leading H1 -> renders standalone title.
        let md_fm = "---\ntitle: Deep Dive Spec\ntags: [gpui]\n---\n\nIntro paragraph without H1.";
        let e2 = entry_with("markdown", md_fm, 0, false);
        let p2 = DaemonWorkbenchView::project_reader_entry(&e2);
        let (title2, meta2) = resolve_reader_article_header_info("Notes", &e2, &p2, Locale::En);
        assert_eq!(title2.as_deref(), Some("Deep Dive Spec"));
        assert!(meta2.contains("Notes"), "{meta2}");
        assert!(meta2.contains("chars"), "{meta2}");
        assert!(!meta2.contains("1970"), "synthetic timestamp 0 omitted: {meta2}");

        // 3. Frontmatter title followed immediately by matching `# Deep Dive Spec` -> suppressed to prevent duplication.
        let md_fm_dup = "---\ntitle: Deep Dive Spec\n---\n\n# Deep Dive Spec\n\nBody.";
        let e3 = entry_with("markdown", md_fm_dup, 1, false);
        let p3 = DaemonWorkbenchView::project_reader_entry(&e3);
        let (title3, _) = resolve_reader_article_header_info("Notes", &e3, &p3, Locale::En);
        assert_eq!(title3, None);

        // 4. Code block -> shows language label and line count, never leaks locked Tier 2 content.
        let e_code = entry_with("rust", "fn main() {\n    println!(\"hi\");\n}", 1, false);
        let p_code = DaemonWorkbenchView::project_reader_entry(&e_code);
        let (title_c, meta_c) = resolve_reader_article_header_info("Scratch", &e_code, &p_code, Locale::ZhCn);
        assert_eq!(title_c, None);
        assert!(meta_c.contains("Rust"), "{meta_c}");
        assert!(meta_c.contains("3 行"), "{meta_c}");

        let e_locked = entry_with(
            "markdown",
            "---\ntitle: Secret\n---\nSecret",
            1_760_000_000_000,
            true,
        );
        let p_locked = DaemonWorkbenchView::project_reader_entry(&e_locked);
        let (title_l, meta_l) = resolve_reader_article_header_info("Vault", &e_locked, &p_locked, Locale::En);
        assert_eq!(title_l, None);
        assert_eq!(meta_l, "Vault");
    }
}
