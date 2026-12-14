//! Five-tier fuzzy notebook matcher (char-index exact) & fast secret detector.
//!
//! Mirrors `web/src/components/bufferMatch.ts` and `mynote_core::vault::detect_secret_pattern`,
//! adding `mynote-pair://` pairing URI detection for clipboard/editor safety nudges.

/// Ranked fuzzy match result with non-overlapping inclusive-exclusive **char** index ranges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzyMatch {
    pub score: u32,
    pub ranges: Vec<(usize, usize)>,
}

/// Slice of a notebook name tagged for highlighted rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSegment {
    pub text: String,
    pub highlighted: bool,
}

#[inline]
fn to_lower_char_1to1(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

#[inline]
fn is_word_separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '-' | '_' | '.' | '/' | ':')
}

#[inline]
fn is_word_boundary(chars: &[char], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = chars[idx - 1];
    let curr = chars[idx];
    if is_word_separator(prev) {
        return true;
    }
    (prev.is_ascii_lowercase() || prev.is_ascii_digit()) && curr.is_ascii_uppercase()
}

fn merge_indices_to_ranges(indices: &[usize], max_len: usize) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &idx in indices {
        if idx >= max_len {
            continue;
        }
        if let Some(last) = ranges.last_mut()
            && last.1 == idx
        {
            last.1 = idx + 1;
        } else {
            ranges.push((idx, idx + 1));
        }
    }
    ranges
}

fn find_slice(haystack: &[char], needle: &[char], start: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(start.min(haystack.len()));
    }
    if start + needle.len() > haystack.len() {
        return None;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|offset| start + offset)
}

fn find_word_boundary_substring(
    chars: &[char],
    lower_chars: &[char],
    lower_query: &[char],
) -> Option<usize> {
    let mut pos = find_slice(lower_chars, lower_query, 1);
    while let Some(idx) = pos {
        if is_word_boundary(chars, idx) {
            return Some(idx);
        }
        pos = find_slice(lower_chars, lower_query, idx + 1);
    }
    None
}

fn match_subsequence(
    chars: &[char],
    lower_name: &[char],
    lower_query: &[char],
) -> Option<FuzzyMatch> {
    let n = lower_name.len();
    let m = lower_query.len();
    if m == 0 || m > n {
        return None;
    }

    let mut first_pass = Vec::with_capacity(m);
    let mut scan_q = 0usize;
    for (i, &ch) in lower_name.iter().enumerate() {
        if scan_q >= m {
            break;
        }
        if ch == lower_query[scan_q] {
            first_pass.push(i);
            scan_q += 1;
        }
    }
    if scan_q < m {
        return None;
    }

    if n > 128 || m > 64 {
        let ranges = merge_indices_to_ranges(&first_pass, n);
        let span = match (first_pass.first(), first_pass.last()) {
            (Some(&first), Some(&last)) => last - first + 1,
            _ => n,
        };
        let excess = (span.saturating_sub(m)).min(100) as i32;
        let score = (150 - excess).clamp(1, 299) as u32;
        return Some(FuzzyMatch { score, ranges });
    }

    const NEG_INF: i32 = -1_000_000_000;
    let mut dp = vec![vec![NEG_INF; n]; m];
    let mut prev_idx = vec![vec![usize::MAX; n]; m];

    for i in 0..n {
        if lower_name[i] != lower_query[0] {
            continue;
        }
        let mut score = 20i32;
        if i == 0 {
            score += 16;
        } else if is_word_boundary(chars, i) {
            score += 12;
        }
        score -= i.min(10) as i32;
        dp[0][i] = score;
    }

    for q in 1..m {
        for i in q..n {
            if lower_name[i] != lower_query[q] {
                continue;
            }
            let mut best_score = NEG_INF;
            let mut best_prev = usize::MAX;
            for p in (q - 1)..i {
                let prev = dp[q - 1][p];
                if prev <= NEG_INF / 2 {
                    continue;
                }
                let gap = i - p - 1;
                let mut step = 20i32;
                if gap == 0 {
                    step += 14;
                } else {
                    step -= gap.min(8) as i32;
                }
                if is_word_boundary(chars, i) {
                    step += 10;
                }
                let candidate = prev + step;
                if candidate > best_score {
                    best_score = candidate;
                    best_prev = p;
                }
            }
            dp[q][i] = best_score;
            prev_idx[q][i] = best_prev;
        }
    }

    let mut best_end = None;
    let mut best_total = NEG_INF;
    for i in (m - 1)..n {
        let val = dp[m - 1][i];
        if val > best_total {
            best_total = val;
            best_end = Some(i);
        }
    }
    let mut cur = best_end?;
    if best_total <= NEG_INF / 2 {
        return None;
    }

    let mut picked = vec![0usize; m];
    for q in (0..m).rev() {
        picked[q] = cur;
        cur = prev_idx[q][cur];
        if q > 0 && cur == usize::MAX {
            return None;
        }
    }

    let ranges = merge_indices_to_ranges(&picked, n);
    let length_penalty = (n - m).min(40) as i32;
    let avg_step = (f64::from(best_total) / (m.max(1) as f64)).round() as i32;
    let normalized = (100 + avg_step * 4 - length_penalty).clamp(1, 299) as u32;
    Some(FuzzyMatch {
        score: normalized,
        ranges,
    })
}

