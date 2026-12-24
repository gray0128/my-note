//! Pure-Rust YAML frontmatter parser and editorial GPUI metadata card renderer.

mod render;
pub use render::render_frontmatter_panel;

const DEFAULT_EXPANDED_MAX_FIELDS: usize = 4;
const SUMMARY_MAX_HIGHLIGHTS: usize = 3;
const SUMMARY_VALUE_MAX_CHARS: usize = 28;

/// Semantic value classification for a single top-level YAML frontmatter field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrontmatterValue {
    Bool(bool),
    /// Lossless string representation so large IDs (e.g. 20-digit snowflakes) never lose precision.
    Number(String),
    List(Vec<String>),
    /// Technical identifiers, cron expressions, versions, ISO dates, and structured tokens.
    Code(String),
    Text(String),
    Empty,
}

impl FrontmatterValue {
    /// Return a plain single-line string representation suitable for summaries and titles.
    pub fn display_plain(&self) -> String {
        match self {
            Self::Bool(true) => "true".to_string(),
            Self::Bool(false) => "false".to_string(),
            Self::Number(n) => n.clone(),
            Self::List(items) => items.join(", "),
            Self::Code(s) | Self::Text(s) => s.lines().next().unwrap_or("").trim().to_string(),
            Self::Empty => String::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::List(items) => items.is_empty(),
            Self::Number(s) | Self::Code(s) | Self::Text(s) => s.trim().is_empty(),
            Self::Bool(_) => false,
        }
    }
}

/// One ordered top-level key/value field from a Markdown YAML frontmatter block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontmatterField {
    pub key: String,
    pub value: FrontmatterValue,
}

/// Parsed leading YAML frontmatter with exact UTF-8 byte length including closing delimiter line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedFrontmatter {
    pub byte_len: usize,
    pub fields: Vec<FrontmatterField>,
    pub raw_yaml: String,
}

/// Compact identity + highlight chips shown in the collapsed summary header.
#[derive(Clone, Debug)]
pub struct FrontmatterSummary<'a> {
    pub primary_title: Option<String>,
    pub highlights: Vec<&'a FrontmatterField>,
}

/// Parse leading YAML frontmatter delimited by `---` ... `---`/`...` on line 0.
///
/// Returns `None` if unclosed, empty, or lacking valid top-level mapping entries so ordinary
/// horizontal rules (`---`) and non-YAML prose are never misclassified.
pub fn parse_leading_frontmatter(source: &str) -> Option<ParsedFrontmatter> {
    if source.is_empty() {
        return None;
    }
    let bytes = source.as_bytes();
    let mut lines: Vec<(usize, usize, usize)> = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let end_no_nl = if i > start && bytes[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            lines.push((start, end_no_nl, i + 1));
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
        lines.push((start, end_no_nl, bytes.len()));
    }

    let &(first_s, first_e, _) = lines.first()?;
    let first_text = source[first_s..first_e]
        .strip_prefix('\u{feff}')
        .unwrap_or(&source[first_s..first_e]);
    if first_text.trim_end_matches([' ', '\t']) != "---" {
        return None;
    }

    let mut close_idx: Option<usize> = None;
    for (idx, &(ls, le, _)) in lines.iter().enumerate().skip(1) {
        let trimmed = source[ls..le].trim_end_matches([' ', '\t']);
        if trimmed == "---" || trimmed == "..." {
            close_idx = Some(idx);
            break;
        }
    }
    let close_idx = close_idx?;
    let body_start = lines[0].2;
    let body_end = lines[close_idx].0;
    let raw_yaml = if body_start <= body_end {
        &source[body_start..body_end]
    } else {
        ""
    };
    let fields = parse_yaml_frontmatter_body(raw_yaml)?;
    let byte_len = lines[close_idx].2;

    Some(ParsedFrontmatter {
        byte_len,
        fields,
        raw_yaml: raw_yaml.to_string(),
    })
}

