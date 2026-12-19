//! Self-contained pure-Rust helper modules for `mynote-desktop`
//! (Edition 2021/2024 compatible, zero external Cargo dependencies).
//!
//! 1. `reader_mode_helpers`: Tier-1-only Focus Reader projection & TOC extractor.
//! 2. `parse_quick_capture_input`: Single-line & multi-line Quick Capture parser.

/// Input descriptor for a single buffer block passed into Reader Mode projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReaderBlockInput<'a> {
    pub block_id: &'a str,
    pub lang: &'a str,
    pub is_tier2: bool,
    pub content: &'a str,
}

/// Output segment rendered in Focus Reader Mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReaderSegment {
    /// Tier 1 prose/markdown block rendered verbatim through safe Markdown view.
    Markdown {
        block_id: String,
        block_idx: usize,
        markdown: String,
    },
    /// Tier 1 code block wrapped in a collision-free dynamic backtick fence.
    CodeBlock {
        block_id: String,
        block_idx: usize,
        lang: String,
        fenced_markdown: String,
    },
    /// Redacted placeholder for any Tier 2 (Vault) block. Its content is never
    /// scanned, copied, or passed into the reader renderer.
    Tier2Placeholder {
        block_id: String,
        block_idx: usize,
    },
}

/// Clean heading entry extracted from a Tier 1 Markdown/text block for the TOC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    pub block_id: String,
    pub block_idx: usize,
    pub level: u8,
    pub clean_title: String,
}

/// Complete Reader Mode projection for a buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderProjection {
    pub segments: Vec<ReaderSegment>,
    pub toc: Vec<TocEntry>,
    /// True if any block in the input slice had `is_tier2 == true` (used by UI
    /// to disable Tier-1-only `html-capsule` export).
    pub has_tier2_blocks: bool,
}

/// Module housing pure-Rust Tier-1 Focus Reader projection and TOC helpers.
pub mod reader_mode_helpers {
    use super::{ReaderBlockInput, ReaderProjection, ReaderSegment, TocEntry};

    /// Returns true if `lang` should be treated as Markdown/prose for TOC scanning.
    pub fn is_prose_lang(lang: &str) -> bool {
        let normalized = lang.trim().to_ascii_lowercase();
        matches!(normalized.as_str(), "" | "markdown" | "md" | "text")
    }

    /// Projects a slice of `(block_id, lang, is_tier2, content)` tuples into
    /// Reader Mode segments and a clean TOC.
    pub fn project_tuples(blocks: &[(&str, &str, bool, &str)]) -> ReaderProjection {
        let inputs: Vec<ReaderBlockInput<'_>> = blocks
            .iter()
            .map(|&(block_id, lang, is_tier2, content)| ReaderBlockInput {
                block_id,
                lang,
                is_tier2,
                content,
            })
            .collect();
        project_blocks(&inputs)
    }

