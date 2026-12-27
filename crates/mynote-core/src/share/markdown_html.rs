//! Escaped-first zero-XSS Markdown, YAML Frontmatter card, and lexical syntax highlighter
//! for `mynote-share:v1` Editorial Paper Showcase pages.
//!
//! Styling invariant: zero `border-left` / `border-inline-start` accent stripes on any card,
//! callout, frontmatter block, or blockquote; equal-sided 1px hairline borders only.

use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocEntry {
    pub level: u8,
    pub id: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontmatterField {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedShareBody {
    pub html: String,
    pub title: String,
    pub toc: Vec<TocEntry>,
    pub word_count: usize,
    pub has_frontmatter: bool,
}

pub fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\0' => {}
            _ => out.push(ch),
        }
    }
    out
}

pub fn escape_attr(raw: &str) -> String {
    escape_html(raw)
}

fn is_safe_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || trimmed.starts_with('#')
}

fn is_cjk_char(ch: char) -> bool {
    matches!(ch as u32,
        0x2E80..=0x2EFF | 0x3000..=0x303F | 0x3040..=0x30FF | 0x31C0..=0x31EF
        | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
        | 0x20000..=0x2A6DF | 0x2A700..=0x2EBEF | 0x30000..=0x3134F
    )
}

fn is_cjk_word_char(ch: char) -> bool {
    is_cjk_char(ch) && !matches!(ch as u32, 0x3000..=0x303F)
}

fn count_words(text: &str) -> usize {
    let mut count = 0usize;
    let mut in_word = false;
    for ch in text.chars() {
        if is_cjk_word_char(ch) {
            if in_word {
                count += 1;
                in_word = false;
            }
            count += 1;
        } else if ch.is_alphanumeric() || ch == '_' {
            in_word = true;
        } else if in_word {
            count += 1;
            in_word = false;
        }
    }
    if in_word {
        count += 1;
    }
    count
}

fn strip_inline_markdown(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut out = String::with_capacity(raw.len());
    while i < len {
        let ch = chars[i];
        if ch == '`' {
            let mut ticks = 0usize;
            while i + ticks < len && chars[i + ticks] == '`' {
                ticks += 1;
            }
            let start = i + ticks;
            let mut pos = start;
            let mut found = None;
            while pos + ticks <= len {
                if (0..ticks).all(|k| chars[pos + k] == '`')
                    && (pos + ticks == len || chars[pos + ticks] != '`')
                {
                    found = Some(pos);
                    break;
                }
                pos += 1;
            }
            if let Some(end) = found {
                let code: String = chars[start..end].iter().collect();
                out.push_str(&code);
                i = end + ticks;
                continue;
            }
        }
        if ch == '!' && i + 1 < len && chars[i + 1] == '[' {
            if let Some((alt, _url, next_i)) = parse_bracket_link(&chars, i + 1) {
                out.push_str(alt.trim());
                i = next_i;
                continue;
            }
        }
        if ch == '[' {
            if let Some((label, _url, next_i)) = parse_bracket_link(&chars, i) {
                out.push_str(&strip_inline_markdown(&label));
                i = next_i;
                continue;
            }
        }
        if ch == '*' && i + 1 < len && chars[i + 1] == '*' {
            if let Some(end) = find_delim(&chars, i + 2, "**") {
                let inner: String = chars[i + 2..end].iter().collect();
                out.push_str(&strip_inline_markdown(&inner));
                i = end + 2;
                continue;
            }
        }
        if ch == '~' && i + 1 < len && chars[i + 1] == '~' {
            if let Some(end) = find_delim(&chars, i + 2, "~~") {
                let inner: String = chars[i + 2..end].iter().collect();
                out.push_str(&strip_inline_markdown(&inner));
                i = end + 2;
                continue;
            }
        }
        if ch == '*' {
            if let Some(end) = find_single_delim(&chars, i + 1, '*') {
                let inner: String = chars[i + 1..end].iter().collect();
                out.push_str(&strip_inline_markdown(&inner));
                i = end + 1;
                continue;
            }
        }
        if ch != '\0' {
            out.push(ch);
        }
        i += 1;
    }
    out
}

