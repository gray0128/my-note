//! Pure Sans-I/O SemVer 2.0.0 parser and comparator for D13 edge version negotiation
//! (`docs/interface-contracts.md` §1 & §4, `ADR-09`, D13).
//!
//! Matches the exact Cloud Worker TypeScript specification:
//! `^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$`
//! (after trimming whitespace). Never panics; returns `None` / `false` on malformed input.

use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedSemver<'a> {
    major: &'a str,
    minor: &'a str,
    patch: &'a str,
    prerelease: Option<&'a str>,
}

fn is_non_leading_zero_uint(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        return false;
    }
    bytes.iter().all(|b| b.is_ascii_digit())
}

fn is_valid_ext_chars(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

fn cmp_uint_str(a: &str, b: &str) -> Ordering {
    let a_norm = a.trim_start_matches('0');
    let b_norm = b.trim_start_matches('0');
    a_norm.len().cmp(&b_norm.len()).then_with(|| a_norm.cmp(b_norm))
}

fn parse_semver(raw: &str) -> Option<ParsedSemver<'_>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_v = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let before_build = match without_v.split_once('+') {
        Some((pre, build)) => {
            if !is_valid_ext_chars(build) {
                return None;
            }
            pre
        }
        None => without_v,
    };
    let (core_part, prerelease) = match before_build.split_once('-') {
        Some((core, pre)) => {
            if !is_valid_ext_chars(pre) {
                return None;
            }
            (core, Some(pre))
        }
        None => (before_build, None),
    };

    let mut core_iter = core_part.split('.');
    let major = core_iter.next()?;
    let minor = core_iter.next()?;
    let patch = core_iter.next()?;
    if core_iter.next().is_some() {
        return None;
    }
    if !is_non_leading_zero_uint(major)
        || !is_non_leading_zero_uint(minor)
        || !is_non_leading_zero_uint(patch)
    {
        return None;
    }

    Some(ParsedSemver {
        major,
        minor,
        patch,
        prerelease,
    })
}

/// Returns `true` iff `s` (after trimming whitespace) is a valid SemVer matching D13 specification.
pub fn is_valid_semver(s: &str) -> bool {
    parse_semver(s).is_some()
}

/// Validates `s` and returns its trimmed, leading-`v`-stripped canonical string representation.
pub fn normalize_semver(s: &str) -> Option<String> {
    let _ = parse_semver(s)?;
    let trimmed = s.trim();
    Some(trimmed.strip_prefix('v').unwrap_or(trimmed).to_string())
}