/// Parse the inner body lines of a YAML frontmatter mapping into ordered semantic fields.
///
/// Returns `None` if no valid top-level `key:` mapping entries exist or if non-mapping top-level
/// lines (such as prose or a bare YAML sequence) are encountered.
pub fn parse_yaml_frontmatter_body(raw_yaml: &str) -> Option<Vec<FrontmatterField>> {
    let lines: Vec<&str> = raw_yaml.lines().collect();
    if lines.is_empty() {
        return None;
    }
    let mut fields = Vec::new();
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            idx += 1;
            continue;
        }
        // Top-level mapping entries cannot start with leading indentation or sequence dashes.
        if line.starts_with([' ', '\t']) {
            return None;
        }
        let (key, rest) = parse_mapping_key_value(line)?;
        idx += 1;

        let rest_trimmed_start = rest.trim_start_matches([' ', '\t']);
        let value = if rest_trimmed_start.is_empty() || rest_trimmed_start.starts_with('#') {
            // Collect indented continuation block (multi-line list, nested mapping, or scalar).
            let mut block_lines: Vec<&str> = Vec::new();
            let mut peek = idx;
            while peek < lines.len() {
                let next = lines[peek];
                let nt = next.trim();
                if nt.is_empty() {
                    block_lines.push("");
                    peek += 1;
                    continue;
                }
                if next.starts_with([' ', '\t']) || (nt.starts_with("- ") && !nt.contains(": ")) || nt == "-"
                {
                    block_lines.push(next);
                    peek += 1;
                    continue;
                }
                break;
            }
            while block_lines.last().is_some_and(|l| l.is_empty()) {
                block_lines.pop();
            }
            idx = peek;
            if block_lines.is_empty() {
                FrontmatterValue::Empty
            } else if let Some(items) = try_parse_block_sequence(&block_lines) {
                FrontmatterValue::List(items)
            } else {
                let dedented = dedent_block_lines(&block_lines, false);
                if dedented.trim().is_empty() {
                    FrontmatterValue::Empty
                } else {
                    FrontmatterValue::Text(dedented)
                }
            }
        } else if let Some((folded, chomp)) = parse_block_scalar_header(rest_trimmed_start) {
            let mut block_lines: Vec<&str> = Vec::new();
            let mut peek = idx;
            while peek < lines.len() {
                let next = lines[peek];
                if next.trim().is_empty() {
                    block_lines.push("");
                    peek += 1;
                    continue;
                }
                if next.starts_with([' ', '\t']) {
                    block_lines.push(next);
                    peek += 1;
                    continue;
                }
                break;
            }
            idx = peek;
            let mut text = dedent_block_lines(&block_lines, folded);
            match chomp {
                Chomp::Strip => {
                    while text.ends_with('\n') {
                        text.pop();
                    }
                }
                Chomp::Clip => {
                    while text.ends_with('\n') {
                        text.pop();
                    }
                    if !text.is_empty() {
                        text.push('\n');
                    }
                }
                Chomp::Keep => {}
            }
            let text = text.trim_end_matches('\n').to_string();
            if text.is_empty() {
                FrontmatterValue::Empty
            } else {
                FrontmatterValue::Text(text)
            }
        } else {
            let cleaned = strip_inline_comment(rest_trimmed_start).trim();
            classify_inline_value(&key, cleaned)
        };

        fields.push(FrontmatterField { key, value });
    }

    if fields.is_empty() { None } else { Some(fields) }
}

/// Default expand state for block cards / Mobile PWA:
/// - Frontmatter-only or short (`<= 4` fields): expanded.
/// - Long (`> 4` fields) with body content: collapsed into summary header.
pub fn frontmatter_default_expanded(fm: &ParsedFrontmatter, has_body: bool) -> bool {
    !has_body || fm.fields.len() <= DEFAULT_EXPANDED_MAX_FIELDS
}

/// Extract the primary identity string from the first non-empty `title` or `name` field.
pub fn frontmatter_primary_title(fm: &ParsedFrontmatter) -> Option<String> {
    for target in ["title", "name"] {
        if let Some(field) = fm
            .fields
            .iter()
            .find(|f| f.key.eq_ignore_ascii_case(target) && !f.value.is_empty())
        {
            let plain = field.value.display_plain();
            if !plain.is_empty() {
                return Some(plain);
            }
        }
    }
    None
}