fn truncate_title_clean(raw: &str, max_chars: usize) -> String {
    let chars: Vec<char> = raw.trim().chars().collect();
    if chars.len() <= max_chars {
        return chars.into_iter().collect();
    }
    let mut cut = max_chars;
    // Avoid cutting in the middle of an ASCII word when a clean boundary exists nearby.
    if cut < chars.len() && chars[cut - 1].is_ascii_alphanumeric() && chars[cut].is_ascii_alphanumeric() {
        if let Some(pos) = (cut.saturating_sub(16)..cut)
            .rev()
            .find(|&idx| !chars[idx].is_ascii_alphanumeric())
        {
            cut = pos;
        }
    }
    const TRIM_PUNCT: &[char] = &[
        '、', ',', '，', ';', '；', ':', '：', '(', '（', '[', '【', '/', '-',
    ];
    let prefix: String = chars[..cut]
        .iter()
        .collect::<String>()
        .trim_end_matches(|c: char| c.is_whitespace() || TRIM_PUNCT.contains(&c))
        .to_string();
    let base = if prefix.is_empty() {
        chars[..max_chars].iter().collect()
    } else {
        prefix
    };
    format!("{base}…")
}

fn slugify_heading(raw: &str, idx: usize) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if ch.is_alphanumeric() {
            slug.push(ch);
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        format!("section-{idx}")
    } else {
        format!("{trimmed}-{idx}")
    }
}

fn parse_frontmatter(input: &str) -> (Vec<FrontmatterField>, &str) {
    let trimmed = input.strip_prefix('\u{feff}').unwrap_or(input);
    let rest = if let Some(r) = trimmed.strip_prefix("---\n") {
        r
    } else {
        return (Vec::new(), input);
    };
    let Some(end_pos) = rest.find("\n---") else {
        return (Vec::new(), input);
    };
    let yaml_block = &rest[..end_pos];
    let after_marker = &rest[end_pos + 4..];
    let body = if let Some(r) = after_marker.strip_prefix('\n') {
        r
    } else if after_marker.is_empty() {
        ""
    } else {
        return (Vec::new(), input);
    };

    let mut fields = Vec::new();
    for line in yaml_block.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let key = k.trim();
        if key.is_empty() || key.contains(' ') {
            continue;
        }
        let val = v.trim().trim_matches('"').trim_matches('\'');
        fields.push(FrontmatterField {
            key: key.to_string(),
            value: val.to_string(),
        });
    }
    if fields.is_empty() {
        (Vec::new(), input)
    } else {
        (fields, body)
    }
}

