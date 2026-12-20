//! Inline word-level diff engine for single-block history timeline & conflict inspection.
//!
//! Splits text into Unicode words, CJK characters, punctuation, and whitespace tokens so
//! both English prose/code and CJK notes produce readable inline word-level diffs.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Equal,
    Removed,
    Added,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSegment {
    pub kind: DiffKind,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlineWordDiff {
    pub segments: Vec<DiffSegment>,
    pub added_tokens: usize,
    pub removed_tokens: usize,
}

/// Tokenize text into word / CJK-char / punctuation / whitespace atoms preserving exact bytes.
pub fn tokenize_words(input: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut chars = input.char_indices().peekable();
    while let Some(&(start, ch)) = chars.peek() {
        if ch.is_whitespace() {
            let mut end = start + ch.len_utf8();
            chars.next();
            while let Some(&(idx, next)) = chars.peek() {
                if next.is_whitespace() && (next == '\n') == (ch == '\n') {
                    end = idx + next.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(&input[start..end]);
        } else if is_word_char(ch) {
            let mut end = start + ch.len_utf8();
            chars.next();
            while let Some(&(idx, next)) = chars.peek() {
                if is_word_char(next) {
                    end = idx + next.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(&input[start..end]);
        } else {
            // Single CJK character or punctuation symbol.
            chars.next();
            tokens.push(&input[start..start + ch.len_utf8()]);
        }
    }
    tokens
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11FF   // Hangul Jamo
        | 0x3040..=0x30FF // Hiragana & Katakana
        | 0x3100..=0x312F // Bopomofo
        | 0x3130..=0x318F // Hangul Compatibility Jamo
        | 0x31F0..=0x31FF // Katakana Phonetic Extensions
        | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0xFF65..=0xFF9F // Halfwidth Katakana
        | 0x20000..=0x2EBEF // CJK Unified Ideographs Extensions B-F
        | 0x30000..=0x323AF // CJK Unified Ideographs Extensions G-I
    )
}

fn is_word_char(ch: char) -> bool {
    (ch.is_alphanumeric() && !is_cjk(ch)) || ch == '_'
}

fn lcs_diff_slices<'a>(a: &[&'a str], b: &[&'a str], max_matrix_cells: usize) -> Vec<(DiffKind, &'a str)> {
    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < (a.len() - prefix)
        && suffix < (b.len() - prefix)
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];

    let mut out = Vec::with_capacity(a.len().max(b.len()));
    for &item in &a[..prefix] {
        out.push((DiffKind::Equal, item));
    }

    let m = mid_a.len();
    let n = mid_b.len();
    if m.saturating_mul(n) <= max_matrix_cells {
        let stride = n + 1;
        let mut dp = vec![0u32; (m + 1) * stride];
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i * stride + j] = if mid_a[i] == mid_b[j] {
                    dp[(i + 1) * stride + (j + 1)] + 1
                } else {
                    dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
                };
            }
        }
        let mut i = 0;
        let mut j = 0;
        while i < m && j < n {
            if mid_a[i] == mid_b[j] {
                out.push((DiffKind::Equal, mid_a[i]));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
                out.push((DiffKind::Removed, mid_a[i]));
                i += 1;
            } else {
                out.push((DiffKind::Added, mid_b[j]));
                j += 1;
            }
        }
        while i < m {
            out.push((DiffKind::Removed, mid_a[i]));
            i += 1;
        }
        while j < n {
            out.push((DiffKind::Added, mid_b[j]));
            j += 1;
        }
    } else {
        for &item in mid_a {
            out.push((DiffKind::Removed, item));
        }
        for &item in mid_b {
            out.push((DiffKind::Added, item));
        }
    }

    for &item in &a[a.len() - suffix..] {
        out.push((DiffKind::Equal, item));
    }
    out
}