/// Compute collapsed header identity and up to 3 high-signal highlight fields.
pub fn summarize_frontmatter(fm: &ParsedFrontmatter) -> FrontmatterSummary<'_> {
    let mut title_field_idx: Option<usize> = None;
    let mut primary_title: Option<String> = None;
    for target in ["title", "name"] {
        if let Some((idx, field)) = fm
            .fields
            .iter()
            .enumerate()
            .find(|(_, f)| f.key.eq_ignore_ascii_case(target) && !f.value.is_empty())
        {
            let plain = field.value.display_plain();
            if !plain.is_empty() {
                title_field_idx = Some(idx);
                primary_title = Some(plain);
                break;
            }
        }
    }

    let mut ranked: Vec<(u8, usize, &FrontmatterField)> = fm
        .fields
        .iter()
        .enumerate()
        .filter(|(idx, f)| Some(*idx) != title_field_idx && !f.value.is_empty())
        .map(|(idx, f)| (highlight_priority(f), idx, f))
        .collect();
    ranked.sort_by_key(|(prio, idx, _)| (*prio, *idx));

    let highlights = ranked
        .into_iter()
        .take(SUMMARY_MAX_HIGHLIGHTS)
        .map(|(_, _, f)| f)
        .collect();

    FrontmatterSummary {
        primary_title,
        highlights,
    }
}

fn highlight_priority(field: &FrontmatterField) -> u8 {
    let k = field.key.to_ascii_lowercase();
    if matches!(
        k.as_str(),
        "enabled" | "active" | "draft" | "published" | "archived"
    ) && matches!(field.value, FrontmatterValue::Bool(_))
    {
        return 0;
    }
    if matches!(
        k.as_str(),
        "status"
            | "type"
            | "schema"
            | "cron"
            | "schedule"
            | "date"
            | "published"
            | "updated"
            | "author"
            | "tags"
            | "category"
            | "categories"
            | "policy"
            | "model"
            | "version"
            | "lang"
    ) {
        return 1;
    }
    if matches!(field.value, FrontmatterValue::Bool(_)) {
        return 2;
    }
    3
}

/// Estimate logical rendered height in pixels for VirtualList sizing.
pub fn estimate_frontmatter_height_px(fm: &ParsedFrontmatter, expanded: bool, col_w: f32) -> f32 {
    if !expanded {
        // Collapsed single-row header; allow gentle bump when narrow columns wrap summary pills.
        let summary_rows = if col_w < 380.0 { 2.0 } else { 1.0 };
        return 34.0 + (summary_rows - 1.0) * 20.0;
    }
    let key_w = compute_key_column_width(fm);
    let val_col_w = (col_w - key_w - 38.0).max(120.0);
    let mut rows_h = 0.0f32;
    for field in &fm.fields {
        let plain = field.value.display_plain();
        let visual_lines = match &field.value {
            FrontmatterValue::Text(t) => t
                .lines()
                .map(|ln| {
                    let units: f32 = ln.chars().map(|c| if c.is_ascii() { 1.0 } else { 1.85 }).sum();
                    (units * 7.0 / val_col_w).ceil().max(1.0)
                })
                .sum::<f32>()
                .max(1.0),
            FrontmatterValue::List(items) => {
                let total_chars: usize = items.iter().map(|s| s.chars().count() + 4).sum();
                ((total_chars as f32 * 6.8) / val_col_w).ceil().max(1.0)
            }
            _ => {
                let units: f32 = plain.chars().map(|c| if c.is_ascii() { 1.0 } else { 1.85 }).sum();
                (units * 7.2 / val_col_w).ceil().max(1.0)
            }
        };
        rows_h += 5.0 + visual_lines * 18.0;
    }
    // Header (32px) + divider (1px) + vertical padding (12px) + rows + bottom margin (10px).
    32.0 + 13.0 + rows_h + 10.0
}

fn compute_key_column_width(fm: &ParsedFrontmatter) -> f32 {
    let max_key_chars = fm.fields.iter().map(|f| f.key.chars().count()).max().unwrap_or(6);
    (max_key_chars as f32 * 7.2 + 16.0).clamp(84.0, 168.0)
}