fn render_frontmatter_card(fields: &[FrontmatterField]) -> String {
    let mut primary_title: Option<&str> = None;
    let mut summary_pills = String::new();
    let mut pill_count = 0usize;

    for f in fields {
        if primary_title.is_none()
            && (f.key.eq_ignore_ascii_case("title") || f.key.eq_ignore_ascii_case("name"))
        {
            primary_title = Some(&f.value);
            continue;
        }
        if pill_count < 3 {
            let v_low = f.value.to_ascii_lowercase();
            let pill_cls = if v_low == "true" || v_low == "yes" {
                "mn-fm-pill mn-fm-bool-on"
            } else if v_low == "false" || v_low == "no" {
                "mn-fm-pill mn-fm-bool-off"
            } else {
                "mn-fm-pill"
            };
            let _ = write!(
                summary_pills,
                "<span class=\"{pill_cls}\"><span class=\"mn-fm-pk\">{}</span> {}</span>",
                escape_html(&f.key),
                escape_html(&f.value)
            );
            pill_count += 1;
        }
    }

    let mut rows = String::new();
    for f in fields {
        let v_trim = f.value.trim();
        let val_html = if v_trim.starts_with('[') && v_trim.ends_with(']') {
            let inner = &v_trim[1..v_trim.len() - 1];
            let mut tags = String::new();
            for item in inner
                .split(',')
                .map(|s| s.trim().trim_matches('"').trim_matches('\''))
                .filter(|s| !s.is_empty())
            {
                let _ = write!(tags, "<span class=\"mn-tag\">{}</span>", escape_html(item));
            }
            if tags.is_empty() {
                escape_html(v_trim)
            } else {
                format!("<span class=\"mn-tags\">{tags}</span>")
            }
        } else {
            let v_low = v_trim.to_ascii_lowercase();
            if v_low == "true" {
                "<span class=\"mn-bool mn-bool-on\"><span class=\"mn-dot\"></span>true</span>".to_string()
            } else if v_low == "false" {
                "<span class=\"mn-bool mn-bool-off\"><span class=\"mn-dot\"></span>false</span>".to_string()
            } else if !v_trim.is_empty() && v_trim.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-')
            {
                format!("<span class=\"mn-tnum\">{}</span>", escape_html(v_trim))
            } else {
                escape_html(v_trim)
            }
        };
        let _ = write!(
            rows,
            "<div class=\"mn-fm-row\"><dt>{}</dt><dd>{val_html}</dd></div>",
            escape_html(&f.key)
        );
    }

    let open_attr = if fields.len() <= 4 { " open" } else { "" };
    let head_label = primary_title
        .map(escape_html)
        .unwrap_or_else(|| "Metadata".to_string());
    let count = fields.len();
    format!(
        "<details class=\"mn-fm-card\"{open_attr}>\
<summary class=\"mn-fm-head\">\
<span class=\"mn-fm-title\">{head_label}</span>\
<span class=\"mn-fm-pills\">{summary_pills}</span>\
<span class=\"mn-fm-count mn-tnum\">{count}</span>\
</summary>\
<dl class=\"mn-fm-grid\">{rows}</dl>\
</details>"
    )
}

fn lang_keywords(lang: &str) -> &'static [&'static str] {
    match lang {
        "rust" | "rs" => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
            "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
            "ref", "return", "Self", "self", "static", "struct", "super", "trait", "true", "type", "unsafe",
            "use", "where", "while",
        ],
        "ts" | "tsx" | "typescript" | "js" | "jsx" | "javascript" => &[
            "async",
            "await",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "default",
            "delete",
            "else",
            "enum",
            "export",
            "extends",
            "false",
            "finally",
            "for",
            "from",
            "function",
            "if",
            "implements",
            "import",
            "in",
            "interface",
            "let",
            "new",
            "null",
            "return",
            "static",
            "switch",
            "this",
            "throw",
            "true",
            "try",
            "type",
            "typeof",
            "undefined",
            "var",
            "while",
        ],
        "python" | "py" => &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
            "else", "except", "False", "finally", "for", "from", "if", "import", "in", "is", "lambda",
            "None", "not", "or", "pass", "raise", "return", "True", "try", "while", "with", "yield",
        ],
        "sql" => &[
            "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CREATE",
            "TABLE", "INDEX", "PRIMARY", "KEY", "NOT", "NULL", "CHECK", "AND", "OR", "JOIN", "LEFT", "ON",
            "GROUP", "BY", "ORDER", "ASC", "DESC", "LIMIT", "AS", "STRICT", "select", "from", "where",
            "insert", "into", "values", "update", "set", "delete", "create", "table", "index", "primary",
            "key", "not", "null", "check", "and", "or", "join", "left", "on", "group", "by", "order", "asc",
            "desc", "limit", "as", "strict",
        ],
        "go" => &[
            "break",
            "case",
            "chan",
            "const",
            "continue",
            "default",
            "defer",
            "else",
            "false",
            "for",
            "func",
            "go",
            "if",
            "import",
            "interface",
            "map",
            "nil",
            "package",
            "range",
            "return",
            "select",
            "struct",
            "switch",
            "true",
            "type",
            "var",
        ],
        "bash" | "sh" | "zsh" | "shell" => &[
            "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "case", "esac", "export",
            "local", "return", "exit", "true", "false", "echo",
        ],
        _ => &[],
    }
}

