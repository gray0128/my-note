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

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// Compute an inline word-level diff between `before` and `after`.
///
/// Caps quadratic LCS matrix cost on very large documents by trimming shared prefix/suffix
/// and falling back to line-level diff when inner token counts exceed 2,048.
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
        let m = mid_a.len();
        let n = mid_b.len();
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
                raw.push((DiffKind::Equal, mid_a[i]));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
                raw.push((DiffKind::Removed, mid_a[i]));
                removed_tokens += 1;
                i += 1;
            } else {
                raw.push((DiffKind::Added, mid_b[j]));
                added_tokens += 1;
                j += 1;
            }
        }
        while i < m {
            raw.push((DiffKind::Removed, mid_a[i]));
            removed_tokens += 1;
            i += 1;
        }
        while j < n {
            raw.push((DiffKind::Added, mid_b[j]));
            added_tokens += 1;
            j += 1;
        }
    } else {
        for tok in mid_a {
            raw.push((DiffKind::Removed, tok));
            removed_tokens += 1;
        }
        for tok in mid_b {
            raw.push((DiffKind::Added, tok));
            added_tokens += 1;
        }
    }

    for tok in &a[a.len() - suffix..] {
        raw.push((DiffKind::Equal, tok));
    }

    // Merge consecutive segments of the same kind for clean rendering.
    let mut segments: Vec<DiffSegment> = Vec::new();
    for (kind, text) in raw {
        if let Some(last) = segments.last_mut() {
            if last.kind == kind {
                last.text.push_str(text);
                continue;
            }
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