fn truncate_summary_chars(raw: &str, max_chars: usize) -> String {
    let mut chars = raw.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_none() || max_chars <= 1 {
        prefix
    } else {
        let mut out: String = raw.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

// ---------------------------------------------------------------------------
// YAML frontmatter parsing helpers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Chomp {
    Strip,
    Clip,
    Keep,
}

fn parse_mapping_key_value(line: &str) -> Option<(String, &str)> {
    let trimmed_start = line;
    if let Some(first) = trimmed_start.chars().next()
        && (first == '"' || first == '\'')
    {
        let (key, rest) = parse_quoted_prefix(trimmed_start, first)?;
        let rest = rest.trim_start_matches([' ', '\t']);
        let after_colon = rest.strip_prefix(':')?;
        if !after_colon.is_empty() && !after_colon.starts_with([' ', '\t']) {
            return None;
        }
        if key.trim().is_empty() {
            return None;
        }
        return Some((key, after_colon));
    }

    // Reject sequence markers or block headers at top level.
    if trimmed_start.starts_with("- ") || trimmed_start.starts_with("? ") || trimmed_start.starts_with(": ") {
        return None;
    }

    let (raw_key, after_colon) = trimmed_start.split_once(':')?;
    if !after_colon.is_empty() && !after_colon.starts_with([' ', '\t']) {
        return None;
    }
    let key = raw_key.trim();
    if key.is_empty() || key.contains(['[', ']', '{', '}', '#']) || key.chars().any(char::is_whitespace) {
        return None;
    }
    Some((key.to_string(), after_colon))
}

fn parse_quoted_prefix(s: &str, quote: char) -> Option<(String, &str)> {
    let bytes = s.as_bytes();
    if bytes.first().copied() != Some(quote as u8) {
        return None;
    }
    let mut out = String::new();
    let mut i = 1usize;
    while i < bytes.len() {
        let ch = s[i..].chars().next()?;
        if quote == '"' {
            if ch == '\\' {
                i += 1;
                let esc = s[i..].chars().next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
                i += esc.len_utf8();
                continue;
            }
            if ch == '"' {
                return Some((out, &s[i + 1..]));
            }
        } else if ch == '\'' {
            if s[i + 1..].starts_with('\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            return Some((out, &s[i + 1..]));
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    None
}

fn parse_block_scalar_header(raw: &str) -> Option<(bool, Chomp)> {
    let first = raw.chars().next()?;
    let folded = match first {
        '|' => false,
        '>' => true,
        _ => return None,
    };
    let rest = &raw[1..];
    let mut chomp = Chomp::Clip;
    let mut seen_digit = false;
    let mut seen_chomp = false;
    for ch in rest.chars() {
        match ch {
            '-' if !seen_chomp => {
                chomp = Chomp::Strip;
                seen_chomp = true;
            }
            '+' if !seen_chomp => {
                chomp = Chomp::Keep;
                seen_chomp = true;
            }
            '1'..='9' if !seen_digit => {
                seen_digit = true;
            }
            ' ' | '\t' => break,
            _ => return None,
        }
    }
    Some((folded, chomp))
}

fn strip_inline_comment(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        if in_single {
            if b == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' if i == 0 => in_double = true,
            b'\'' if i == 0 => in_single = true,
            b'#' if i > 0 && matches!(bytes[i - 1], b' ' | b'\t') => {
                return &raw[..i];
            }
            _ => {}
        }
        i += 1;
    }
    raw
}

fn try_parse_block_sequence(lines: &[&str]) -> Option<Vec<String>> {
    let mut items = Vec::new();
    let mut saw_item = false;
    for line in lines {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let item_raw = t.strip_prefix("- ").or_else(|| (t == "-").then_some(""))?;
        saw_item = true;
        items.push(unquote_scalar(strip_inline_comment(item_raw).trim()));
    }
    saw_item.then_some(items)
}

fn dedent_block_lines(lines: &[&str], folded: bool) -> String {
    let min_indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.bytes().take_while(|&b| b == b' ' || b == b'\t').count())
        .min()
        .unwrap_or(0);
    let trimmed_lines: Vec<&str> = lines
        .iter()
        .map(|l| {
            if l.trim().is_empty() {
                ""
            } else {
                &l[min_indent.min(l.len())..]
            }
        })
        .collect();
    if !folded {
        return trimmed_lines.join("\n");
    }
    let mut out = String::new();
    for (idx, line) in trimmed_lines.iter().enumerate() {
        if line.is_empty() {
            out.push('\n');
        } else {
            if idx > 0 && !out.is_empty() && !out.ends_with('\n') {
                out.push(' ');
            }
            out.push_str(line);
        }
    }
    out
}

fn unquote_scalar(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with('"')
        && let Some((val, rest)) = parse_quoted_prefix(t, '"')
        && rest.trim().is_empty()
    {
        return val;
    }
    if t.starts_with('\'')
        && let Some((val, rest)) = parse_quoted_prefix(t, '\'')
        && rest.trim().is_empty()
    {
        return val;
    }
    t.to_string()
}

fn parse_flow_list(raw: &str) -> Option<Vec<String>> {
    let inner = raw.strip_prefix('[')?.strip_suffix(']')?;
    let inner = inner.trim();
    if inner.is_empty() {
        return Some(Vec::new());
    }
    let mut items = Vec::new();
    let mut buf = String::new();
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<char> = None;

    while i < bytes.len() {
        let ch = inner[i..].chars().next()?;
        if let Some(q) = quote {
            if q == '"' && ch == '\\' && i + 1 < bytes.len() {
                let esc = inner[i + 1..].chars().next()?;
                match esc {
                    '"' => buf.push('"'),
                    '\\' => buf.push('\\'),
                    'n' => buf.push('\n'),
                    't' => buf.push('\t'),
                    other => buf.push(other),
                }
                i += 1 + esc.len_utf8();
                continue;
            }
            if ch == q {
                if q == '\'' && inner[i + 1..].starts_with('\'') {
                    buf.push('\'');
                    i += 2;
                    continue;
                }
                quote = None;
                i += 1;
                continue;
            }
            buf.push(ch);
            i += ch.len_utf8();
            continue;
        }
        match ch {
            '"' | '\'' if buf.trim().is_empty() => {
                buf.clear();
                quote = Some(ch);
            }
            ',' => {
                let item = buf.trim();
                if !item.is_empty() {
                    items.push(item.to_string());
                }
                buf.clear();
            }
            _ => buf.push(ch),
        }
        i += ch.len_utf8();
    }
    if quote.is_some() {
        return None;
    }
    let tail = buf.trim();
    if !tail.is_empty() {
        items.push(tail.to_string());
    }
    Some(items)
}

fn classify_inline_value(key: &str, raw: &str) -> FrontmatterValue {
    if raw.is_empty() {
        return FrontmatterValue::Empty;
    }
    if raw.starts_with('[')
        && raw.ends_with(']')
        && let Some(items) = parse_flow_list(raw)
    {
        return if items.is_empty() {
            FrontmatterValue::Empty
        } else {
            FrontmatterValue::List(items)
        };
    }

    let is_quoted = (raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2)
        || (raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2);
    let unquoted = unquote_scalar(raw);

    if !is_quoted {
        let lower = unquoted.to_ascii_lowercase();
        if matches!(lower.as_str(), "null" | "~") {
            return FrontmatterValue::Empty;
        }
        if matches!(lower.as_str(), "true" | "false") {
            return FrontmatterValue::Bool(lower == "true");
        }
        if is_numeric_scalar(&unquoted) {
            return FrontmatterValue::Number(unquoted);
        }
    }

    if unquoted.is_empty() {
        return FrontmatterValue::Empty;
    }

    if is_code_scalar(key, &unquoted) {
        FrontmatterValue::Code(unquoted)
    } else {
        FrontmatterValue::Text(unquoted)
    }
}

fn is_numeric_scalar(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    if s.is_empty() {
        return false;
    }
    let mut parts = s.split('.');
    let int_part = parts.next().unwrap_or("");
    if int_part.is_empty() || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(frac) => parts.next().is_none() && !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()),
    }
}