fn highlight_code_line(line: &str, lang: &str) -> String {
    let norm = lang.trim().to_ascii_lowercase();
    let is_json = norm == "json";
    let is_hash_cmt = matches!(
        norm.as_str(),
        "python" | "py" | "bash" | "sh" | "zsh" | "shell" | "toml" | "yaml" | "yml"
    );
    let is_sql_cmt = norm == "sql";
    let is_slash_cmt = matches!(
        norm.as_str(),
        "rust"
            | "rs"
            | "ts"
            | "tsx"
            | "typescript"
            | "js"
            | "jsx"
            | "javascript"
            | "go"
            | "css"
            | "c"
            | "cpp"
    );
    if !(is_json || is_hash_cmt || is_sql_cmt || is_slash_cmt) {
        return escape_html(line);
    }
    let kws = lang_keywords(&norm);

    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut out = String::with_capacity(line.len() + 16);

    while i < n {
        let ch = line[i..].chars().next().unwrap_or(' ');
        // Line comments
        if (is_slash_cmt && line[i..].starts_with("//"))
            || (is_hash_cmt && ch == '#')
            || (is_sql_cmt && line[i..].starts_with("--"))
        {
            let _ = write!(out, "<span class=\"tok-cmt\">{}</span>", escape_html(&line[i..]));
            break;
        }
        // Strings
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let start = i;
            i += ch.len_utf8();
            while i < n {
                let c = line[i..].chars().next().unwrap_or(' ');
                if c == '\\' {
                    i += c.len_utf8();
                    if i < n {
                        let next_c = line[i..].chars().next().unwrap_or(' ');
                        i += next_c.len_utf8();
                    }
                    continue;
                }
                i += c.len_utf8();
                if c == quote {
                    break;
                }
            }
            let seg = &line[start..i];
            let cls = if is_json && line[i..].trim_start().starts_with(':') {
                "tok-prop"
            } else {
                "tok-str"
            };
            let _ = write!(out, "<span class=\"{cls}\">{}</span>", escape_html(seg));
            continue;
        }
        // Numbers
        if ch.is_ascii_digit() {
            let start = i;
            while i < n {
                let c = bytes[i] as char;
                if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
                    i += 1;
                } else {
                    break;
                }
            }
            let _ = write!(
                out,
                "<span class=\"tok-num\">{}</span>",
                escape_html(&line[start..i])
            );
            continue;
        }
        // Identifiers / keywords / types / functions
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            while i < n {
                let c = bytes[i] as char;
                if c.is_ascii_alphanumeric() || c == '_' {
                    i += 1;
                } else {
                    break;
                }
            }
            let word = &line[start..i];
            if (is_json && matches!(word, "true" | "false" | "null")) || kws.contains(&word) {
                let _ = write!(out, "<span class=\"tok-kw\">{}</span>", escape_html(word));
            } else if bytes.get(i) == Some(&b'(') {
                let _ = write!(out, "<span class=\"tok-fn\">{}</span>", escape_html(word));
            } else if word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && word.chars().any(|c| c.is_ascii_lowercase())
            {
                let _ = write!(out, "<span class=\"tok-type\">{}</span>", escape_html(word));
            } else {
                out.push_str(&escape_html(word));
            }
            continue;
        }
        out.push_str(&escape_html(&line[i..i + ch.len_utf8()]));
        i += ch.len_utf8();
    }
    out
}

pub fn render_code_card(code: &str, lang: &str, allow_copy_btn: bool) -> String {
    let clean_lang = lang
        .trim()
        .chars()
        .take(24)
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '+')
        .collect::<String>()
        .to_ascii_lowercase();
    let label = if clean_lang.is_empty() {
        "text"
    } else {
        clean_lang.as_str()
    };

    let raw_lines: Vec<&str> = code.split('\n').collect();
    let line_count = raw_lines.len();
    let mut rows = String::with_capacity(code.len() * 2);
    for (idx, ln) in raw_lines.iter().enumerate() {
        let num = idx + 1;
        let hl = highlight_code_line(ln, label);
        let content = if hl.is_empty() { " " } else { hl.as_str() };
        let _ = write!(
            rows,
            "<div class=\"mn-code-line\"><span class=\"mn-ln mn-tnum\">{num}</span><span class=\"mn-lc\">{content}</span></div>"
        );
    }
    let copy_btn = if allow_copy_btn {
        format!(
            "<button type=\"button\" class=\"mn-copy-code\" data-copy-code=\"{}\" aria-label=\"Copy code\">Copy</button>",
            escape_attr(code)
        )
    } else {
        String::new()
    };
    let line_label = if line_count == 1 {
        "1 line".to_string()
    } else {
        format!("{line_count} lines")
    };
    format!(
        "<figure class=\"mn-code-card\" data-lang=\"{}\">\
<figcaption class=\"mn-code-head\">\
<span class=\"mn-code-lang\">{}</span>\
<span class=\"mn-code-meta\"><span class=\"mn-tnum\">{line_label}</span>{copy_btn}</span>\
</figcaption>\
<pre class=\"mn-code-pre\"><code>{rows}</code></pre>\
</figure>",
        escape_attr(label),
        escape_html(label)
    )
}