    /// Projects a slice of `ReaderBlockInput` into Reader Mode segments and TOC.
    ///
    /// Security invariant: blocks with `is_tier2 == true` NEVER have their
    /// `content` read, scanned, or copied into any output field.
    pub fn project_blocks(blocks: &[ReaderBlockInput<'_>]) -> ReaderProjection {
        let mut segments = Vec::with_capacity(blocks.len());
        let mut toc = Vec::new();
        let mut has_tier2_blocks = false;

        for (block_idx, block) in blocks.iter().enumerate() {
            if block.is_tier2 {
                has_tier2_blocks = true;
                segments.push(ReaderSegment::Tier2Placeholder {
                    block_id: block.block_id.to_string(),
                    block_idx,
                });
                continue;
            }

            if is_prose_lang(block.lang) {
                extract_toc_entries(block.block_id, block_idx, block.content, &mut toc);
                segments.push(ReaderSegment::Markdown {
                    block_id: block.block_id.to_string(),
                    block_idx,
                    markdown: block.content.to_string(),
                });
            } else {
                let normalized_lang = block.lang.trim().to_ascii_lowercase();
                let fenced_markdown = wrap_code_block_safely(&normalized_lang, block.content);
                segments.push(ReaderSegment::CodeBlock {
                    block_id: block.block_id.to_string(),
                    block_idx,
                    lang: normalized_lang,
                    fenced_markdown,
                });
            }
        }

        ReaderProjection {
            segments,
            toc,
            has_tier2_blocks,
        }
    }

    /// Projects a single block into Reader Mode segments and an intra-block TOC.
    ///
    /// Prose blocks are split at ATX headings `#`..`###` (outside leading YAML
    /// front matter and fenced code blocks) so TOC items jump to sections
    /// inside this single block.
    ///
    /// Security invariant: when `block.is_tier2 == true`, `block.content` is
    /// NEVER read, scanned, or copied into any output field.
    pub fn project_single_block(block: ReaderBlockInput<'_>) -> ReaderProjection {
        if block.is_tier2 {
            return ReaderProjection {
                segments: vec![ReaderSegment::Tier2Placeholder {
                    block_id: block.block_id.to_string(),
                    block_idx: 0,
                }],
                toc: Vec::new(),
                has_tier2_blocks: true,
            };
        }

        if !is_prose_lang(block.lang) {
            if block.content.trim().is_empty() {
                return ReaderProjection {
                    segments: Vec::new(),
                    toc: Vec::new(),
                    has_tier2_blocks: false,
                };
            }
            let normalized_lang = block.lang.trim().to_ascii_lowercase();
            let fenced_markdown = wrap_code_block_safely(&normalized_lang, block.content);
            return ReaderProjection {
                segments: vec![ReaderSegment::CodeBlock {
                    block_id: block.block_id.to_string(),
                    block_idx: 0,
                    lang: normalized_lang,
                    fenced_markdown,
                }],
                toc: Vec::new(),
                has_tier2_blocks: false,
            };
        }

        if block.content.trim().is_empty() {
            return ReaderProjection {
                segments: Vec::new(),
                toc: Vec::new(),
                has_tier2_blocks: false,
            };
        }

        let lines: Vec<&str> = block.content.lines().collect();
        let fm_end = skip_leading_yaml_front_matter(&lines);
        let mut active_fence: Option<(char, usize)> = None;
        let mut segments: Vec<ReaderSegment> = Vec::new();
        let mut toc: Vec<TocEntry> = Vec::new();
        let mut current_lines: Vec<&str> = Vec::new();

        if fm_end > 0 {
            current_lines.extend_from_slice(&lines[..fm_end]);
        }

        let flush_section = |lines_buf: &mut Vec<&str>, segs: &mut Vec<ReaderSegment>| {
            if lines_buf.is_empty() {
                return;
            }
            let markdown = lines_buf.join("\n");
            lines_buf.clear();
            if markdown.trim().is_empty() {
                return;
            }
            let section_idx = segs.len();
            segs.push(ReaderSegment::Markdown {
                block_id: block.block_id.to_string(),
                block_idx: section_idx,
                markdown,
            });
        };

        for &line in &lines[fm_end..] {
            if let Some((fence_char, open_len)) = active_fence {
                if is_fence_close(line, fence_char, open_len) {
                    active_fence = None;
                }
                current_lines.push(line);
                continue;
            }

            if let Some(fence) = parse_fence_open(line) {
                active_fence = Some(fence);
                current_lines.push(line);
                continue;
            }

            if let Some((level, raw_title)) = parse_atx_heading(line) {
                let clean_title = clean_heading_inline_markdown(raw_title);
                if !clean_title.is_empty() {
                    flush_section(&mut current_lines, &mut segments);
                    let section_idx = segments.len();
                    toc.push(TocEntry {
                        block_id: block.block_id.to_string(),
                        block_idx: section_idx,
                        level,
                        clean_title,
                    });
                    current_lines.push(line);
                    continue;
                }
            }

            current_lines.push(line);
        }

        flush_section(&mut current_lines, &mut segments);

        ReaderProjection {
            segments,
            toc,
            has_tier2_blocks: false,
        }
    }

    /// Returns the length of the longest contiguous run of `needle` chars in `s`.
    pub fn max_char_run(s: &str, needle: char) -> usize {
        let mut max_run = 0usize;
        let mut cur = 0usize;
        for ch in s.chars() {
            if ch == needle {
                cur += 1;
                if cur > max_run {
                    max_run = cur;
                }
            } else {
                cur = 0;
            }
        }
        max_run
    }

    /// Wraps `content` in a fenced Markdown code block using a dynamic backtick
    /// fence of length `max(3, max_backtick_run(content) + 1)` so inner backticks
    /// can never prematurely close the fence.
    pub fn wrap_code_block_safely(lang: &str, content: &str) -> String {
        let fence_len = max_char_run(content, '`').saturating_add(1).max(3);
        let fence = "`".repeat(fence_len);
        // CommonMark forbids backticks and newlines in a backtick fence info string.
        let safe_lang: String = lang
            .trim()
            .chars()
            .filter(|&c| c != '`' && c != '\n' && c != '\r')
            .collect();

        let mut out = String::with_capacity(
            fence_len * 2 + safe_lang.len() + content.len() + 3,
        );
        out.push_str(&fence);
        out.push_str(&safe_lang);
        out.push('\n');
        out.push_str(content);
        if !content.is_empty() && !content.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&fence);
        out
    }