fn is_technical_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "schema"
            | "cron"
            | "timezone"
            | "tz"
            | "id"
            | "policy"
            | "mode"
            | "slug"
            | "version"
            | "lang"
            | "type"
            | "status"
            | "model"
            | "schedule"
            | "channel"
            | "target"
            | "name"
    ) || k.ends_with("_id")
        || k.ends_with("_policy")
        || k.ends_with("_mode")
}

fn is_prose_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(k.as_str(), "title" | "description" | "summary" | "note" | "notes")
}

fn is_code_scalar(key: &str, value: &str) -> bool {
    if is_prose_key(key) || value.contains('\n') || !value.is_ascii() {
        return false;
    }
    if value.starts_with("http://") || value.starts_with("https://") {
        return false;
    }
    if is_technical_key(key) {
        return true;
    }
    // Looks like a 5- or 6-field cron expression or identifier token without whitespace.
    let fields: Vec<&str> = value.split_whitespace().collect();
    if (fields.len() == 5 || fields.len() == 6)
        && fields.iter().all(|f| {
            !f.is_empty()
                && f.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'*' | b'/' | b'-' | b','))
        })
    {
        return true;
    }
    if fields.len() == 1 && (value.contains('/') || value.contains('_') || looks_like_iso_date(value)) {
        return true;
    }
    false
}