fn render_inline(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut out = String::with_capacity(raw.len());

    while i < len {
        let ch = chars[i];
        // Inline code `...`
        if ch == '`' {
            let mut ticks = 0usize;
            while i + ticks < len && chars[i + ticks] == '`' {
                ticks += 1;
            }
            let start = i + ticks;
            let mut pos = start;
            let mut found = None;
            while pos + ticks <= len {
                if (0..ticks).all(|k| chars[pos + k] == '`')
                    && (pos + ticks == len || chars[pos + ticks] != '`')
                {
                    found = Some(pos);
                    break;
                }
                pos += 1;
            }
            if let Some(end) = found {
                let code: String = chars[start..end].iter().collect();
                let _ = write!(out, "<code class=\"mn-ic\">{}</code>", escape_html(&code));
                i = end + ticks;
                continue;
            }
        }
        // Image ![alt](url) -> safe pill (never auto-fetch tracking pixels!)
        if ch == '!' && i + 1 < len && chars[i + 1] == '[' {
            if let Some((alt, url, next_i)) = parse_bracket_link(&chars, i + 1) {
                let label = if alt.trim().is_empty() {
                    "Image"
                } else {
                    alt.trim()
                };
                if is_safe_url(&url) {
                    let _ = write!(
                        out,
                        "<a class=\"mn-ext-img\" href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{}</a>",
                        escape_attr(&url),
                        escape_html(label)
                    );
                } else {
                    let _ = write!(out, "<span class=\"mn-ext-img\">{}</span>", escape_html(label));
                }
                i = next_i;
                continue;
            }
        }
        // Link [label](url)
        if ch == '[' {
            if let Some((label, url, next_i)) = parse_bracket_link(&chars, i) {
                if url.starts_with('#') && is_safe_url(&url) {
                    let _ = write!(
                        out,
                        "<a href=\"{}\">{}</a>",
                        escape_attr(&url),
                        render_inline(&label)
                    );
                } else if is_safe_url(&url) {
                    let _ = write!(
                        out,
                        "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{}</a>",
                        escape_attr(&url),
                        render_inline(&label)
                    );
                } else {
                    out.push_str(&escape_html(&label));
                }
                i = next_i;
                continue;
            }
        }
        // Bold **...**
        if ch == '*' && i + 1 < len && chars[i + 1] == '*' {
            if let Some(end) = find_delim(&chars, i + 2, "**") {
                let inner: String = chars[i + 2..end].iter().collect();
                let _ = write!(out, "<strong>{}</strong>", render_inline(&inner));
                i = end + 2;
                continue;
            }
        }
        // Strikethrough ~~...~~
        if ch == '~' && i + 1 < len && chars[i + 1] == '~' {
            if let Some(end) = find_delim(&chars, i + 2, "~~") {
                let inner: String = chars[i + 2..end].iter().collect();
                let _ = write!(out, "<del>{}</del>", render_inline(&inner));
                i = end + 2;
                continue;
            }
        }
        // Italic *...*
        if ch == '*' {
            if let Some(end) = find_single_delim(&chars, i + 1, '*') {
                let inner: String = chars[i + 1..end].iter().collect();
                let _ = write!(out, "<em>{}</em>", render_inline(&inner));
                i = end + 1;
                continue;
            }
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\0' => {}
            _ => out.push(ch),
        }
        i += 1;
    }
    out
}