/// Rank and highlight a notebook name against a filter query using char indices.
///
/// Score tiers are strictly separated:
/// - `1000`: exact case-insensitive match
/// - `701..=800`: prefix match
/// - `501..=600`: word-boundary or camelCase substring match
/// - `301..=400`: general substring match
/// - `1..=299`: DP subsequence fuzzy match
/// - `0` (empty ranges): blank query
pub fn match_buffer_name(name: &str, query: &str) -> Option<FuzzyMatch> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(FuzzyMatch {
            score: 0,
            ranges: Vec::new(),
        });
    }

    let chars: Vec<char> = name.chars().collect();
    let lower_name: Vec<char> = chars.iter().copied().map(to_lower_char_1to1).collect();
    let lower_query: Vec<char> = trimmed.chars().map(to_lower_char_1to1).collect();
    let n = chars.len();
    let m = lower_query.len();

    if lower_name == lower_query {
        return Some(FuzzyMatch {
            score: 1000,
            ranges: if n > 0 { vec![(0, n)] } else { Vec::new() },
        });
    }

    if m <= n && lower_name[..m] == lower_query[..] {
        let penalty = (n - m).min(99) as u32;
        return Some(FuzzyMatch {
            score: 800 - penalty,
            ranges: if m > 0 { vec![(0, m)] } else { Vec::new() },
        });
    }

    if let Some(wb_idx) = find_word_boundary_substring(&chars, &lower_name, &lower_query) {
        let end = (wb_idx + m).min(n);
        let penalty = (wb_idx * 2 + (n - m)).min(99) as u32;
        return Some(FuzzyMatch {
            score: 600 - penalty,
            ranges: vec![(wb_idx, end)],
        });
    }

    if let Some(sub_idx) = find_slice(&lower_name, &lower_query, 0) {
        let end = (sub_idx + m).min(n);
        let penalty = (sub_idx * 2 + (n - m)).min(99) as u32;
        return Some(FuzzyMatch {
            score: 400 - penalty,
            ranges: vec![(sub_idx, end)],
        });
    }

    match_subsequence(&chars, &lower_name, &lower_query)
}

/// Split `text` into highlighted and plain segments given char-index `ranges`.
pub fn split_highlight_segments(text: &str, ranges: &[(usize, usize)]) -> Vec<HighlightSegment> {
    if text.is_empty() {
        return Vec::new();
    }
    if ranges.is_empty() {
        return vec![HighlightSegment {
            text: text.to_owned(),
            highlighted: false,
        }];
    }

    let mut char_to_byte: Vec<usize> = text.char_indices().map(|(b, _)| b).collect();
    char_to_byte.push(text.len());
    let char_len = char_to_byte.len() - 1;

    let mut segments = Vec::new();
    let mut cursor = 0usize;
    for &(raw_start, raw_end) in ranges {
        let start = raw_start.max(cursor).min(char_len);
        let end = raw_end.max(start).min(char_len);
        if start > cursor {
            segments.push(HighlightSegment {
                text: text[char_to_byte[cursor]..char_to_byte[start]].to_owned(),
                highlighted: false,
            });
        }
        if end > start {
            segments.push(HighlightSegment {
                text: text[char_to_byte[start]..char_to_byte[end]].to_owned(),
                highlighted: true,
            });
        }
        cursor = end;
    }
    if cursor < char_len {
        segments.push(HighlightSegment {
            text: text[char_to_byte[cursor]..].to_owned(),
            highlighted: false,
        });
    }
    segments
}

