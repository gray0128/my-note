//! Pure-Rust fence- and frontmatter-aware Markdown section splitter & block summary extractor.
//!
//! Preserves exact UTF-8 byte offsets into the original source string (including CRLF and CJK)
//! so inline task-checkbox toggling inside folded or later sections edits the exact `[ ]`/`[x]`
//! bytes of `draft_text`.

use std::collections::BTreeSet;

/// One ATX-headed Markdown section with exact byte offsets into its source string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownSection {
    /// Zero-based logical line index of the heading line in the source.
    pub heading_line: usize,
    /// Heading depth (`1..=6`).
    pub level: u8,
    /// Exact raw heading line without its trailing line break.
    pub heading_markdown: String,
    /// Cleaned plain-text heading label.
    pub heading_title: String,
    /// Exact UTF-8 byte offset of `heading_markdown` inside the source.
    pub heading_byte_start: usize,
    /// Exact raw slice of the section body following the heading line break up to the next heading.
    pub body_markdown: String,
    /// Exact UTF-8 byte offset of `body_markdown` inside the source.
    pub body_byte_start: usize,
    /// Number of logical lines contained in `body_markdown` (`0` when empty).
    pub body_line_count: usize,
}

/// Parsed Markdown document split into optional frontmatter, preamble, and ATX-headed sections.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedMarkdownSections {
    /// Optional parsed leading YAML frontmatter metadata.
    pub frontmatter: Option<crate::frontmatter::ParsedFrontmatter>,
    /// Optional non-whitespace preamble `(byte_start, raw_slice)` after frontmatter and before the first heading.
    pub preamble: Option<(usize, String)>,
    pub sections: Vec<MarkdownSection>,
}

/// Projection entry for rendering collapsible Markdown preview sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisibleMarkdownSection<'a> {
    pub section: &'a MarkdownSection,
    pub is_collapsed: bool,
    /// Total lines hidden under this collapsed section (own body + hidden descendant headings/bodies).
    pub hidden_line_count: usize,
}

#[derive(Clone, Copy)]
struct LineSpan<'a> {
    text: &'a str,
    start: usize,
    end_no_nl: usize,
    end_with_nl: usize,
}

fn split_line_spans(source: &str) -> Vec<LineSpan<'_>> {
    let bytes = source.as_bytes();
    let mut spans = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let end_no_nl = if i > start && bytes[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            spans.push(LineSpan {
                text: &source[start..end_no_nl],
                start,
                end_no_nl,
                end_with_nl: i + 1,
            });
            start = i + 1;
        }
        i += 1;
    }
    if start < bytes.len() {
        let end_no_nl = if bytes.last() == Some(&b'\r') {
            bytes.len() - 1
        } else {
            bytes.len()
        };
        spans.push(LineSpan {
            text: &source[start..end_no_nl],
            start,
            end_no_nl,
            end_with_nl: bytes.len(),
        });
    }
    spans
}