fn find_delim(chars: &[char], from: usize, delim: &str) -> Option<usize> {
    let d: Vec<char> = delim.chars().collect();
    if chars.len() < from + d.len() {
        return None;
    }
    (from..=chars.len() - d.len()).find(|&idx| (0..d.len()).all(|k| chars[idx + k] == d[k]))
}

fn find_single_delim(chars: &[char], from: usize, delim: char) -> Option<usize> {
    if from >= chars.len() || chars[from].is_whitespace() {
        return None;
    }
    (from..chars.len()).find(|&idx| chars[idx] == delim && !chars[idx - 1].is_whitespace())
}

fn parse_bracket_link(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let close_b = (start + 1..chars.len()).find(|&k| chars[k] == ']')?;
    if close_b + 1 >= chars.len() || chars[close_b + 1] != '(' {
        return None;
    }
    let close_p = (close_b + 2..chars.len()).find(|&k| chars[k] == ')')?;
    let label: String = chars[start + 1..close_b].iter().collect();
    let url: String = chars[close_b + 2..close_p].iter().collect();
    Some((label, url.trim().to_string(), close_p + 1))
}

fn split_table_row(line: &str) -> Vec<String> {
    let mut t = line.trim();
    if let Some(rest) = t.strip_prefix('|') {
        t = rest;
    }
    if t.ends_with('|') && !t.ends_with("\\|") {
        t = &t[..t.len() - 1];
    }
    let chars: Vec<char> = t.chars().collect();
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut i = 0usize;
    let mut in_ticks = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() && chars[i + 1] == '|' && in_ticks == 0 {
            cur.push('|');
            i += 2;
            continue;
        }
        if ch == '`' {
            let mut run = 0usize;
            while i + run < chars.len() && chars[i + run] == '`' {
                run += 1;
            }
            if in_ticks == 0 {
                in_ticks = run;
            } else if run == in_ticks {
                in_ticks = 0;
            }
            for _ in 0..run {
                cur.push('`');
            }
            i += run;
            continue;
        }
        if ch == '|' && in_ticks == 0 {
            cells.push(cur.trim().to_string());
            cur.clear();
            i += 1;
            continue;
        }
        cur.push(ch);
        i += 1;
    }
    cells.push(cur.trim().to_string());
    cells
}

fn is_table_sep(line: &str) -> bool {
    let cols = split_table_row(line);
    !cols.is_empty()
        && cols.iter().all(|c| {
            let t = c.trim_matches(':').trim();
            !t.is_empty() && t.chars().all(|ch| ch == '-')
        })
}

fn is_hr_line(line: &str) -> bool {
    let t = line.trim();
    if t.len() < 3 {
        return false;
    }
    let mut chars = t.chars().filter(|c| !c.is_whitespace());
    let Some(first) = chars.next() else {
        return false;
    };
    matches!(first, '-' | '*' | '_')
        && t.chars().filter(|c| *c == first).count() >= 3
        && chars.all(|c| c == first)
}

fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let bytes = line.as_bytes();
    let mut level = 0usize;
    while level < bytes.len() && level < 6 && bytes[level] == b'#' {
        level += 1;
    }
    if level == 0 || bytes.get(level) != Some(&b' ') {
        return None;
    }
    Some((level as u8, line[level + 1..].trim()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListKind {
    Unordered,
    Task,
    Ordered,
}

struct ListMarker<'a> {
    indent: usize,
    kind: ListKind,
    order_start: Option<u32>,
    checked: Option<bool>,
    body: &'a str,
}

fn leading_indent(line: &str) -> usize {
    let mut col = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => col += 1,
            '\t' => col += 4,
            _ => break,
        }
    }
    col
}