    /// Splits leading YAML front matter if and only if line 0 (allowing an
    /// optional UTF-8 BOM) is `---` and a closing `---` or `...` line exists.
    /// Returns the index of the first body line to scan.
    fn skip_leading_yaml_front_matter(lines: &[&str]) -> usize {
        let first = match lines.first() {
            Some(&line) => line,
            None => return 0,
        };
        let first = first.strip_prefix('\u{feff}').unwrap_or(first);
        if first.trim_end_matches([' ', '\t']) != "---" {
            return 0;
        }
        for (idx, line) in lines.iter().enumerate().skip(1) {
            let trimmed = line.trim_end_matches([' ', '\t']);
            if trimmed == "---" || trimmed == "..." {
                return idx + 1;
            }
        }
        // Unclosed `---` at line 0 is treated as a normal thematic break so it
        // cannot accidentally swallow all headings in the note.
        0
    }

    /// Parses a CommonMark fenced code block opening line (up to 3 leading spaces,
    /// `>= 3` backticks or tildes). Backtick info strings may not contain backticks.
    fn parse_fence_open(line: &str) -> Option<(char, usize)> {
        let (indent, rest) = strip_leading_spaces(line, 3)?;
        let _ = indent;
        let fence_char = rest.chars().next()?;
        if fence_char != '`' && fence_char != '~' {
            return None;
        }
        let fence_len = rest.chars().take_while(|&c| c == fence_char).count();
        if fence_len < 3 {
            return None;
        }
        let info = &rest[fence_len * fence_char.len_utf8()..];
        if fence_char == '`' && info.contains('`') {
            return None;
        }
        Some((fence_char, fence_len))
    }

    /// Checks whether `line` closes a fenced code block opened with `(fence_char, open_len)`.
    fn is_fence_close(line: &str, fence_char: char, open_len: usize) -> bool {
        let (_indent, rest) = match strip_leading_spaces(line, 3) {
            Some(v) => v,
            None => return false,
        };
        let run = rest.chars().take_while(|&c| c == fence_char).count();
        if run < open_len {
            return false;
        }
        let after = &rest[run * fence_char.len_utf8()..];
        after.chars().all(|c| c == ' ' || c == '\t')
    }

    /// Strips up to `max_spaces` ASCII space characters from the start of `s`.
    /// Returns `None` if there are strictly more than `max_spaces` leading spaces.
    fn strip_leading_spaces(s: &str, max_spaces: usize) -> Option<(usize, &str)> {
        let bytes = s.as_bytes();
        let mut count = 0usize;
        while count < bytes.len() && bytes[count] == b' ' {
            count += 1;
            if count > max_spaces {
                return None;
            }
        }
        Some((count, &s[count..]))
    }

    /// Extracts ATX headings `#`..`###` outside YAML front matter and fenced code blocks.
    fn extract_toc_entries(block_id: &str, block_idx: usize, content: &str, out: &mut Vec<TocEntry>) {
        let lines: Vec<&str> = content.lines().collect();
        let start_idx = skip_leading_yaml_front_matter(&lines);
        let mut active_fence: Option<(char, usize)> = None;

        for &line in &lines[start_idx..] {
            if let Some((fence_char, open_len)) = active_fence {
                if is_fence_close(line, fence_char, open_len) {
                    active_fence = None;
                }
                continue;
            }

            if let Some(fence) = parse_fence_open(line) {
                active_fence = Some(fence);
                continue;
            }

            if let Some((level, raw_title)) = parse_atx_heading(line) {
                let clean_title = clean_heading_inline_markdown(raw_title);
                if !clean_title.is_empty() {
                    out.push(TocEntry {
                        block_id: block_id.to_string(),
                        block_idx,
                        level,
                        clean_title,
                    });
                }
            }
        }
    }

    /// Parses an ATX heading of level 1..=3 according to CommonMark rules.
    fn parse_atx_heading(line: &str) -> Option<(u8, &str)> {
        let (_indent, rest) = strip_leading_spaces(line, 3)?;
        let hashes = rest.bytes().take_while(|&b| b == b'#').count();
        if !(1..=3).contains(&hashes) {
            return None;
        }
        let after_hashes = &rest[hashes..];
        if after_hashes.is_empty() {
            return None;
        }
        let first = after_hashes.chars().next()?;
        if first != ' ' && first != '\t' {
            return None;
        }
        let content = after_hashes.trim_matches(&[' ', '\t'][..]);
        let content = strip_trailing_atx_hashes(content);
        let content = content.trim_matches(&[' ', '\t'][..]);
        if content.is_empty() {
            return None;
        }
        Some((hashes as u8, content))
    }

