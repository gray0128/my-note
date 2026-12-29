use super::*;

pub(super) fn evaluate_window_close_wrapper(
    quit_requested: bool,
    exit_guard: ExitGuard,
    locale: Locale,
) -> LifecycleDecision {
    crate::platform_shell::evaluate_window_close_localized(quit_requested, exit_guard, locale)
}

pub(super) fn replace_occurrences(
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

pub(super) fn lang_display_name(lang: &str) -> &'static str {
    for &(id, label) in SUPPORTED_LANGUAGES {
        if id.eq_ignore_ascii_case(lang) {
            return label;
        }
    }
    "Plain Text"
}

pub(super) fn supports_rich_view_mode(lang: &str) -> bool {
    matches!(
        lang.trim().to_ascii_lowercase().as_str(),
        "markdown" | "md" | "mermaid" | "html"
    )
}

pub(super) fn block_editor_placeholder(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "点击开始记录...",
        Locale::En => "Click to write...",
    }
}

/// Wrap `code` in a fenced code block whose backtick run is strictly longer than
/// any contiguous run of backticks inside `code`, so nested ```` ``` ```` fences
/// never break rendering.
pub(super) fn wrap_fenced_code(lang: &str, code: &str) -> String {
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
pub(super) fn render_menu_item(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    label: &'static str,
    danger: bool,
    disabled: bool,
    pal: &EditorialPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    ui_menu_item(id, icon, label, danger, disabled, pal)
}

pub(super) fn render_vault_hint_chip(
    lid: u64,
    label: SharedString,
    color: gpui_kit::Hsla,
    tooltip_text: &'static str,
    pal: &EditorialPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let tip = SharedString::from(tooltip_text);
    div()
        .id(("blk-vault-hint", lid))
        .mr_1()
        .max_w(px(280.0))
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(R_CTRL_SM))
        .flex()
        .items_center()
        .gap_1()
        .text_xs()
        .text_color(color)
        .cursor_pointer()
        .hover(|h| h.bg(pal.amber_soft))
        .active(|a| a.bg(pal.amber_soft_hover))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(
            Icon::new(IconName::ShieldCheck)
                .with_size(px(12.0))
                .text_color(color),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label),
        )
}

pub(super) fn render_block_status_strip(
    label: SharedString,
    color: gpui_kit::Hsla,
    is_vault: bool,
) -> gpui_kit::Div {
    div()
        .h(px(22.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_1()
        .px(px(BLOCK_BODY_PX))
        .pt(px(4.0))
        .text_xs()
        .text_color(color)
        .when(is_vault, |el| {
            el.child(
                Icon::new(IconName::ShieldCheck)
                    .with_size(px(12.0))
                    .text_color(color),
            )
        })
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label),
        )
}

pub(super) fn block_quiet_status(
    entry: &BlockSyncEntry,
    is_sealed_locked: bool,
    s: &'static crate::i18n::CopyStrings,
    pal: &EditorialPalette,
) -> Option<(SharedString, gpui_kit::Hsla, bool)> {
    if is_sealed_locked {
        None
    } else if entry.conflict.is_some() {
        Some((SharedString::from(s.conflict_badge), pal.red, false))
    } else if entry.unknown_outcome {
        Some((SharedString::from(s.block_dirty_save_failed), pal.red, false))
    } else if entry.in_flight.is_some() || entry.is_dirty() {
        Some((SharedString::from(s.block_dirty_unsaved), pal.text_muted, false))
    } else if entry.is_locked() {
        let label = match entry.effective_public_hint() {
            Some(hint) => SharedString::from(format!("{hint} · {}", s.vault_badge_unlocked)),
            None => SharedString::from(s.vault_badge_unlocked),
        };
        Some((label, pal.amber, true))
    } else {
        None
    }
}