fn parse_list_marker(line: &str) -> Option<ListMarker<'_>> {
    let indent = leading_indent(line);
    let t = line.trim_start();
    if let Some(rest) = t
        .strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .or_else(|| t.strip_prefix("+ "))
    {
        if let Some(after) = rest.strip_prefix("[ ] ").or_else(|| rest.strip_prefix("[ ]")) {
            return Some(ListMarker {
                indent,
                kind: ListKind::Task,
                order_start: None,
                checked: Some(false),
                body: after.trim_start(),
            });
        }
        if let Some(after) = rest.strip_prefix("[x] ").or_else(|| rest.strip_prefix("[X] ")) {
            return Some(ListMarker {
                indent,
                kind: ListKind::Task,
                order_start: None,
                checked: Some(true),
                body: after.trim_start(),
            });
        }
        return Some(ListMarker {
            indent,
            kind: ListKind::Unordered,
            order_start: None,
            checked: None,
            body: rest,
        });
    }
    let dot = t.find(". ")?;
    if dot == 0 || dot > 6 || !t[..dot].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = t[..dot].parse::<u32>().ok()?;
    Some(ListMarker {
        indent,
        kind: ListKind::Ordered,
        order_start: Some(num),
        checked: None,
        body: t[dot + 2..].trim_start(),
    })
}

fn next_non_blank(lines: &[&str], from: usize) -> Option<usize> {
    (from..lines.len()).find(|&idx| !lines[idx].trim().is_empty())
}

fn render_list_block(lines: &[&str], i: &mut usize, base_indent: usize) -> String {
    let Some(first) = parse_list_marker(lines[*i]) else {
        return String::new();
    };
    let is_ordered = first.kind == ListKind::Ordered;
    let start_num = first.order_start.unwrap_or(1);
    let mut is_task_list = false;
    let mut items = String::new();

    while *i < lines.len() {
        let Some(next_idx) = next_non_blank(lines, *i) else {
            break;
        };
        let Some(marker) = parse_list_marker(lines[next_idx]) else {
            break;
        };
        if marker.indent != base_indent || (marker.kind == ListKind::Ordered) != is_ordered {
            break;
        }
        *i = next_idx + 1;
        let mut item_html = String::new();
        match marker.checked {
            Some(checked) => {
                is_task_list = true;
                let attr = if checked { " checked" } else { "" };
                let _ = write!(
                    item_html,
                    "<input type=\"checkbox\" disabled{attr}><span>{}</span>",
                    render_inline(marker.body)
                );
            }
            None => {
                item_html.push_str(&render_inline(marker.body));
            }
        }
        while let Some(child_idx) = next_non_blank(lines, *i) {
            let Some(child) = parse_list_marker(lines[child_idx]) else {
                break;
            };
            if child.indent <= base_indent {
                break;
            }
            *i = child_idx;
            item_html.push_str(&render_list_block(lines, i, child.indent));
        }
        let li_cls = if marker.checked.is_some() {
            " class=\"mn-task\""
        } else {
            ""
        };
        let _ = write!(items, "<li{li_cls}>{item_html}</li>");
    }

    if is_ordered {
        if start_num != 1 {
            format!("<ol start=\"{start_num}\">{items}</ol>")
        } else {
            format!("<ol>{items}</ol>")
        }
    } else if is_task_list {
        format!("<ul class=\"mn-task-list\">{items}</ul>")
    } else {
        format!("<ul>{items}</ul>")
    }
}