/// Pure Sans-I/O SemVer comparator (`cmpSemver(a, b)`):
/// 1. Compare `(major, minor, patch)` numerically.
/// 2. Release `>` prerelease (`0.6.0 > 0.6.0-rc.1`).
/// 3. Both prerelease: split by `.`, numeric segments compare numerically, mixed compare ASCII-lexicographically,
///    numeric `<` non-numeric, shorter prefix `<` longer when shared segments match.
///
/// Build metadata (`+...`) is ignored for precedence per SemVer 2.0.0.
pub fn semver_cmp(a: &str, b: &str) -> Option<Ordering> {
    let pa = parse_semver(a)?;
    let pb = parse_semver(b)?;

    let core_ord = cmp_uint_str(pa.major, pb.major)
        .then_with(|| cmp_uint_str(pa.minor, pb.minor))
        .then_with(|| cmp_uint_str(pa.patch, pb.patch));
    if core_ord != Ordering::Equal {
        return Some(core_ord);
    }

    match (pa.prerelease, pb.prerelease) {
        (None, None) => Some(Ordering::Equal),
        (None, Some(_)) => Some(Ordering::Greater),
        (Some(_), None) => Some(Ordering::Less),
        (Some(pre_a), Some(pre_b)) => {
            let mut it_a = pre_a.split('.');
            let mut it_b = pre_b.split('.');
            loop {
                match (it_a.next(), it_b.next()) {
                    (None, None) => return Some(Ordering::Equal),
                    (None, Some(_)) => return Some(Ordering::Less),
                    (Some(_), None) => return Some(Ordering::Greater),
                    (Some(sa), Some(sb)) => {
                        let a_num = !sa.is_empty() && sa.bytes().all(|b| b.is_ascii_digit());
                        let b_num = !sb.is_empty() && sb.bytes().all(|b| b.is_ascii_digit());
                        let seg_ord = match (a_num, b_num) {
                            (true, true) => cmp_uint_str(sa, sb),
                            (true, false) => Ordering::Less,
                            (false, true) => Ordering::Greater,
                            (false, false) => sa.cmp(sb),
                        };
                        if seg_ord != Ordering::Equal {
                            return Some(seg_ord);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_and_invalid_semver_cases() {
        let valid = [
            "0.0.0",
            "0.1.0",
            "0.6.0",
            "v0.6.0",
            "  v1.2.3-rc.1+build.42  ",
            "99.0.0",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-0.3.7",
            "1.0.0-x.7.z.92",
            "1.0.0-x-y-z.--",
            "1.0.0+20130313144700",
        ];
        for s in valid {
            assert!(is_valid_semver(s), "expected valid SemVer: {s:?}");
        }

        let invalid = [
            "",
            "   ",
            "0.6",
            "0.6.0.1",
            "V0.6.0",
            "vv0.6.0",
            "01.0.0",
            "0.01.0",
            "0.0.01",
            "1.0.0-",
            "1.0.0+",
            "1.0.0-rc_1",
            "1.0.0+build_1",
            "1.0.0+a+b",
            "latest",
            "-1.0.0",
        ];
        for s in invalid {
            assert!(!is_valid_semver(s), "expected invalid SemVer: {s:?}");
            assert_eq!(
                semver_cmp(s, "0.6.0"),
                None,
                "invalid lhs must return None: {s:?}"
            );
            assert_eq!(
                semver_cmp("0.6.0", s),
                None,
                "invalid rhs must return None: {s:?}"
            );
            assert_eq!(normalize_semver(s), None);
        }
    }

    #[test]
    fn semver_precedence_release_prerelease_numeric_lexical_and_v_prefix() {
        // Basic core tuple ordering & v-prefix equivalence
        assert_eq!(semver_cmp("0.6.0", "v0.6.0"), Some(Ordering::Equal));
        assert_eq!(
            semver_cmp(" v0.6.0+sha.abcdef ", "0.6.0+other"),
            Some(Ordering::Equal)
        );
        assert_eq!(semver_cmp("0.6.0", "0.5.99"), Some(Ordering::Greater));
        assert_eq!(semver_cmp("0.6.0", "0.7.0"), Some(Ordering::Less));
        assert_eq!(semver_cmp("1.0.0", "0.99.99"), Some(Ordering::Greater));

        // Release > pre-release
        assert_eq!(semver_cmp("0.6.0", "0.6.0-rc.1"), Some(Ordering::Greater));
        assert_eq!(semver_cmp("0.6.0-rc.1", "0.6.0"), Some(Ordering::Less));

        // Numeric vs lexical pre-release segments & SemVer 2.0.0 §11 chain
        assert_eq!(semver_cmp("0.6.0-rc.2", "0.6.0-rc.10"), Some(Ordering::Less));
        assert_eq!(semver_cmp("0.6.0-rc.10", "0.6.0-rc.2"), Some(Ordering::Greater));
        assert_eq!(semver_cmp("0.6.0-2", "0.6.0-alpha"), Some(Ordering::Less));
        assert_eq!(semver_cmp("0.6.0-alpha", "0.6.0-beta"), Some(Ordering::Less));

        let chain = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
        ];
        for w in chain.windows(2) {
            assert_eq!(
                semver_cmp(w[0], w[1]),
                Some(Ordering::Less),
                "expected {} < {}",
                w[0],
                w[1]
            );
            assert_eq!(
                semver_cmp(w[1], w[0]),
                Some(Ordering::Greater),
                "expected {} > {}",
                w[1],
                w[0]
            );
        }

        assert_eq!(normalize_semver(" v0.7.0-rc.1 "), Some("0.7.0-rc.1".to_string()));
        assert_eq!(normalize_semver("99.0.0"), Some("99.0.0".to_string()));
    }
}