/// Fast zero-regex credential & pairing-URI scanner for paste-time Vault nudges.
///
/// Detects:
/// - `mynote-pair://` pairing URIs (`pairing_uri`)
/// - PEM private keys (`pem_private_key`)
/// - API keys `sk-...` (`api_key`)
/// - GitHub tokens `ghp_...`, `github_pat_...`, `gho_...`, `ghu_...`, `ghs_...`, `ghr_...` (`github_token`)
/// - AWS access keys `AKIA...` / `ASIA...` (`aws_access_key`)
/// - Slack tokens `xox[baprs]-...` (`slack_token`)
/// - High-entropy JWTs `eyJ... . eyJ... . <sig>` (`jwt_token`)
pub fn detect_secret_pattern_fast(text: &str) -> Option<&'static str> {
    if text.contains("mynote-pair://") {
        return Some("pairing_uri");
    }
    mynote_core::vault::detect_secret_pattern(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_returns_zero_score_and_no_ranges() {
        let m = match_buffer_name("Inbox", "   ").expect("blank query matches");
        assert_eq!(m.score, 0);
        assert!(m.ranges.is_empty());
    }

    #[test]
    fn five_tiers_maintain_strict_score_separation() {
        let exact = match_buffer_name("notes", "NOTES").unwrap();
        let prefix = match_buffer_name("notes-archive", "notes").unwrap();
        let word_boundary = match_buffer_name("work-notes", "notes").unwrap();
        let camel_case = match_buffer_name("workNotes", "Notes").unwrap();
        let substring = match_buffer_name("mynotesbox", "notes").unwrap();
        let subseq = match_buffer_name("n_o_t_e_s", "notes").unwrap();

        assert_eq!(exact.score, 1000);
        assert_eq!(exact.ranges, vec![(0, 5)]);

        assert!((701..=800).contains(&prefix.score));
        assert_eq!(prefix.ranges, vec![(0, 5)]);

        assert!((501..=600).contains(&word_boundary.score));
        assert_eq!(word_boundary.ranges, vec![(5, 10)]);

        assert!((501..=600).contains(&camel_case.score));
        assert_eq!(camel_case.ranges, vec![(4, 9)]);

        assert!((301..=400).contains(&substring.score));
        assert_eq!(substring.ranges, vec![(2, 7)]);

        assert!((1..=299).contains(&subseq.score));
        assert_eq!(
            subseq.ranges,
            vec![(0, 1), (2, 3), (4, 5), (6, 7), (8, 9)]
        );

        assert!(exact.score > prefix.score);
        assert!(prefix.score > word_boundary.score);
        assert!(word_boundary.score > substring.score);
        assert!(substring.score > subseq.score);
    }

    #[test]
    fn non_matching_query_returns_none() {
        assert!(match_buffer_name("Inbox", "xyz").is_none());
        assert!(match_buffer_name("abc", "abcd").is_none());
    }

    #[test]
    fn dp_subsequence_prefers_word_boundaries_and_adjacent_runs() {
        let m = match_buffer_name("api_design_notes", "adn").unwrap();
        assert!((1..=299).contains(&m.score));
        assert_eq!(m.ranges, vec![(0, 1), (4, 5), (11, 12)]);

        let long_name = "a".repeat(140) + "b_c";
        let long_match = match_buffer_name(&long_name, "abc").unwrap();
        assert!((1..=299).contains(&long_match.score));
        assert_eq!(long_match.ranges.len(), 3);
    }

    #[test]
    fn utf8_cjk_char_indices_split_cleanly_without_panics() {
        let name = "工作_Dev笔记";
        let m = match_buffer_name(name, "dev笔").unwrap();
        assert!((501..=600).contains(&m.score));
        assert_eq!(m.ranges, vec![(3, 7)]);

        let segs = split_highlight_segments(name, &m.ranges);
        assert_eq!(
            segs,
            vec![
                HighlightSegment {
                    text: "工作_".to_owned(),
                    highlighted: false,
                },
                HighlightSegment {
                    text: "Dev笔".to_owned(),
                    highlighted: true,
                },
                HighlightSegment {
                    text: "记".to_owned(),
                    highlighted: false,
                },
            ]
        );
    }

    #[test]
    fn detect_secret_pattern_fast_catches_all_required_patterns() {
        assert_eq!(
            detect_secret_pattern_fast(
                "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAK\n-----END RSA PRIVATE KEY-----"
            ),
            Some("pem_private_key")
        );
        assert_eq!(
            detect_secret_pattern_fast("OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnop"),
            Some("api_key")
        );
        assert_eq!(
            detect_secret_pattern_fast("ghp_1234567890abcdefghijklmnopQRSTUV"),
            Some("github_token")
        );
        assert_eq!(
            detect_secret_pattern_fast("github_pat_11ABCDEFGH0123456789_abcdefghij0123456789"),
            Some("github_token")
        );
        assert_eq!(
            detect_secret_pattern_fast("AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE"),
            Some("aws_access_key")
        );
        assert_eq!(
            detect_secret_pattern_fast(
                "Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
            ),
            Some("jwt_token")
        );
        assert_eq!(
            detect_secret_pattern_fast("mynote-pair://claim?ticket=abc123"),
            Some("pairing_uri")
        );

        assert_eq!(
            detect_secret_pattern_fast("SELECT id, title FROM notes WHERE archived = 0;"),
            None
        );
        assert_eq!(
            detect_secret_pattern_fast("{\"sk\": \"short\", \"note\": \"ok\"}"),
            None
        );
    }
}