    /// Strips optional closing ATX `#` sequence if preceded by whitespace (or if
    /// the entire line consists of unescaped `#` characters).
    fn strip_trailing_atx_hashes(s: &str) -> &str {
        let trimmed = s.trim_end_matches([' ', '\t']);
        let bytes = trimmed.as_bytes();
        let mut idx = bytes.len();
        while idx > 0 && bytes[idx - 1] == b'#' {
            idx -= 1;
        }
        if idx == bytes.len() {
            return trimmed;
        }
        // An escaped trailing `\#` is literal text, not a closing marker.
        if idx > 0 && bytes[idx - 1] == b'\\' {
            return trimmed;
        }
        if idx == 0 {
            return "";
        }
        if bytes[idx - 1] == b' ' || bytes[idx - 1] == b'\t' {
            trimmed[..idx].trim_end_matches([' ', '\t'])
        } else {
            trimmed
        }
    }

    /// Strips inline Markdown formatting (`**`, `*`, `__`, `_`, `~~`, `` ` ``,
    /// `[label](url)` -> `label`, `![alt](url)` -> `alt`, and backslash escapes)
    /// to yield a clean plain-text TOC title.
    pub fn clean_heading_inline_markdown(input: &str) -> String {
        let chars: Vec<char> = input.chars().collect();
        let mut out = String::with_capacity(input.len());
        let mut i = 0usize;

        while i < chars.len() {
            match chars[i] {
                // Backslash escape for ASCII punctuation.
                '\\' if i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() => {
                    out.push(chars[i + 1]);
                    i += 2;
                }
                // Inline code span (supports multi-backtick runs).
                '`' => {
                    let mut run = 0usize;
                    while i + run < chars.len() && chars[i + run] == '`' {
                        run += 1;
                    }
                    let start = i + run;
                    if let Some(end) = find_closing_backtick_run(&chars, start, run) {
                        for &c in &chars[start..end] {
                            out.push(c);
                        }
                        i = end + run;
                    } else {
                        for _ in 0..run {
                            out.push('`');
                        }
                        i = start;
                    }
                }
                // Image: ![alt](url) -> alt
                '!' if i + 1 < chars.len() && chars[i + 1] == '[' => {
                    if let Some((label, next_i)) = parse_inline_link(&chars, i + 1) {
                        out.push_str(&clean_heading_inline_markdown(&label));
                        i = next_i;
                    } else {
                        out.push('!');
                        i += 1;
                    }
                }
                // Link: [label](url) -> label
                '[' => {
                    if let Some((label, next_i)) = parse_inline_link(&chars, i) {
                        out.push_str(&clean_heading_inline_markdown(&label));
                        i = next_i;
                    } else {
                        out.push('[');
                        i += 1;
                    }
                }
                // Strong/emphasis/strikethrough markers.
                '*' => {
                    i += 1;
                }
                '~' if i + 1 < chars.len() && chars[i + 1] == '~' => {
                    i += 2;
                }
                '_' => {
                    let prev_alnum = i > 0 && chars[i - 1].is_alphanumeric();
                    let next_alnum = i + 1 < chars.len() && chars[i + 1].is_alphanumeric();
                    // Preserve intraword underscores such as `reader_mode_helpers`.
                    if prev_alnum && next_alnum {
                        out.push('_');
                    }
                    i += 1;
                }
                c => {
                    out.push(c);
                    i += 1;
                }
            }
        }

        collapse_whitespace(&out)
    }

    fn find_closing_backtick_run(chars: &[char], from: usize, run: usize) -> Option<usize> {
        let mut j = from;
        while j < chars.len() {
            if chars[j] == '`' {
                let mut r = 0usize;
                while j + r < chars.len() && chars[j + r] == '`' {
                    r += 1;
                }
                if r == run {
                    return Some(j);
                }
                j += r;
            } else {
                j += 1;
            }
        }
        None
    }

    /// Parses `[label](url)` starting at `chars[start] == '['`, allowing nested
    /// brackets in `label` and balanced parentheses in `url`.
    fn parse_inline_link(chars: &[char], start: usize) -> Option<(String, usize)> {
        if chars.get(start) != Some(&'[') {
            return None;
        }
        let mut depth = 1usize;
        let mut j = start + 1;
        while j < chars.len() && depth > 0 {
            match chars[j] {
                '\\' if j + 1 < chars.len() => j += 2,
                '[' => {
                    depth += 1;
                    j += 1;
                }
                ']' => {
                    depth -= 1;
                    j += 1;
                }
                _ => j += 1,
            }
        }
        if depth != 0 || chars.get(j) != Some(&'(') {
            return None;
        }
        let label: String = chars[start + 1..j - 1].iter().collect();
        let mut paren_depth = 1usize;
        let mut k = j + 1;
        while k < chars.len() && paren_depth > 0 {
            match chars[k] {
                '\\' if k + 1 < chars.len() => k += 2,
                '(' => {
                    paren_depth += 1;
                    k += 1;
                }
                ')' => {
                    paren_depth -= 1;
                    k += 1;
                }
                _ => k += 1,
            }
        }
        if paren_depth != 0 {
            return None;
        }
        Some((label, k))
    }