/// Compute an inline word-level diff between `before` and `after`.
///
/// Caps quadratic LCS matrix cost on very large documents by trimming shared prefix/suffix
/// and falling back to line-level LCS diff when inner token counts exceed 2,048.
pub fn compute_inline_word_diff(before: &str, after: &str) -> InlineWordDiff {
    if before == after {
        let segments = if before.is_empty() {
            Vec::new()
        } else {
            vec![DiffSegment {
                kind: DiffKind::Equal,
                text: before.to_string(),
            }]
        };
        return InlineWordDiff {
            segments,
            added_tokens: 0,
            removed_tokens: 0,
        };
    }

    let a = tokenize_words(before);
    let b = tokenize_words(after);

    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < (a.len() - prefix)
        && suffix < (b.len() - prefix)
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];

    let mut raw: Vec<(DiffKind, &str)> = Vec::new();
    for tok in &a[..prefix] {
        raw.push((DiffKind::Equal, tok));
    }

    let mut added_tokens = 0usize;
    let mut removed_tokens = 0usize;

    if mid_a.len().saturating_mul(mid_b.len()) <= 2_048 * 2_048 {
        for (kind, tok) in lcs_diff_slices(mid_a, mid_b, 2_048 * 2_048) {
            match kind {
                DiffKind::Added => added_tokens += 1,
                DiffKind::Removed => removed_tokens += 1,
                DiffKind::Equal => {}
            }
            raw.push((kind, tok));
        }
    } else {
        // Line-level LCS fallback preserves shared lines inside very large diffs.
        let prefix_bytes: usize = a[..prefix].iter().map(|t| t.len()).sum();
        let suffix_bytes_a: usize = a[a.len() - suffix..].iter().map(|t| t.len()).sum();
        let suffix_bytes_b: usize = b[b.len() - suffix..].iter().map(|t| t.len()).sum();
        let mid_before = &before[prefix_bytes..before.len() - suffix_bytes_a];
        let mid_after = &after[prefix_bytes..after.len() - suffix_bytes_b];

        let lines_a: Vec<&str> = mid_before.split_inclusive('\n').collect();
        let lines_b: Vec<&str> = mid_after.split_inclusive('\n').collect();
        for (kind, line) in lcs_diff_slices(&lines_a, &lines_b, 4_096 * 4_096) {
            match kind {
                DiffKind::Added => added_tokens += tokenize_words(line).len().max(1),
                DiffKind::Removed => removed_tokens += tokenize_words(line).len().max(1),
                DiffKind::Equal => {}
            }
            raw.push((kind, line));
        }
    }

    for tok in &a[a.len() - suffix..] {
        raw.push((DiffKind::Equal, tok));
    }

    // Merge consecutive segments of the same kind for clean rendering.
    let mut segments: Vec<DiffSegment> = Vec::new();
    for (kind, text) in raw {
        if let Some(last) = segments.last_mut()
            && last.kind == kind
        {
            last.text.push_str(text);
            continue;
        }
        segments.push(DiffSegment {
            kind,
            text: text.to_string(),
        });
    }

    InlineWordDiff {
        segments,
        added_tokens,
        removed_tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenize_words_groups_unicode_words_and_splits_cjk_chars() {
        let tokens = tokenize_words("café naïve привет 中文笔记!");
        assert_eq!(
            tokens,
            vec![
                "café",
                " ",
                "naïve",
                " ",
                "привет",
                " ",
                "中",
                "文",
                "笔",
                "记",
                "!"
            ]
        );
    }

    #[test]
    fn large_diff_uses_line_level_lcs_fallback_preserving_shared_lines() {
        let mut before_lines = Vec::new();
        let mut after_lines = Vec::new();
        for i in 0..1200 {
            let line = format!("line_{i:04}: alpha beta gamma\n");
            if i == 10 {
                before_lines.push("line_0010: old_value\n".to_string());
                after_lines.push("line_0010: new_value\n".to_string());
            } else if i == 1100 {
                before_lines.push("line_1100: removed_here\n".to_string());
                after_lines.push("line_1100: added_here\n".to_string());
            } else {
                before_lines.push(line.clone());
                after_lines.push(line);
            }
        }
        let before = before_lines.concat();
        let after = after_lines.concat();
        let diff = compute_inline_word_diff(&before, &after);

        // Shared lines between line 10 and line 1100 must stay Equal, not dumped as Removed+Added.
        assert!(
            diff.segments
                .iter()
                .any(|s| s.kind == DiffKind::Equal && s.text.contains("line_0500: alpha beta gamma"))
        );

        let reconstructed_before: String = diff
            .segments
            .iter()
            .filter(|s| s.kind != DiffKind::Added)
            .map(|s| s.text.as_str())
            .collect();
        let reconstructed_after: String = diff
            .segments
            .iter()
            .filter(|s| s.kind != DiffKind::Removed)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(reconstructed_before, before);
        assert_eq!(reconstructed_after, after);
    }
}