/// Compile raw block content into safe escaped-first HTML, extracted title, and heading TOC.
pub fn render_share_body(content: &str, lang: &str, allow_copy_btn: bool) -> RenderedShareBody {
    let normalized = content
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\0', "");
    let norm_lang = lang.trim().to_ascii_lowercase();
    let is_md = matches!(
        norm_lang.as_str(),
        "" | "markdown" | "md" | "text" | "txt" | "plaintext"
    );

    if !is_md {
        let html = render_code_card(&normalized, &norm_lang, allow_copy_btn);
        let word_count = count_words(&normalized);
        return RenderedShareBody {
            html,
            title: format!(
                "{} snippet",
                if norm_lang.is_empty() {
                    "Text"
                } else {
                    norm_lang.as_str()
                }
            ),
            toc: Vec::new(),
            word_count,
            has_frontmatter: false,
        };
    }

    let (fm_fields, body_str) = parse_frontmatter(&normalized);
    let has_frontmatter = !fm_fields.is_empty();
    let mut fm_title: Option<String> = fm_fields
        .iter()
        .find(|f| f.key.eq_ignore_ascii_case("title") || f.key.eq_ignore_ascii_case("name"))
        .map(|f| f.value.clone())
        .filter(|s| !s.trim().is_empty());

    let mut out = String::new();
    if has_frontmatter {
        out.push_str(&render_frontmatter_card(&fm_fields));
    }

    let lines: Vec<&str> = body_str.lines().collect();
    let mut i = 0usize;
    let mut toc = Vec::new();
    let mut first_heading: Option<String> = None;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        // Fenced code block
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = &trimmed[..3];
            let fence_lang = trimmed[3..].trim();
            let mut buf = String::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with(fence) {
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            out.push_str(&render_code_card(&buf, fence_lang, allow_copy_btn));
            continue;
        }
        // Heading
        if let Some((level, text)) = parse_heading(trimmed) {
            let plain = strip_inline_markdown(text);
            if first_heading.is_none() {
                first_heading = Some(plain.clone());
            }
            let id = slugify_heading(&plain, toc.len() + 1);
            toc.push(TocEntry {
                level,
                id: id.clone(),
                text: plain,
            });
            let _ = write!(
                out,
                "<h{level} id=\"{}\">{}</h{level}>",
                escape_attr(&id),
                render_inline(text)
            );
            i += 1;
            continue;
        }
        // Horizontal rule
        if is_hr_line(trimmed) {
            out.push_str("<hr class=\"mn-hr\">");
            i += 1;
            continue;
        }
        // Equal-1px recessed blockquote (NO border-left accent bar!)
        if trimmed.starts_with('>') {
            let mut q_lines = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('>') {
                let q = lines[i].trim().strip_prefix('>').unwrap_or("").trim_start();
                q_lines.push(render_inline(q));
                i += 1;
            }
            let _ = write!(
                out,
                "<blockquote class=\"mn-quote\"><p>{}</p></blockquote>",
                q_lines.join("<br>")
            );
            continue;
        }
        // GFM Table
        if i + 1 < lines.len() && trimmed.contains('|') && is_table_sep(lines[i + 1]) {
            let headers = split_table_row(trimmed);
            i += 2;
            let mut tbody = String::new();
            while i < lines.len() && !lines[i].trim().is_empty() && lines[i].contains('|') {
                let cells = split_table_row(lines[i]);
                tbody.push_str("<tr>");
                for c in cells {
                    let _ = write!(tbody, "<td>{}</td>", render_inline(&c));
                }
                tbody.push_str("</tr>");
                i += 1;
            }
            let mut thead = String::new();
            for h in headers {
                let _ = write!(thead, "<th>{}</th>", render_inline(&h));
            }
            let _ = write!(
                out,
                "<div class=\"mn-table-wrap\"><table><thead><tr>{thead}</tr></thead><tbody>{tbody}</tbody></table></div>"
            );
            continue;
        }
        // Nested / Ordered / Unordered / Task list
        if let Some(marker) = parse_list_marker(line) {
            out.push_str(&render_list_block(&lines, &mut i, marker.indent));
            continue;
        }
        // Paragraph
        let mut p_lines = Vec::new();
        while i < lines.len() {
            let cur = lines[i];
            let ct = cur.trim();
            if ct.is_empty()
                || ct.starts_with("```")
                || ct.starts_with("~~~")
                || ct.starts_with('>')
                || parse_heading(ct).is_some()
                || is_hr_line(ct)
                || parse_list_marker(cur).is_some()
                || (i + 1 < lines.len() && ct.contains('|') && is_table_sep(lines[i + 1]))
            {
                break;
            }
            p_lines.push(render_inline(ct));
            i += 1;
        }
        if !p_lines.is_empty() {
            let _ = write!(out, "<p>{}</p>", p_lines.join("<br>"));
        }
    }

    let fallback_title = body_str
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| {
            let plain = strip_inline_markdown(l.trim_start_matches('#').trim());
            truncate_title_clean(&plain, 60)
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Shared Note".to_string());
    let title = fm_title.take().or(first_heading).unwrap_or(fallback_title);
    let word_count = count_words(body_str);

    RenderedShareBody {
        html: out,
        title,
        toc,
        word_count,
        has_frontmatter,
    }
}