    fn collapse_whitespace(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut in_ws = false;
        for ch in s.trim().chars() {
            if ch.is_whitespace() {
                if !in_ws {
                    out.push(' ');
                    in_ws = true;
                }
            } else {
                out.push(ch);
                in_ws = false;
            }
        }
        out
    }
}

/// Parsed output from the `⌘⇧N` Quick Capture / Search bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickCapturePayload {
    /// True when the user prefixed input with `+ ` or `＋ ` to force capture
    /// mode even when search results exist.
    pub force_capture: bool,
    /// Detected block language (e.g. `"markdown"`, `"rust"`, `"python"`, `"bash"`).
    pub lang: String,
    /// Normalized block body content ready to insert as a Tier 1 block.
    pub body: String,
}

/// Parses single-line or pasted multi-line input from the Quick Capture bar.
///
/// Returns `None` for empty/whitespace-only inputs (including bare `+ ` / `＋ `
/// prefixes or `// lang: <id>` headers with no body).
pub fn parse_quick_capture_input(raw: &str) -> Option<QuickCapturePayload> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed_start = normalized.trim_start_matches([' ', '\t', '\n']);

    // Check explicit capture prefix: `+ ` or fullwidth `＋ ` (also accepts tab).
    let (force_capture, after_prefix) = if let Some(rest) = trimmed_start
        .strip_prefix("+ ")
        .or_else(|| trimmed_start.strip_prefix("+\t"))
        .or_else(|| trimmed_start.strip_prefix("＋ "))
        .or_else(|| trimmed_start.strip_prefix("＋\t"))
    {
        (true, rest)
    } else {
        (false, trimmed_start)
    };

    let candidate = after_prefix.trim();
    if candidate.is_empty() {
        return None;
    }

    // 1. Leading fenced code block: ```lang\n...\n``` or ~~~lang\n...\n~~~
    if let Some((lang, body)) = try_unwrap_fenced_code(candidate) {
        return Some(QuickCapturePayload {
            force_capture,
            lang,
            body,
        });
    }

    // 2. First-line `// lang: <id>` directive.
    match try_parse_lang_comment_directive(candidate) {
        DirectiveMatch::Matched(lang, body) => {
            return Some(QuickCapturePayload {
                force_capture,
                lang,
                body,
            });
        }
        DirectiveMatch::EmptyBody => return None,
        DirectiveMatch::NotMatched => {}
    }

    // 3. First-line `#!` shebang (preserves the shebang in `body`).
    if let Some(lang) = detect_shebang_lang(candidate) {
        return Some(QuickCapturePayload {
            force_capture,
            lang: lang.to_string(),
            body: candidate.to_string(),
        });
    }

    // 4. Default: Markdown prose.
    Some(QuickCapturePayload {
        force_capture,
        lang: "markdown".to_string(),
        body: candidate.to_string(),
    })
}

fn try_unwrap_fenced_code(s: &str) -> Option<(String, String)> {
    let first_nl = s.find('\n')?;
    let first_line = &s[..first_nl];
    let rest = &s[first_nl + 1..];

    let fence_char = first_line.chars().next()?;
    if fence_char != '`' && fence_char != '~' {
        return None;
    }
    let fence_len = first_line.chars().take_while(|&c| c == fence_char).count();
    if fence_len < 3 {
        return None;
    }
    let info = first_line[fence_len * fence_char.len_utf8()..].trim();
    if fence_char == '`' && info.contains('`') {
        return None;
    }

    // Match closing fence on the last non-empty line.
    let trimmed_rest = rest.trim_end_matches(['\n', ' ', '\t']);
    let (body_slice, last_line) = match trimmed_rest.rfind('\n') {
        Some(pos) => (&trimmed_rest[..pos], &trimmed_rest[pos + 1..]),
        None => ("", trimmed_rest),
    };

    let close_trimmed = last_line.trim_start_matches(' ');
    let close_run = close_trimmed
        .chars()
        .take_while(|&c| c == fence_char)
        .count();
    if close_run < fence_len {
        return None;
    }
    let after_close = &close_trimmed[close_run * fence_char.len_utf8()..];
    if !after_close.chars().all(|c| c == ' ' || c == '\t') {
        return None;
    }

    let raw_lang = info.split_whitespace().next().unwrap_or("");
    let lang = if raw_lang.is_empty() {
        "text".to_string()
    } else {
        raw_lang.to_ascii_lowercase()
    };

    Some((lang, body_slice.to_string()))
}

enum DirectiveMatch {
    NotMatched,
    EmptyBody,
    Matched(String, String),
}