fn skip_leading_yaml_front_matter(lines: &[LineSpan<'_>]) -> usize {
    let Some(first) = lines.first() else {
        return 0;
    };
    let text = first.text.strip_prefix('\u{feff}').unwrap_or(first.text);
    if text.trim_end_matches([' ', '\t']) != "---" {
        return 0;
    }
    for (idx, line) in lines.iter().enumerate().skip(1) {
        let trimmed = line.text.trim_end_matches([' ', '\t']);
        if trimmed == "---" || trimmed == "..." {
            return idx + 1;
        }
    }
    0
}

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

fn parse_fence_open(line: &str) -> Option<(char, usize)> {
    let (_indent, rest) = strip_leading_spaces(line, 3)?;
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

fn is_fence_close(line: &str, fence_char: char, open_len: usize) -> bool {
    let Some((_indent, rest)) = strip_leading_spaces(line, 3) else {
        return false;
    };
    let run = rest.chars().take_while(|&c| c == fence_char).count();
    if run < open_len {
        return false;
    }
    let after = &rest[run * fence_char.len_utf8()..];
    after.chars().all(|c| c == ' ' || c == '\t')
}

fn parse_atx_heading(line: &str) -> Option<(u8, &str)> {
    let (_indent, rest) = strip_leading_spaces(line, 3)?;
    let level = rest.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let after_hashes = &rest[level..];
    if !after_hashes.is_empty() && !after_hashes.starts_with([' ', '\t']) {
        return None;
    }
    let trimmed = after_hashes.trim_start_matches([' ', '\t']).trim_end();
    // Strip optional closing ATX hash sequence (` ##`).
    let title = trimmed
        .rfind([' ', '\t'])
        .and_then(|pos| {
            let tail = trimmed[pos + 1..].trim_end();
            if !tail.is_empty() && tail.bytes().all(|b| b == b'#') {
                Some(trimmed[..pos].trim_end())
            } else {
                None
            }
        })
        .unwrap_or(trimmed);
    Some((level as u8, title))
}

fn clean_heading_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'['
            && let Some(rel_close) = raw[i + 1..].find(']')
        {
            let close = i + 1 + rel_close;
            if close + 1 < bytes.len()
                && bytes[close + 1] == b'('
                && let Some(rel_paren) = raw[close + 2..].find(')')
            {
                out.push_str(&raw[i + 1..close]);
                i = close + 2 + rel_paren + 1;
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap_or(' ');
        if !matches!(ch, '`' | '*' | '~') {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn count_logical_lines(slice: &str) -> usize {
    if slice.is_empty() {
        0
    } else {
        slice.lines().count().max(1)
    }
}

/// Split Markdown `source` into an optional preamble and ATX-headed sections while preserving
/// exact UTF-8 byte offsets into `source`.
pub fn parse_markdown_sections(source: &str) -> ParsedMarkdownSections {
    let lines = split_line_spans(source);
    if lines.is_empty() {
        return ParsedMarkdownSections::default();
    }
    let frontmatter = crate::frontmatter::parse_leading_frontmatter(source);
    let body_start = frontmatter.as_ref().map_or(0, |fm| fm.byte_len);
    let fm_end = if body_start > 0 {
        lines.iter().take_while(|l| l.end_with_nl <= body_start).count()
    } else {
        skip_leading_yaml_front_matter(&lines)
    };
    let mut active_fence: Option<(char, usize)> = None;
    let mut headings: Vec<(usize, u8, String)> = Vec::new();

    for (idx, line) in lines.iter().enumerate().skip(fm_end) {
        if let Some((fence_char, open_len)) = active_fence {
            if is_fence_close(line.text, fence_char, open_len) {
                active_fence = None;
            }
            continue;
        }
        if let Some(fence) = parse_fence_open(line.text) {
            active_fence = Some(fence);
            continue;
        }
        if let Some((level, raw_title)) = parse_atx_heading(line.text) {
            let title = clean_heading_title(raw_title);
            if !title.is_empty() {
                headings.push((idx, level, title));
            }
        }
    }

    if headings.is_empty() {
        let rest = &source[body_start..];
        return ParsedMarkdownSections {
            frontmatter,
            preamble: (!rest.trim().is_empty()).then(|| (body_start, rest.to_string())),
            sections: Vec::new(),
        };
    }

    let first_heading_idx = headings[0].0;
    let end = lines[first_heading_idx].start;
    let preamble = if end > body_start {
        let slice = &source[body_start..end];
        (!slice.trim().is_empty()).then(|| (body_start, slice.to_string()))
    } else {
        None
    };

    let mut sections = Vec::with_capacity(headings.len());
    for (pos, (line_idx, level, heading_title)) in headings.iter().enumerate() {
        let span = lines[*line_idx];
        let body_byte_start = span.end_with_nl.min(source.len());
        let body_byte_end = if pos + 1 < headings.len() {
            lines[headings[pos + 1].0].start
        } else {
            source.len()
        };
        let (body_byte_start, body_markdown) = if body_byte_start < body_byte_end {
            (
                body_byte_start,
                source[body_byte_start..body_byte_end].to_string(),
            )
        } else {
            (body_byte_end, String::new())
        };
        let body_line_count = count_logical_lines(&body_markdown);
        sections.push(MarkdownSection {
            heading_line: *line_idx,
            level: *level,
            heading_markdown: source[span.start..span.end_no_nl].to_string(),
            heading_title: heading_title.clone(),
            heading_byte_start: span.start,
            body_markdown,
            body_byte_start,
            body_line_count,
        });
    }

    ParsedMarkdownSections {
        frontmatter,
        preamble,
        sections,
    }
}

/// Compute which Markdown sections remain visible under `collapsed`, hiding descendant
/// subsections whose heading level is strictly deeper than a collapsed ancestor heading.
pub fn compute_visible_sections<'a>(
    sections: &'a [MarkdownSection],
    collapsed: &BTreeSet<usize>,
) -> Vec<VisibleMarkdownSection<'a>> {
    let mut visible = Vec::with_capacity(sections.len());
    let mut i = 0usize;
    while i < sections.len() {
        let sec = &sections[i];
        if collapsed.contains(&sec.heading_line) {
            let mut hidden = sec.body_line_count;
            let mut j = i + 1;
            while j < sections.len() && sections[j].level > sec.level {
                hidden += 1 + sections[j].body_line_count;
                j += 1;
            }
            visible.push(VisibleMarkdownSection {
                section: sec,
                is_collapsed: true,
                hidden_line_count: hidden,
            });
            i = j;
        } else {
            visible.push(VisibleMarkdownSection {
                section: sec,
                is_collapsed: false,
                hidden_line_count: 0,
            });
            i += 1;
        }
    }
    visible
}

/// Return the heading line numbers to collapse for `level` (`1`-based relative depth).
///
/// Resolves `level` against the sorted distinct heading depths present in the document
/// so level 1 folds the top-most headings and level 2 folds the next depth even when a
/// document starts at `##`.
pub fn fold_lines_for_level(sections: &[MarkdownSection], level: u8) -> BTreeSet<usize> {
    if sections.is_empty() || level == 0 {
        return BTreeSet::new();
    }
    let mut distinct_levels: Vec<u8> = sections.iter().map(|s| s.level).collect();
    distinct_levels.sort_unstable();
    distinct_levels.dedup();
    let Some(&target) = distinct_levels.get((level - 1) as usize) else {
        return BTreeSet::new();
    };
    sections
        .iter()
        .filter(|s| s.level == target)
        .map(|s| s.heading_line)
        .collect()
}

fn truncate_summary(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    let mut out = String::new();
    let mut chars = trimmed.chars();
    for _ in 0..max_chars {
        match chars.next() {
            Some(ch) => out.push(ch),
            None => return out,
        }
    }
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

/// Extract a concise single-line summary for a collapsed block card.
pub fn extract_block_summary_line(text: &str, lang: &str) -> String {
    let trimmed_all = text.trim();
    if trimmed_all.is_empty() {
        return String::new();
    }
    let lang_lower = lang.trim().to_ascii_lowercase();
    let is_md = matches!(lang_lower.as_str(), "markdown" | "md");
    let is_json = lang_lower == "json";

    if is_md {
        let spans = split_line_spans(text);
        let start = skip_leading_yaml_front_matter(&spans);
        for span in &spans[start..] {
            let line = span.text.trim();
            if line.is_empty() || line == "---" || line == "..." {
                continue;
            }
            if let Some((_, raw_title)) = parse_atx_heading(line) {
                let clean = clean_heading_title(raw_title);
                if !clean.is_empty() {
                    return truncate_summary(&clean, 120);
                }
            }
            let stripped = line
                .strip_prefix("> ")
                .or_else(|| line.strip_prefix("- [ ] "))
                .or_else(|| line.strip_prefix("- [x] "))
                .or_else(|| line.strip_prefix("- [X] "))
                .or_else(|| line.strip_prefix("* [ ] "))
                .or_else(|| line.strip_prefix("* [x] "))
                .or_else(|| line.strip_prefix("* [X] "))
                .or_else(|| line.strip_prefix("- "))
                .or_else(|| line.strip_prefix("* "))
                .or_else(|| line.strip_prefix("+ "))
                .unwrap_or(line);
            if !stripped.trim().is_empty() {
                return truncate_summary(stripped, 120);
            }
        }
        if let Some(fm) = crate::frontmatter::parse_leading_frontmatter(text) {
            if let Some(title) = crate::frontmatter::frontmatter_primary_title(&fm) {
                return truncate_summary(&title, 120);
            }
            if let Some(first) = fm.fields.first() {
                let plain = first.value.display_plain();
                let line = if plain.is_empty() {
                    first.key.clone()
                } else {
                    format!("{}: {plain}", first.key)
                };
                return truncate_summary(&line, 120);
            }
        }
    } else if is_json {
        for line in trimmed_all.lines() {
            let t = line.trim();
            if t.is_empty() || matches!(t, "{" | "}" | "[" | "]" | "}," | "],") {
                continue;
            }
            return truncate_summary(t, 120);
        }
    }

    let first = trimmed_all
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    truncate_summary(first, 120)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sections_ignores_frontmatter_and_fences_and_preserves_exact_byte_offsets() {
        let src = concat!(
            "---\r\n",
            "title: Demo\r\n",
            "# not a heading\r\n",
            "---\r\n",
            "Intro line\r\n",
            "# 第一节\r\n",
            "- [ ] 中文任务 A\r\n",
            "```bash\r\n",
            "# shell comment\r\n",
            "echo hi\r\n",
            "```\r\n",
            "## 子节 A1\r\n",
            "details\r\n",
            "# Section B\r\n",
            "- [ ] Task B\r\n",
        );

        let parsed = parse_markdown_sections(src);
        assert!(parsed.frontmatter.is_some());
        let preamble = parsed.preamble.expect("preamble before first heading");
        assert_eq!(
            &src[preamble.0..preamble.0 + preamble.1.len()],
            preamble.1.as_str()
        );
        assert!(!preamble.1.contains("---"));
        assert!(preamble.1.contains("Intro line"));

        assert_eq!(parsed.sections.len(), 3);
        assert_eq!(parsed.sections[0].level, 1);
        assert_eq!(parsed.sections[0].heading_title, "第一节");
        assert_eq!(parsed.sections[1].level, 2);
        assert_eq!(parsed.sections[1].heading_title, "子节 A1");
        assert_eq!(parsed.sections[2].level, 1);
        assert_eq!(parsed.sections[2].heading_title, "Section B");

        for sec in &parsed.sections {
            assert_eq!(
                &src[sec.heading_byte_start..sec.heading_byte_start + sec.heading_markdown.len()],
                sec.heading_markdown.as_str()
            );
            assert_eq!(
                &src[sec.body_byte_start..sec.body_byte_start + sec.body_markdown.len()],
                sec.body_markdown.as_str()
            );
        }

        let b_sec = &parsed.sections[2];
        let rel = b_sec.body_markdown.find("[ ]").expect("task B marker");
        let abs = b_sec.body_byte_start + rel;
        assert_eq!(&src[abs..abs + 3], "[ ]");
        assert!(src[abs..].starts_with("[ ] Task B"));
    }

    #[test]
    fn nested_collapse_hides_descendants_and_counts_hidden_lines() {
        let src = "# A\nline1\nline2\n## A1\nsub1\n### A1a\ndeep\n# B\nlast\n";
        let parsed = parse_markdown_sections(src);
        assert_eq!(parsed.sections.len(), 4);

        let mut collapsed = BTreeSet::new();
        collapsed.insert(parsed.sections[0].heading_line);
        let vis = compute_visible_sections(&parsed.sections, &collapsed);
        assert_eq!(vis.len(), 2);
        assert_eq!(vis[0].section.heading_title, "A");
        assert!(vis[0].is_collapsed);
        // line1 + line2 + ## A1 + sub1 + ### A1a + deep = 6 lines hidden.
        assert_eq!(vis[0].hidden_line_count, 6);
        assert_eq!(vis[1].section.heading_title, "B");
        assert!(!vis[1].is_collapsed);
        assert_eq!(vis[1].hidden_line_count, 0);
    }

    #[test]
    fn fold_lines_for_level_falls_back_when_doc_starts_at_h2() {
        let src = "## Top A\nbody\n### Child\nx\n## Top B\ny\n";
        let parsed = parse_markdown_sections(src);
        let lvl1 = fold_lines_for_level(&parsed.sections, 1);
        assert_eq!(lvl1, BTreeSet::from([0, 4]));
        let lvl2 = fold_lines_for_level(&parsed.sections, 2);
        assert_eq!(lvl2, BTreeSet::from([2]));
    }

    #[test]
    fn extract_block_summary_line_handles_markdown_json_and_unicode() {
        assert_eq!(
            extract_block_summary_line("---\ntitle: x\n---\n\n# 剪藏流水线\n正文", "markdown"),
            "剪藏流水线"
        );
        assert_eq!(
            extract_block_summary_line("{\n  \"name\": \"mynote\",\n  \"v\": 1\n}", "json"),
            "\"name\": \"mynote\","
        );
        let long = "a".repeat(150);
        let sum = extract_block_summary_line(&long, "text");
        assert!(sum.ends_with("..."));
        assert_eq!(sum.chars().count(), 123);
    }
}