fn looks_like_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 10
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUTINE_SAMPLE: &str = concat!(
        "---\n",
        "schema: ahub-routine/v1\n",
        "name: remind-notify-shaogang-backend-p1-1\n",
        "enabled: true\n",
        "cron: \"0 9 21 12 *\"\n",
        "timezone: Asia/Shanghai\n",
        "policy: read_only\n",
        "delivery_mode: thread\n",
        "target_channel_id: 15798299992152498187\n",
        "silent_if_noop: false\n",
        "respect_quiet_hours: false\n",
        "missed_policy: catch_up_once\n",
        "---\n",
        "提醒用户今天（周一）早上通知同事。\n",
    );

    #[test]
    fn parses_routine_frontmatter_losslessly_and_defaults_collapsed() {
        let fm = parse_leading_frontmatter(ROUTINE_SAMPLE).expect("valid frontmatter");
        assert_eq!(fm.fields.len(), 11);
        assert_eq!(
            fm.fields[0],
            FrontmatterField {
                key: "schema".into(),
                value: FrontmatterValue::Code("ahub-routine/v1".into()),
            }
        );
        assert_eq!(fm.fields[2].value, FrontmatterValue::Bool(true));
        assert_eq!(fm.fields[3].value, FrontmatterValue::Code("0 9 21 12 *".into()));
        assert_eq!(
            fm.fields[7].value,
            FrontmatterValue::Number("15798299992152498187".into())
        );
        assert_eq!(fm.fields[8].value, FrontmatterValue::Bool(false));
        assert!(&ROUTINE_SAMPLE[fm.byte_len..].starts_with("提醒用户"));
        assert!(!frontmatter_default_expanded(&fm, true));
        assert!(frontmatter_default_expanded(&fm, false));

        let summary = summarize_frontmatter(&fm);
        assert_eq!(
            summary.primary_title.as_deref(),
            Some("remind-notify-shaogang-backend-p1-1")
        );
        assert_eq!(summary.highlights.len(), 3);
        assert_eq!(summary.highlights[0].key, "enabled");
    }

    #[test]
    fn handles_bom_crlf_ellipsis_lists_scalars_nested_and_urls() {
        let src = concat!(
            "\u{feff}---\r\n",
            "title: \"Hello: World #1\"\r\n",
            "url: https://example.com/docs#section\r\n",
            "tags: [rust, \"gpui, ui\"] # inline comment\r\n",
            "notes: |-\r\n",
            "  line one\r\n",
            "  line two\r\n",
            "summary: >-\r\n",
            "  folded one\r\n",
            "  folded two\r\n",
            "aliases:\r\n",
            "  - alpha\r\n",
            "  - 'beta''s'\r\n",
            "meta:\r\n",
            "  owner: alice\r\n",
            "empty_key:\r\n",
            "...\r\n",
            "Body\r\n",
        );
        let fm = parse_leading_frontmatter(src).expect("valid frontmatter");
        assert_eq!(&src[fm.byte_len..], "Body\r\n");
        assert_eq!(
            fm.fields[0].value,
            FrontmatterValue::Text("Hello: World #1".into())
        );
        assert_eq!(
            fm.fields[1].value,
            FrontmatterValue::Text("https://example.com/docs#section".into())
        );
        assert_eq!(
            fm.fields[2].value,
            FrontmatterValue::List(vec!["rust".into(), "gpui, ui".into()])
        );
        assert_eq!(
            fm.fields[3].value,
            FrontmatterValue::Text("line one\nline two".into())
        );
        assert_eq!(
            fm.fields[4].value,
            FrontmatterValue::Text("folded one folded two".into())
        );
        assert_eq!(
            fm.fields[5].value,
            FrontmatterValue::List(vec!["alpha".into(), "beta's".into()])
        );
        assert_eq!(fm.fields[6].value, FrontmatterValue::Text("owner: alice".into()));
        assert_eq!(fm.fields[7].value, FrontmatterValue::Empty);
    }

    #[test]
    fn rejects_unclosed_and_non_mapping_horizontal_rules() {
        assert!(parse_leading_frontmatter("---\n# Heading\n").is_none());
        assert!(parse_leading_frontmatter("---\nSome prose\n---\n").is_none());
        assert!(parse_leading_frontmatter("---\n- item\n---\n").is_none());
        assert!(parse_leading_frontmatter("---\n---\n").is_none());
    }

    #[test]
    fn short_frontmatter_defaults_expanded_with_body() {
        let src = "---\ntitle: Quick Note\ndate: 2026-12-24\n---\nBody";
        let fm = parse_leading_frontmatter(src).expect("valid short frontmatter");
        assert!(frontmatter_default_expanded(&fm, true));
        assert_eq!(fm.fields[1].value, FrontmatterValue::Code("2026-12-24".into()));
    }
}