fn try_parse_lang_comment_directive(s: &str) -> DirectiveMatch {
    let (first_line, rest) = match s.find('\n') {
        Some(pos) => (&s[..pos], &s[pos + 1..]),
        None => (s, ""),
    };
    let trimmed = first_line.trim();
    let after_slashes = match trimmed.strip_prefix("//") {
        Some(v) => v.trim_start(),
        None => return DirectiveMatch::NotMatched,
    };
    // Case-insensitive match for `lang:`
    if after_slashes.len() < 5 {
        return DirectiveMatch::NotMatched;
    }
    let (kw, after_kw) = after_slashes.split_at(5);
    if !kw.eq_ignore_ascii_case("lang:") {
        return DirectiveMatch::NotMatched;
    }
    let lang = after_kw.trim().to_ascii_lowercase();
    if lang.is_empty()
        || !lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '+')
    {
        return DirectiveMatch::NotMatched;
    }
    let body = rest.trim();
    if body.is_empty() {
        return DirectiveMatch::EmptyBody;
    }
    DirectiveMatch::Matched(lang, body.to_string())
}

fn detect_shebang_lang(s: &str) -> Option<&'static str> {
    let first_line = s.lines().next()?;
    let after_hashbang = first_line.strip_prefix("#!")?.trim();
    let mut parts = after_hashbang.split_whitespace();
    let first_tok = parts.next()?;
    let base = first_tok.rsplit('/').next().unwrap_or(first_tok);

    let interpreter = if base == "env" {
        let mut next_tok = parts.next()?;
        // Skip env flags like `-S` or `-i` and `KEY=VAL` assignments.
        while next_tok.starts_with('-') || next_tok.contains('=') {
            next_tok = parts.next()?;
        }
        next_tok.rsplit('/').next().unwrap_or(next_tok)
    } else {
        base
    };

    let lower = interpreter.to_ascii_lowercase();
    if lower.starts_with("python") {
        Some("python")
    } else if lower == "bash" {
        Some("bash")
    } else if matches!(lower.as_str(), "sh" | "dash" | "ash") {
        Some("sh")
    } else if lower == "zsh" {
        Some("zsh")
    } else if lower == "fish" {
        Some("fish")
    } else if matches!(lower.as_str(), "node" | "nodejs") {
        Some("javascript")
    } else if matches!(lower.as_str(), "deno" | "bun" | "ts-node" | "tsx") {
        Some("typescript")
    } else if lower == "ruby" || lower == "irb" {
        Some("ruby")
    } else if lower == "perl" {
        Some("perl")
    } else if lower == "php" {
        Some("php")
    } else if lower == "lua" {
        Some("lua")
    } else if matches!(lower.as_str(), "awk" | "gawk") {
        Some("awk")
    } else if matches!(lower.as_str(), "pwsh" | "powershell") {
        Some("powershell")
    } else if matches!(lower.as_str(), "rust-script" | "rustc") {
        Some("rust")
    } else if lower == "go" {
        Some("go")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::reader_mode_helpers::*;
    use super::*;

    #[test]
    fn tier2_blocks_are_never_scanned_or_rendered() {
        let proj = project_tuples(&[
            ("b1", "markdown", false, "# Public Intro\nHello"),
            (
                "b2",
                "markdown",
                true,
                "# SECRET VAULT HEADING\n## Top Secret Password",
            ),
            ("b3", "md", false, "## Public End"),
        ]);

        assert!(proj.has_tier2_blocks);
        assert_eq!(proj.segments.len(), 3);
        assert_eq!(
            proj.segments[1],
            ReaderSegment::Tier2Placeholder {
                block_id: "b2".to_string(),
                block_idx: 1,
            }
        );
        // Zero headings extracted from Tier 2 block.
        assert_eq!(
            proj.toc,
            vec![
                TocEntry {
                    block_id: "b1".to_string(),
                    block_idx: 0,
                    level: 1,
                    clean_title: "Public Intro".to_string(),
                },
                TocEntry {
                    block_id: "b3".to_string(),
                    block_idx: 2,
                    level: 2,
                    clean_title: "Public End".to_string(),
                },
            ]
        );
    }

    #[test]
    fn nested_fences_and_yaml_front_matter_are_skipped() {
        let md = concat!(
            "\u{feff}---\n",
            "# Not a heading inside YAML\n",
            "title: Test\n",
            "...\n",
            "# Real H1\n",
            "````markdown\n",
            "# Inside 4-backtick fence\n",
            "```\n",
            "## Inside nested 3-backtick fence\n",
            "```\n",
            "### Still inside 4-backtick fence\n",
            "````\n",
            "## Real H2\n",
            "~~~\n",
            "# Inside tilde fence\n",
            "```\n",
            "## Still inside tilde fence\n",
            "~~~\n",
            "### Real H3\n",
            "#### Ignored H4\n",
            "    # Indented 4 spaces ignored\n",
        );

        let proj = project_tuples(&[("b1", "markdown", false, md)]);
        assert!(!proj.has_tier2_blocks);
        assert_eq!(
            proj.toc,
            vec![
                TocEntry {
                    block_id: "b1".to_string(),
                    block_idx: 0,
                    level: 1,
                    clean_title: "Real H1".to_string(),
                },
                TocEntry {
                    block_id: "b1".to_string(),
                    block_idx: 0,
                    level: 2,
                    clean_title: "Real H2".to_string(),
                },
                TocEntry {
                    block_id: "b1".to_string(),
                    block_idx: 0,
                    level: 3,
                    clean_title: "Real H3".to_string(),
                },
            ]
        );
    }

    #[test]
    fn unclosed_opening_dashes_do_not_swallow_document() {
        let md = "---\n# Heading After Thematic Break\n";
        let proj = project_tuples(&[("b1", "md", false, md)]);
        assert_eq!(proj.toc.len(), 1);
        assert_eq!(proj.toc[0].clean_title, "Heading After Thematic Break");
    }

    #[test]
    fn cjk_headings_links_formatting_and_trailing_hashes() {
        let md = "\
# 架构评估：**Native Shell** 与 `gpui-kit` ###\n\
## [Mado 阅读态](https://madomd.com/docs_(v2)) 与 *双语* ~~旧方案~~ #\n\
### C# 与 `reader_mode_helpers` 的 **边界** \\#\n\
### ![图标](img.png) 快速捕获\n";

        let proj = project_tuples(&[("b1", "", false, md)]);
        assert_eq!(
            proj.toc
                .iter()
                .map(|t| (t.level, t.clean_title.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (1, "架构评估：Native Shell 与 gpui-kit"),
                (2, "Mado 阅读态 与 双语 旧方案"),
                (3, "C# 与 reader_mode_helpers 的 边界 #"),
                (3, "图标 快速捕获"),
            ]
        );
    }

    #[test]
    fn code_blocks_use_dynamic_fence_length_and_skip_toc() {
        let rust_code = "fn doc() -> &'static str {\n    \"```md\\n# Not TOC\\n```\"\n}";
        let four_tick = "````\ninner\n````";
        let proj = project_tuples(&[
            ("c1", "rust", false, rust_code),
            ("c2", "markdown-example", false, four_tick),
            ("c3", "sql", false, ""),
        ]);

        assert!(proj.toc.is_empty());
        assert_eq!(
            proj.segments[0],
            ReaderSegment::CodeBlock {
                block_id: "c1".to_string(),
                block_idx: 0,
                lang: "rust".to_string(),
                fenced_markdown: format!("````rust\n{}\n````", rust_code),
            }
        );
        assert_eq!(
            proj.segments[1],
            ReaderSegment::CodeBlock {
                block_id: "c2".to_string(),
                block_idx: 1,
                lang: "markdown-example".to_string(),
                fenced_markdown: format!("`````markdown-example\n{}\n`````", four_tick),
            }
        );
        assert_eq!(
            proj.segments[2],
            ReaderSegment::CodeBlock {
                block_id: "c3".to_string(),
                block_idx: 2,
                lang: "sql".to_string(),
                fenced_markdown: "```sql\n```".to_string(),
            }
        );
    }

    #[test]
    fn project_single_block_splits_sections_and_protects_tier2() {
        let md = "Preamble line\n\n# Intro\nBody A\n\n```bash\n# not a heading\n```\n\n## Details\nBody B";
        let proj = project_single_block(ReaderBlockInput {
            block_id: "blk-1",
            lang: "markdown",
            is_tier2: false,
            content: md,
        });
        assert!(!proj.has_tier2_blocks);
        assert_eq!(proj.segments.len(), 3);
        assert_eq!(
            proj.toc,
            vec![
                TocEntry {
                    block_id: "blk-1".to_string(),
                    block_idx: 1,
                    level: 1,
                    clean_title: "Intro".to_string(),
                },
                TocEntry {
                    block_id: "blk-1".to_string(),
                    block_idx: 2,
                    level: 2,
                    clean_title: "Details".to_string(),
                },
            ]
        );
        match &proj.segments[0] {
            ReaderSegment::Markdown { block_idx, markdown, .. } => {
                assert_eq!(*block_idx, 0);
                assert!(markdown.contains("Preamble line"));
            }
            other => panic!("expected preamble markdown segment, got {other:?}"),
        }
        match &proj.segments[1] {
            ReaderSegment::Markdown { block_idx, markdown, .. } => {
                assert_eq!(*block_idx, 1);
                assert!(markdown.contains("# Intro"));
                assert!(markdown.contains("# not a heading"));
            }
            other => panic!("expected intro markdown segment, got {other:?}"),
        }

        // Security invariant: Tier 2 content must never be read or leaked.
        let secret = project_single_block(ReaderBlockInput {
            block_id: "blk-vault",
            lang: "markdown",
            is_tier2: true,
            content: "# TOP_SECRET_CANARY",
        });
        assert!(secret.has_tier2_blocks);
        assert!(secret.toc.is_empty());
        assert_eq!(
            secret.segments,
            vec![ReaderSegment::Tier2Placeholder {
                block_id: "blk-vault".to_string(),
                block_idx: 0,
            }]
        );

        // Code block wrapping.
        let code = project_single_block(ReaderBlockInput {
            block_id: "blk-rs",
            lang: "rust",
            is_tier2: false,
            content: "fn main() {}",
        });
        assert!(!code.has_tier2_blocks);
        assert!(code.toc.is_empty());
        assert_eq!(code.segments.len(), 1);
        assert!(matches!(
            &code.segments[0],
            ReaderSegment::CodeBlock { lang, .. } if lang == "rust"
        ));
    }

    #[test]
    fn quick_capture_refuses_empty_and_whitespace() {
        assert_eq!(parse_quick_capture_input(""), None);
        assert_eq!(parse_quick_capture_input("   \n\t\r\n  "), None);
        assert_eq!(parse_quick_capture_input("+ "), None);
        assert_eq!(parse_quick_capture_input("＋   \n"), None);
        assert_eq!(parse_quick_capture_input("// lang: rust\n   "), None);
    }

    #[test]
    fn quick_capture_handles_ascii_and_fullwidth_prefixes() {
        assert_eq!(
            parse_quick_capture_input("+ 买牛奶"),
            Some(QuickCapturePayload {
                force_capture: true,
                lang: "markdown".to_string(),
                body: "买牛奶".to_string(),
            })
        );
        assert_eq!(
            parse_quick_capture_input("  ＋   hello world  "),
            Some(QuickCapturePayload {
                force_capture: true,
                lang: "markdown".to_string(),
                body: "hello world".to_string(),
            })
        );
        assert_eq!(
            parse_quick_capture_input("plain note"),
            Some(QuickCapturePayload {
                force_capture: false,
                lang: "markdown".to_string(),
                body: "plain note".to_string(),
            })
        );
    }

    #[test]
    fn quick_capture_unwraps_fences_directives_and_shebangs() {
        // Standard fenced code block with CRLF and prefix
        assert_eq!(
            parse_quick_capture_input("+ ```rust\r\nfn main() {}\r\n```\r\n"),
            Some(QuickCapturePayload {
                force_capture: true,
                lang: "rust".to_string(),
                body: "fn main() {}".to_string(),
            })
        );

        // Nested fence: 4-backtick outer fence containing 3-backtick inner fence
        assert_eq!(
            parse_quick_capture_input("````markdown\n```py\nprint(1)\n```\n````"),
            Some(QuickCapturePayload {
                force_capture: false,
                lang: "markdown".to_string(),
                body: "```py\nprint(1)\n```".to_string(),
            })
        );

        // Empty fence info string defaults to "text"
        assert_eq!(
            parse_quick_capture_input("~~~\nraw line\n~~~"),
            Some(QuickCapturePayload {
                force_capture: false,
                lang: "text".to_string(),
                body: "raw line".to_string(),
            })
        );

        // Unclosed fence falls back cleanly to markdown
        assert_eq!(
            parse_quick_capture_input("```rust\nlet x = 1;"),
            Some(QuickCapturePayload {
                force_capture: false,
                lang: "markdown".to_string(),
                body: "```rust\nlet x = 1;".to_string(),
            })
        );

        // // lang: directive
        assert_eq!(
            parse_quick_capture_input("// lang: SQL\nSELECT 1;"),
            Some(QuickCapturePayload {
                force_capture: false,
                lang: "sql".to_string(),
                body: "SELECT 1;".to_string(),
            })
        );

        // Shebangs (preserves shebang line in body)
        assert_eq!(
            parse_quick_capture_input("#!/usr/bin/env python3\nprint('hi')"),
            Some(QuickCapturePayload {
                force_capture: false,
                lang: "python".to_string(),
                body: "#!/usr/bin/env python3\nprint('hi')".to_string(),
            })
        );
        assert_eq!(
            parse_quick_capture_input("#!/bin/bash\necho ok"),
            Some(QuickCapturePayload {
                force_capture: false,
                lang: "bash".to_string(),
                body: "#!/bin/bash\necho ok".to_string(),
            })
        );
        assert_eq!(
            parse_quick_capture_input("#!/usr/bin/env -S node --watch\nconsole.log(1)"),
            Some(QuickCapturePayload {
                force_capture: false,
                lang: "javascript".to_string(),
                body: "#!/usr/bin/env -S node --watch\nconsole.log(1)".to_string(),
            })
        );
    }
}