pub(super) fn strip_ordered_list_prefix(s: &str) -> Option<&str> {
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
pub(super) fn markdown_line_indent_and_list_marker(raw_line: &str) -> (f32, bool) {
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
pub(super) fn markdown_reading_visual_units(raw_line: &str) -> f32 {
    let mut s = raw_line.trim_start();
    // Strip leading blockquote markers
    while let Some(rest) = s.strip_prefix('>') {
        s = rest.trim_start();
    }
    // Strip ATX heading prefix (`# ` .. `###### `)
    let hashes = s.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes)
        && let Some(rest) = s[hashes..].strip_prefix(' ')
    {
        s = rest.trim_start();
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
                if close_bracket + 1 < bytes.len()
                    && bytes[close_bracket + 1] == b'('
                    && let Some(rel_paren) = s[close_bracket + 2..].find(')')
                {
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

pub(super) fn estimate_wrapped_lines(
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

#[cfg(test)]
pub(super) fn estimate_daemon_block_height(
    entry: &BlockSyncEntry,
    mode: BlockViewMode,
    pane_w: f32,
    is_sealed_locked: bool,
    is_focused: bool,
    show_header_bar: bool,
    has_plugin_out: bool,
) -> f32 {
    estimate_daemon_block_height_with_fm(
        entry,
        mode,
        pane_w,
        is_sealed_locked,
        is_focused,
        show_header_bar,
        has_plugin_out,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn estimate_daemon_block_height_with_fm(
    entry: &BlockSyncEntry,
    mode: BlockViewMode,
    pane_w: f32,
    is_sealed_locked: bool,
    is_focused: bool,
    show_header_bar: bool,
    has_plugin_out: bool,
    fm_expanded_override: Option<bool>,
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
    let estimate_reading_h = |col_w: f32| -> f32 {
        if is_markdown && let Some(fm) = crate::frontmatter::parse_leading_frontmatter(&entry.draft_text) {
            let rest = &entry.draft_text[fm.byte_len..];
            let has_body = !rest.trim().is_empty();
            let expanded = fm_expanded_override
                .unwrap_or_else(|| crate::frontmatter::frontmatter_default_expanded(&fm, has_body));
            let fm_h = crate::frontmatter::estimate_frontmatter_height_px(&fm, expanded, col_w);
            if has_body {
                let (lines, head) = estimate_wrapped_lines(rest, col_w, 7.4, true);
                fm_h + 12.0 + lines * line_h + head
            } else {
                fm_h
            }
        } else {
            let (lines, head) = estimate_wrapped_lines(&entry.draft_text, col_w, 7.4, is_markdown);
            lines * line_h + head
        }
    };

    let body_content_h = match mode {
        BlockViewMode::Split => {
            let split_col_w = ((card_w - 1.0) * 0.5 - 32.0).max(160.0);
            let (src_lines, _) = estimate_wrapped_lines(&entry.draft_text, split_col_w, 7.4, false);
            (src_lines * line_h).max(estimate_reading_h(split_col_w))
        }
        BlockViewMode::Preview => estimate_reading_h(content_w),
        BlockViewMode::Source => {
            // Unfocused Markdown renders as reading view; focused Source renders raw editor text.
            if !is_focused && is_markdown {
                estimate_reading_h(content_w)
            } else {
                let (lines, _) = estimate_wrapped_lines(&entry.draft_text, content_w, 7.4, false);
                lines * line_h
            }
        }
    };

    let min_h = if show_header_bar { 82.0 } else { 48.0 };
    (28.0 + body_content_h + chrome_extra).clamp(min_h, 60_000.0)
}

pub(super) fn highlight_json_tokens(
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
            while i < len && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'+' | b'-')) {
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

pub(super) fn leak_or_static_lang(lang: &str) -> &'static str {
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

pub fn format_short_block_id(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() > 14 {
        let head: String = chars[..8].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}…{tail}")
    } else {
        id.to_string()
    }
}

pub(super) fn format_copy_block_id_tooltip(label: &str, block_id: &str, shortcut: Option<&str>) -> String {
    let short = format_short_block_id(block_id);
    match shortcut {
        Some(sc) => format!("{label} · {short} ({})", format_shortcut(sc)),
        None => format!("{label} · {short}"),
    }
}

pub(super) fn render_overflow_copy_id_item(
    lid: u64,
    block_id: &str,
    label: &'static str,
    mono_font: SharedString,
    pal: &EditorialPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let short = format_short_block_id(block_id);
    render_menu_item(("ov-copy-id", lid), IconName::Hash, label, false, false, pal)
        .debug_selector(|| "ov-menu-copy-id".to_string())
        .child(
            div()
                .flex_shrink_0()
                .font_family(mono_font)
                .text_xs()
                .text_color(pal.text_muted)
                .font_features(tnum_features())
                .child(short),
        )
}

pub(super) fn excerpt(text: &str, max_chars: usize) -> String {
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
