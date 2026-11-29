//! Zero-import Core WASM 3-Export ABI v1 official plugin: `dev-toolkit` (`< 50 KiB`, D12 / Issue #110).
//!
//! Capabilities (`docs/official-plugins-spec.md` §3.1):
//! - `semantic-diff`: Recursive RFC 8259 JSON key canonicalizer & normalized line diff (`View { Diff }`)
//! - `inspect-tokens`: Deterministic JWT, Unix Epoch, URL/Query, IPv4 CIDR, and 5-field Cron parser (`View { Kv }`)
//! - `inline-hints`: 1-based per-line diagnostic gutter annotations (`Gutter`)
//! - `base64-encode` / `base64-decode` / `url-encode` / `url-decode`: Pure-memory codecs (`ReplaceContent`)

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
#[cfg(target_arch = "wasm32")]
use core::alloc::GlobalAlloc;
use core::alloc::Layout;
#[cfg(target_arch = "wasm32")]
use core::cell::UnsafeCell;
use core::cmp::Ordering;

pub const PLUGIN_WASM_ABI_VERSION: u32 = 1;
const ZERO_LEN_SENTINEL_PTR: u32 = 1;
#[cfg(target_arch = "wasm32")]
const WASM_PAGE_BYTES: usize = 65_536;
#[cfg(target_arch = "wasm32")]
const NUM_SIZE_CLASSES: usize = 22;
const MAX_KV_ITEMS: usize = 256;
const MAX_GUTTER_LINES: usize = 1_000;

const MIN_UTC_SEC: i64 = -62_135_596_800; // 0000-01-01T00:00:00Z
const MAX_UTC_SEC: i64 = 253_402_300_799; // 9999-12-31T23:59:59Z

type JsonObj = Vec<(String, JsonVal)>;

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    core::arch::wasm32::unreachable()
}

#[cfg(target_arch = "wasm32")]
unsafe extern "C" {
    static __heap_base: u8;
}

#[cfg(target_arch = "wasm32")]
struct WasmSlabAlloc {
    state: UnsafeCell<AllocState>,
}

#[cfg(target_arch = "wasm32")]
struct AllocState {
    initialized: bool,
    bump_ptr: usize,
    bump_end: usize,
    free_lists: [usize; NUM_SIZE_CLASSES],
}

#[cfg(target_arch = "wasm32")]
unsafe impl Sync for WasmSlabAlloc {}

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOCATOR: WasmSlabAlloc = WasmSlabAlloc {
    state: UnsafeCell::new(AllocState {
        initialized: false,
        bump_ptr: 0,
        bump_end: 0,
        free_lists: [0; NUM_SIZE_CLASSES],
    }),
};

#[cfg(target_arch = "wasm32")]
fn size_class_and_bytes(layout: Layout) -> Option<(usize, usize)> {
    let min_bytes = layout.size().max(layout.align()).max(16);
    let block_bytes = min_bytes.checked_next_power_of_two()?;
    let class = (block_bytes.trailing_zeros() as usize).saturating_sub(4);
    if class >= NUM_SIZE_CLASSES {
        return None;
    }
    Some((class, block_bytes))
}

#[cfg(target_arch = "wasm32")]
unsafe impl GlobalAlloc for WasmSlabAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let Some((class, block_bytes)) = size_class_and_bytes(layout) else {
            return core::ptr::null_mut();
        };
        let st = unsafe { &mut *self.state.get() };
        if !st.initialized {
            let base = (&raw const __heap_base) as usize;
            st.bump_ptr = (base + 15) & !15;
            st.bump_end = core::arch::wasm32::memory_size(0) * WASM_PAGE_BYTES;
            st.initialized = true;
        }
        let Some(&head) = st.free_lists.get(class) else {
            return core::ptr::null_mut();
        };
        if head != 0 {
            if let Some(slot) = st.free_lists.get_mut(class) {
                *slot = unsafe { *(head as *const usize) };
            }
            return head as *mut u8;
        }
        let aligned_ptr = (st.bump_ptr + (block_bytes - 1)) & !(block_bytes - 1);
        let Some(new_bump) = aligned_ptr.checked_add(block_bytes) else {
            return core::ptr::null_mut();
        };
        if new_bump > st.bump_end {
            let needed_pages = (new_bump - st.bump_end).div_ceil(WASM_PAGE_BYTES);
            if core::arch::wasm32::memory_grow(0, needed_pages) == usize::MAX {
                return core::ptr::null_mut();
            }
            st.bump_end = core::arch::wasm32::memory_size(0) * WASM_PAGE_BYTES;
        }
        st.bump_ptr = new_bump;
        aligned_ptr as *mut u8
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ptr.is_null() {
            return;
        }
        let Some((class, _)) = size_class_and_bytes(layout) else {
            return;
        };
        let st = unsafe { &mut *self.state.get() };
        let Some(slot) = st.free_lists.get_mut(class) else {
            return;
        };
        let addr = ptr as usize;
        unsafe {
            *(addr as *mut usize) = *slot;
        }
        *slot = addr;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mynote_abi_version() -> u32 {
    PLUGIN_WASM_ABI_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn mynote_alloc(len: u32) -> u32 {
    if len == 0 {
        return ZERO_LEN_SENTINEL_PTR;
    }
    let Ok(layout) = Layout::from_size_align(len as usize, 1) else {
        return 0;
    };
    let ptr = unsafe { alloc::alloc::alloc(layout) };
    ptr as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn mynote_dealloc(ptr: u32, len: u32) {
    if len == 0 || ptr <= ZERO_LEN_SENTINEL_PTR {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(len as usize, 1) {
        unsafe { alloc::alloc::dealloc(ptr as *mut u8, layout) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mynote_invoke(ptr: u32, len: u32) -> u64 {
    let input_bytes: &[u8] = if len == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) }
    };
    pack_response(invoke_bytes(input_bytes))
}

fn invoke_bytes(input_bytes: &[u8]) -> Vec<u8> {
    let response_json = match core::str::from_utf8(input_bytes) {
        Ok(req_str) => handle_request_str(req_str),
        Err(_) => plugin_error_json("invalid UTF-8 request payload"),
    };
    response_json.into_bytes()
}

fn pack_response(bytes: Vec<u8>) -> u64 {
    if bytes.is_empty() {
        return (ZERO_LEN_SENTINEL_PTR as u64) << 32;
    }
    let boxed: Box<[u8]> = bytes.into_boxed_slice();
    let len = boxed.len() as u32;
    let ptr = Box::into_raw(boxed) as *mut u8 as u32;
    ((ptr as u64) << 32) | (len as u64)
}

/// Emit a structured error payload that causes both `WasmPluginHost` (`mynote-core::PluginResult`)
/// and the Tier 2 Web Worker (`sandbox.ts`) to surface `PLUGIN_EXECUTION_FAILED` (exit code `7`)
/// with the diagnostic message intact and zero Guest trap.
fn plugin_error_json(msg: &str) -> String {
    let mut kind_msg = String::with_capacity(7 + msg.len());
    kind_msg.push_str("error: ");
    kind_msg.push_str(msg);

    let mut out = Vec::with_capacity(2);
    obj_insert(&mut out, String::from("error"), JsonVal::Str(String::from(msg)));
    obj_insert(&mut out, String::from("kind"), JsonVal::Str(kind_msg));
    JsonVal::Object(out).to_compact_json()
}

fn plugin_error_prefix(prefix: &str, detail: &str) -> String {
    let mut s = String::with_capacity(prefix.len() + detail.len());
    s.push_str(prefix);
    s.push_str(detail);
    plugin_error_json(&s)
}

fn handle_request_str(req_str: &str) -> String {
    let parsed = match JsonVal::parse(req_str) {
        Ok(v) => v,
        Err(msg) => return plugin_error_prefix("invalid request JSON: ", msg),
    };
    let JsonVal::Object(map) = parsed else {
        return plugin_error_json("request root must be a JSON object");
    };

    let slot = obj_get(&map, "slot")
        .and_then(JsonVal::as_str)
        .unwrap_or("command");
    let default_action = match slot {
        "inspector" => "inspect-tokens",
        "transform" => "base64-encode",
        _ => "semantic-diff",
    };
    let action = obj_get(&map, "action")
        .and_then(JsonVal::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_action);
    let content = obj_get(&map, "content").and_then(JsonVal::as_str).unwrap_or("");
    let args = match obj_get(&map, "args") {
        Some(JsonVal::Object(a)) => Some(a.as_slice()),
        _ => None,
    };

    match action {
        "semantic-diff" => handle_semantic_diff(content, args),
        "inspect-tokens" => handle_inspect_tokens(content),
        "inline-hints" => handle_inline_hints(content),
        "base64-encode" => emit_replace_content_with_fuse(content, base64_encode_str(content)),
        "base64-decode" => match base64_decode_utf8(content) {
            Ok(s) => emit_replace_content_with_fuse(content, s),
            Err(msg) => plugin_error_json(msg),
        },
        "url-encode" => emit_replace_content_with_fuse(content, url_encode_str(content)),
        "url-decode" => match url_decode_utf8(content) {
            Ok(s) => emit_replace_content_with_fuse(content, s),
            Err(msg) => plugin_error_json(msg),
        },
        other => plugin_error_prefix("unknown dev-toolkit action: ", other),
    }
}

// ============================================================================
// Panic-Free Byte / UTF-8 Substring & Sorted-Vec Object Helpers
// ============================================================================

#[inline]
fn sub_str(s: &str, start: usize, end: usize) -> Option<&str> {
    s.as_bytes()
        .get(start..end)
        .and_then(|b| core::str::from_utf8(b).ok())
}

#[inline]
fn sub_str_from(s: &str, start: usize) -> Option<&str> {
    s.as_bytes()
        .get(start..)
        .and_then(|b| core::str::from_utf8(b).ok())
}

#[inline]
fn find_byte(s: &str, needle: u8) -> Option<usize> {
    s.as_bytes().iter().position(|&b| b == needle)
}

#[inline]
fn rfind_byte(s: &str, needle: u8) -> Option<usize> {
    s.as_bytes().iter().rposition(|&b| b == needle)
}

#[inline]
fn contains_byte(s: &str, needle: u8) -> bool {
    find_byte(s, needle).is_some()
}

fn split_once_byte(s: &str, sep: u8) -> Option<(&str, &str)> {
    let idx = find_byte(s, sep)?;
    Some((sub_str(s, 0, idx)?, sub_str_from(s, idx + 1)?))
}

fn trim_ascii_str(s: &str) -> &str {
    let b = s.as_bytes();
    let mut start = 0usize;
    let mut end = b.len();
    while let Some(&c) = b.get(start) {
        if c.is_ascii_whitespace() {
            start += 1;
        } else {
            break;
        }
    }
    while end > start {
        if let Some(&c) = b.get(end - 1) {
            if c.is_ascii_whitespace() {
                end -= 1;
                continue;
            }
        }
        break;
    }
    sub_str(s, start, end).unwrap_or("")
}

fn strip_trailing_cr(s: &str) -> &str {
    let b = s.as_bytes();
    if b.last() == Some(&b'\r') {
        sub_str(s, 0, b.len() - 1).unwrap_or(s)
    } else {
        s
    }
}

struct AsciiSplit<'a> {
    rem: Option<&'a str>,
    sep: u8,
}

impl<'a> Iterator for AsciiSplit<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let cur = self.rem?;
        match split_once_byte(cur, self.sep) {
            Some((head, tail)) => {
                self.rem = Some(tail);
                Some(head)
            }
            None => {
                self.rem = None;
                Some(cur)
            }
        }
    }
}

fn split_ascii(s: &str, sep: u8) -> AsciiSplit<'_> {
    AsciiSplit { rem: Some(s), sep }
}

struct AsciiWsSplit<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> Iterator for AsciiWsSplit<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let b = self.s.as_bytes();
        while let Some(&c) = b.get(self.pos) {
            if c.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos >= b.len() {
            return None;
        }
        let start = self.pos;
        while let Some(&c) = b.get(self.pos) {
            if !c.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
        sub_str(self.s, start, self.pos)
    }
}

fn split_ws(s: &str) -> AsciiWsSplit<'_> {
    AsciiWsSplit { s, pos: 0 }
}

fn obj_insert(obj: &mut JsonObj, key: String, val: JsonVal) {
    let kb = key.as_bytes();
    let mut lo = 0usize;
    let mut hi = obj.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let Some((mk, _)) = obj.get(mid) else {
            break;
        };
        match mk.as_bytes().cmp(kb) {
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
            Ordering::Equal => {
                if let Some(slot) = obj.get_mut(mid) {
                    slot.1 = val;
                }
                return;
            }
        }
    }
    obj.push((key, val));
    let mut j = obj.len().saturating_sub(1);
    while j > lo {
        if let Some([prev, cur]) = obj.get_mut(j - 1..=j) {
            core::mem::swap(prev, cur);
        }
        j -= 1;
    }
}

fn obj_get<'a>(obj: &'a [(String, JsonVal)], key: &str) -> Option<&'a JsonVal> {
    let kb = key.as_bytes();
    let mut lo = 0usize;
    let mut hi = obj.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let (mk, mv) = obj.get(mid)?;
        match mk.as_bytes().cmp(kb) {
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
            Ordering::Equal => return Some(mv),
        }
    }
    None
}

fn obj_has(obj: &[(String, JsonVal)], key: &str) -> bool {
    obj_get(obj, key).is_some()
}

// ============================================================================
// 1. Semantic Diff (`semantic-diff`)
// ============================================================================

fn extract_indent(args: Option<&[(String, JsonVal)]>) -> Result<usize, &'static str> {
    let Some(args) = args else {
        return Ok(2);
    };
    let Some(val) = obj_get(args, "indent") else {
        return Ok(2);
    };
    let raw = match val {
        JsonVal::RawNumber(s) => s.as_str(),
        JsonVal::Str(s) => trim_ascii_str(s),
        _ => return Err("option 'indent' must be an integer in 0..=8"),
    };
    let n = parse_i64_exact_int(raw).ok_or("option 'indent' must be an integer in 0..=8")?;
    if !(0..=8).contains(&n) {
        return Err("option 'indent' out of range (expected 0..=8)");
    }
    Ok(n as usize)
}

fn extract_delimiter(args: Option<&[(String, JsonVal)]>) -> Result<&str, &'static str> {
    let Some(args) = args else {
        return Ok("===");
    };
    let Some(val) = obj_get(args, "delimiter") else {
        return Ok("===");
    };
    let Some(s) = val.as_str() else {
        return Err("option 'delimiter' must be a non-empty single-line string");
    };
    if s.is_empty() || contains_byte(s, b'\n') || contains_byte(s, b'\r') {
        return Err("option 'delimiter' must be a non-empty single-line string");
    }
    Ok(s)
}

fn line_equals_after_stripping_cr(raw_line: &str, target: &str) -> bool {
    if !contains_byte(raw_line, b'\r') {
        return raw_line == target;
    }
    let mut t_bytes = target.as_bytes().iter().copied();
    for &b in raw_line.as_bytes() {
        if b == b'\r' {
            continue;
        }
        if t_bytes.next() != Some(b) {
            return false;
        }
    }
    t_bytes.next().is_none()
}

fn split_by_delimiter_line<'a>(content: &'a str, delimiter: &str) -> Option<(&'a str, &'a str)> {
    let bytes = content.as_bytes();
    let mut line_start = 0usize;
    while line_start <= bytes.len() {
        let rel_nl = bytes
            .get(line_start..)
            .and_then(|s| s.iter().position(|&b| b == b'\n'));
        let (line_end, next_start) = match rel_nl {
            Some(off) => (line_start + off, line_start + off + 1),
            None => (bytes.len(), bytes.len() + 1),
        };
        let raw_line = sub_str(content, line_start, line_end).unwrap_or("");
        if line_equals_after_stripping_cr(raw_line, delimiter) {
            let left = if line_start == 0 {
                ""
            } else {
                let mut left_end = line_start - 1;
                if left_end > 0 && bytes.get(left_end - 1) == Some(&b'\r') {
                    left_end -= 1;
                }
                sub_str(content, 0, left_end).unwrap_or("")
            };
            let right = sub_str_from(content, next_start).unwrap_or("");
            return Some((left, right));
        }
        line_start = next_start;
    }
    None
}

fn normalize_newlines(src: &str) -> String {
    if !contains_byte(src, b'\r') {
        return String::from(src);
    }
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'\r' {
            out.push('\n');
            if bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
            } else {
                i += 1;
            }
        } else {
            let start = i;
            i += 1;
            while let Some(&nb) = bytes.get(i) {
                if nb == b'\r' {
                    break;
                }
                i += 1;
            }
            if let Some(seg) = sub_str(src, start, i) {
                out.push_str(seg);
            }
        }
    }
    out
}

fn handle_semantic_diff(content: &str, args: Option<&[(String, JsonVal)]>) -> String {
    let indent = match extract_indent(args) {
        Ok(n) => n,
        Err(msg) => return plugin_error_json(msg),
    };

    let (left, right) = if let Some(right_arg) =
        args.and_then(|a| obj_get(a, "right")).and_then(JsonVal::as_str)
    {
        (content, right_arg)
    } else {
        let delimiter = match extract_delimiter(args) {
            Ok(d) => d,
            Err(msg) => return plugin_error_json(msg),
        };
        let Some(pair) = split_by_delimiter_line(content, delimiter) else {
            return plugin_error_prefix("semantic-diff missing args.right and delimiter line: ", delimiter);
        };
        pair
    };

    let (before, after) = match (JsonVal::parse(left), JsonVal::parse(right)) {
        (Ok(l_val), Ok(r_val)) => {
            let b = if indent == 0 {
                l_val.to_compact_json()
            } else {
                l_val.to_pretty_json(0, indent)
            };
            let a = if indent == 0 {
                r_val.to_compact_json()
            } else {
                r_val.to_pretty_json(0, indent)
            };
            (b, a)
        }
        _ => (normalize_newlines(left), normalize_newlines(right)),
    };

    let mut view = Vec::with_capacity(5);
    obj_insert(&mut view, String::from("after"), JsonVal::Str(after));
    obj_insert(
        &mut view,
        String::from("after_label"),
        JsonVal::Str(String::from("Right")),
    );
    obj_insert(&mut view, String::from("before"), JsonVal::Str(before));
    obj_insert(
        &mut view,
        String::from("before_label"),
        JsonVal::Str(String::from("Left")),
    );
    obj_insert(
        &mut view,
        String::from("kind"),
        JsonVal::Str(String::from("diff")),
    );

    let mut out = Vec::with_capacity(3);
    obj_insert(&mut out, String::from("kind"), JsonVal::Str(String::from("view")));
    obj_insert(
        &mut out,
        String::from("title"),
        JsonVal::Str(String::from("Semantic Diff")),
    );
    obj_insert(&mut out, String::from("view"), JsonVal::Object(view));
    JsonVal::Object(out).to_compact_json()
}

// ============================================================================
// 2. Token Inspector (`inspect-tokens`) & Inline Gutter (`inline-hints`)
// ============================================================================

#[derive(Clone, Copy)]
struct ByteSpan {
    start: usize,
    end: usize,
}

fn overlaps_any(spans: &[ByteSpan], pos: usize) -> bool {
    spans.iter().any(|s| pos >= s.start && pos < s.end)
}

fn overlaps_range(spans: &[ByteSpan], start: usize, end: usize) -> bool {
    spans.iter().any(|s| start < s.end && end > s.start)
}

struct DecodedJwt {
    header: JsonObj,
    payload: JsonObj,
}

fn is_b64url_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn try_parse_jwt_token(raw: &str) -> Option<DecodedJwt> {
    let mut parts = split_ascii(raw, b'.');
    let h_b64 = parts.next()?;
    let p_b64 = parts.next()?;
    let s_b64 = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if h_b64.len() < 4 || p_b64.len() < 2 {
        return None;
    }
    if !h_b64.bytes().all(is_b64url_byte)
        || !p_b64.bytes().all(is_b64url_byte)
        || !s_b64.bytes().all(is_b64url_byte)
    {
        return None;
    }

    let h_bytes = base64_decode_bytes(h_b64.as_bytes(), false).ok()?;
    let h_str = core::str::from_utf8(&h_bytes).ok()?;
    let JsonVal::Object(header) = JsonVal::parse(h_str).ok()? else {
        return None;
    };
    if !obj_has(&header, "alg") && !obj_has(&header, "typ") && !obj_has(&header, "enc") {
        return None;
    }
    if s_b64.is_empty() && obj_get(&header, "alg").and_then(JsonVal::as_str) != Some("none") {
        return None;
    }

    let p_bytes = base64_decode_bytes(p_b64.as_bytes(), false).ok()?;
    let p_str = core::str::from_utf8(&p_bytes).ok()?;
    let JsonVal::Object(payload) = JsonVal::parse(p_str).ok()? else {
        return None;
    };

    Some(DecodedJwt { header, payload })
}

fn scan_jwts(content: &str) -> Vec<(ByteSpan, DecodedJwt)> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if is_b64url_byte(b) {
            let start = i;
            i += 1;
            while let Some(&nb) = bytes.get(i) {
                if is_b64url_byte(nb) || nb == b'.' {
                    i += 1;
                } else {
                    break;
                }
            }
            let mut end = i;
            if let Some(candidate) = sub_str(content, start, end) {
                if let Some(jwt) = try_parse_jwt_token(candidate) {
                    out.push((ByteSpan { start, end }, jwt));
                } else if bytes.get(end.saturating_sub(1)) == Some(&b'.') && end > start + 1 {
                    end -= 1;
                    if let Some(trimmed_cand) = sub_str(content, start, end) {
                        if let Some(jwt) = try_parse_jwt_token(trimmed_cand) {
                            out.push((ByteSpan { start, end }, jwt));
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    out
}

fn parse_json_unix_sec(val: &JsonVal) -> Option<i64> {
    let JsonVal::RawNumber(raw) = val else {
        return None;
    };
    let sec = parse_i64_exact_int(raw)?;
    if (MIN_UTC_SEC..=MAX_UTC_SEC).contains(&sec) {
        Some(sec)
    } else {
        None
    }
}

fn indexed_prefix(base: &str, idx: usize) -> String {
    if idx == 0 {
        String::from(base)
    } else {
        let mut s = String::with_capacity(base.len() + 6);
        s.push_str(base);
        s.push('[');
        push_usize_dec(&mut s, idx);
        s.push(']');
        s
    }
}

fn push_kv(items: &mut Vec<JsonVal>, key: &str, value: &str) {
    if items.len() >= MAX_KV_ITEMS {
        return;
    }
    let entry = alloc::vec![
        (String::from("key"), JsonVal::Str(String::from(key))),
        (String::from("value"), JsonVal::Str(String::from(value))),
    ];
    items.push(JsonVal::Object(entry));
}

fn push_prefixed_kv(items: &mut Vec<JsonVal>, pfx: &str, field: &str, value: &str) {
    let mut k = String::with_capacity(pfx.len() + 1 + field.len());
    k.push_str(pfx);
    k.push('.');
    k.push_str(field);
    push_kv(items, &k, value);
}

fn emit_jwt_kv(jwt: &DecodedJwt, idx: usize, items: &mut Vec<JsonVal>) {
    let pfx = indexed_prefix("jwt", idx);
    for hdr_k in ["alg", "kid"] {
        if let Some(v) = obj_get(&jwt.header, hdr_k) {
            let s = v.scalar_or_compact();
            push_prefixed_kv(items, &pfx, hdr_k, &s);
        }
    }
    for pay_k in ["iss", "sub", "aud"] {
        if let Some(v) = obj_get(&jwt.payload, pay_k) {
            let s = v.scalar_or_compact();
            push_prefixed_kv(items, &pfx, pay_k, &s);
        }
    }
    let exp_sec = obj_get(&jwt.payload, "exp").and_then(parse_json_unix_sec);
    let iat_sec = obj_get(&jwt.payload, "iat").and_then(parse_json_unix_sec);
    let nbf_sec = obj_get(&jwt.payload, "nbf").and_then(parse_json_unix_sec);

    if let Some(sec) = exp_sec {
        let iso = format_utc_sec(sec);
        push_prefixed_kv(items, &pfx, "exp", &iso);
    }
    if let Some(sec) = iat_sec {
        let iso = format_utc_sec(sec);
        push_prefixed_kv(items, &pfx, "iat", &iso);
    }
    if let Some(sec) = nbf_sec {
        let iso = format_utc_sec(sec);
        push_prefixed_kv(items, &pfx, "nbf", &iso);
    }
    if let (Some(exp), Some(iat)) = (exp_sec, iat_sec) {
        if let Some(ttl) = exp.checked_sub(iat) {
            let mut ttl_s = String::with_capacity(16);
            push_i64_dec(&mut ttl_s, ttl);
            push_prefixed_kv(items, &pfx, "ttl_sec", &ttl_s);
        }
    }
}

struct ParsedUrl<'a> {
    scheme: Option<&'a str>,
    host: Option<&'a str>,
    path: Option<&'a str>,
    query_pairs: Vec<(String, String)>,
}

fn is_url_stop_byte(b: u8) -> bool {
    b <= 0x20 || matches!(b, b'"' | b'\'' | b'<' | b'>' | b'`' | 0x7f)
}

fn scan_http_urls<'a>(content: &'a str, skip: &[ByteSpan]) -> Vec<(ByteSpan, ParsedUrl<'a>)> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 8 <= bytes.len() {
        if overlaps_any(skip, i) {
            i += 1;
            continue;
        }
        let scheme_len = if bytes
            .get(i..i + 8)
            .is_some_and(|s| eq_ascii_nocase(s, b"https://"))
        {
            Some((8usize, "https"))
        } else if bytes
            .get(i..i + 7)
            .is_some_and(|s| eq_ascii_nocase(s, b"http://"))
        {
            Some((7usize, "http"))
        } else {
            None
        };

        if let Some((s_len, canon_scheme)) = scheme_len {
            let prev_ok = i == 0
                || bytes
                    .get(i - 1)
                    .is_some_and(|&p| !(p.is_ascii_alphanumeric() || p == b'+' || p == b'-' || p == b'.'));
            if prev_ok {
                let start = i;
                let mut end = i + s_len;
                let mut paren_depth = 0u32;
                let mut in_ipv6 = bytes.get(end) == Some(&b'[');
                while let Some(&b) = bytes.get(end) {
                    if is_url_stop_byte(b) {
                        break;
                    }
                    if in_ipv6 {
                        if b == b']' {
                            in_ipv6 = false;
                        }
                        end += 1;
                        continue;
                    }
                    if b == b'(' {
                        paren_depth += 1;
                    } else if b == b')' {
                        if paren_depth == 0 {
                            break;
                        }
                        paren_depth -= 1;
                    } else if matches!(b, b']' | b'}') {
                        break;
                    }
                    end += 1;
                }
                while end > start + s_len && bytes.get(end - 1).is_some_and(|&b| matches!(b, b',' | b';')) {
                    end -= 1;
                }
                if end > start + s_len
                    && bytes.get(end - 1) == Some(&b'.')
                    && bytes.get(end).is_some_and(u8::is_ascii_whitespace)
                {
                    end -= 1;
                }
                if let Some(raw_url) = sub_str(content, start, end) {
                    if let Some(parsed) = parse_full_http_url(raw_url, s_len, canon_scheme) {
                        out.push((ByteSpan { start, end }, parsed));
                        i = end;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out
}

fn parse_full_http_url<'a>(
    raw: &'a str,
    scheme_prefix_len: usize,
    canon_scheme: &'a str,
) -> Option<ParsedUrl<'a>> {
    let rest = sub_str_from(raw, scheme_prefix_len)?;
    let before_frag = match find_byte(rest, b'#') {
        Some(idx) => sub_str(rest, 0, idx)?,
        None => rest,
    };
    let (auth_and_path, query_opt) = match split_once_byte(before_frag, b'?') {
        Some((ap, q)) => (ap, Some(q)),
        None => (before_frag, None),
    };
    let (authority, path) = match find_byte(auth_and_path, b'/') {
        Some(idx) => (sub_str(auth_and_path, 0, idx)?, sub_str_from(auth_and_path, idx)?),
        None => (auth_and_path, "/"),
    };
    let host = match rfind_byte(authority, b'@') {
        Some(idx) => sub_str_from(authority, idx + 1)?,
        None => authority,
    };
    if host.is_empty() {
        return None;
    }
    let query_pairs = match query_opt {
        Some(q) if !q.is_empty() => parse_query_pairs(q),
        _ => Vec::new(),
    };
    Some(ParsedUrl {
        scheme: Some(canon_scheme),
        host: Some(host),
        path: Some(path),
        query_pairs,
    })
}

fn is_query_key_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'~' | b'%' | b'[' | b']')
}

fn try_parse_standalone_query_line(trimmed: &str) -> Option<ParsedUrl<'_>> {
    if trimmed.is_empty() || trimmed.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    let before_frag = match find_byte(trimmed, b'#') {
        Some(idx) => sub_str(trimmed, 0, idx)?,
        None => trimmed,
    };
    let bytes = before_frag.as_bytes();
    if bytes.first() == Some(&b'?') {
        let q = sub_str_from(before_frag, 1)?;
        if !contains_byte(q, b'=') {
            return None;
        }
        let pairs = parse_query_pairs(q);
        if pairs.is_empty() {
            return None;
        }
        return Some(ParsedUrl {
            scheme: None,
            host: None,
            path: None,
            query_pairs: pairs,
        });
    }
    if bytes.first() == Some(&b'/') {
        let (path, q) = split_once_byte(before_frag, b'?')?;
        if !contains_byte(q, b'=') {
            return None;
        }
        let pairs = parse_query_pairs(q);
        if pairs.is_empty() {
            return None;
        }
        return Some(ParsedUrl {
            scheme: None,
            host: None,
            path: Some(path),
            query_pairs: pairs,
        });
    }
    let has_amp = contains_byte(before_frag, b'&');
    let has_pct = contains_byte(before_frag, b'%');
    if (!has_amp && !has_pct) || !contains_byte(before_frag, b'=') {
        return None;
    }
    for seg in split_ascii(before_frag, b'&') {
        if seg.is_empty() {
            return None;
        }
        let (k, _v) = split_once_byte(seg, b'=')?;
        if k.is_empty() || !k.bytes().all(is_query_key_byte) {
            return None;
        }
    }
    let pairs = parse_query_pairs(before_frag);
    if pairs.is_empty() {
        return None;
    }
    Some(ParsedUrl {
        scheme: None,
        host: None,
        path: None,
        query_pairs: pairs,
    })
}

fn parse_query_pairs(query: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for seg in split_ascii(query, b'&') {
        if seg.is_empty() {
            continue;
        }
        let (raw_k, raw_v) = match split_once_byte(seg, b'=') {
            Some((k, v)) => (k, v),
            None => (seg, ""),
        };
        if raw_k.is_empty() {
            continue;
        }
        pairs.push((percent_decode_lenient(raw_k), percent_decode_lenient(raw_v)));
    }
    pairs
}

fn emit_url_kv(u: &ParsedUrl<'_>, idx: usize, items: &mut Vec<JsonVal>) {
    let url_pfx = indexed_prefix("url", idx);
    let query_pfx = indexed_prefix("query", idx);
    if let Some(scheme) = u.scheme {
        push_prefixed_kv(items, &url_pfx, "scheme", scheme);
    }
    if let Some(host) = u.host {
        push_prefixed_kv(items, &url_pfx, "host", host);
    }
    if let Some(path) = u.path {
        push_prefixed_kv(items, &url_pfx, "path", path);
    }
    for (k, v) in &u.query_pairs {
        push_prefixed_kv(items, &query_pfx, k, v);
    }
}

struct EpochMatch<'a> {
    start: usize,
    raw: &'a str,
    iso_utc: String,
}

fn is_epoch_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn scan_epochs<'a>(content: &'a str, skip: &[ByteSpan]) -> Vec<EpochMatch<'a>> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if overlaps_any(skip, i) {
            i += 1;
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            let end = i;
            if overlaps_range(skip, start, end) {
                continue;
            }
            let len = end - start;
            if len != 10 && len != 13 {
                continue;
            }
            let left_ok = if start == 0 {
                true
            } else {
                bytes.get(start - 1).is_some_and(|&prev| {
                    !(is_epoch_word_char(prev)
                        || prev == b'-'
                        || (prev == b'.'
                            && start >= 2
                            && bytes.get(start - 2).is_some_and(u8::is_ascii_digit)))
                })
            };
            let right_ok = match bytes.get(end) {
                None => true,
                Some(&next) => {
                    !(is_epoch_word_char(next)
                        || (matches!(next, b'.' | b'/')
                            && bytes.get(end + 1).is_some_and(u8::is_ascii_digit)))
                }
            };
            if !left_ok || !right_ok {
                continue;
            }
            let Some(raw) = sub_str(content, start, end) else {
                continue;
            };
            let Some(val) = parse_u64_ascii(raw.as_bytes()) else {
                continue;
            };
            if len == 10 && (1_000_000_000..=9_999_999_999).contains(&val) {
                out.push(EpochMatch {
                    start,
                    raw,
                    iso_utc: format_utc_sec(val as i64),
                });
            } else if len == 13 && (1_000_000_000_000..=9_999_999_999_999).contains(&val) {
                out.push(EpochMatch {
                    start,
                    raw,
                    iso_utc: format_utc_ms(val as i64),
                });
            }
        } else {
            i += 1;
        }
    }
    out
}

struct ParsedCidr {
    mask: u32,
    network: u32,
    broadcast: u32,
    first_host: u32,
    last_host: u32,
    usable_hosts: u64,
}

fn parse_u8_strict(bytes: &[u8]) -> Option<u8> {
    if bytes.is_empty() || bytes.len() > 3 {
        return None;
    }
    if bytes.len() > 1 && bytes.first() == Some(&b'0') {
        return None;
    }
    let v = parse_u32_ascii(bytes)?;
    u8::try_from(v).ok()
}

fn try_parse_cidr_at(bytes: &[u8], start: usize) -> Option<(usize, ParsedCidr)> {
    let mut pos = start;
    let mut octets = [0u8; 4];
    for (idx, octet) in octets.iter_mut().enumerate() {
        let d_start = pos;
        while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        *octet = parse_u8_strict(bytes.get(d_start..pos)?)?;
        let expected_sep = if idx < 3 { b'.' } else { b'/' };
        if bytes.get(pos).copied() != Some(expected_sep) {
            return None;
        }
        pos += 1;
    }
    let p_start = pos;
    while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
        pos += 1;
    }
    let p_slice = bytes.get(p_start..pos)?;
    if p_slice.is_empty() || p_slice.len() > 2 || (p_slice.len() > 1 && p_slice.first() == Some(&b'0')) {
        return None;
    }
    let prefix = parse_u32_ascii(p_slice)?;
    if prefix > 32 {
        return None;
    }
    if let Some(&next) = bytes.get(pos) {
        if next.is_ascii_alphanumeric() || matches!(next, b'_' | b'.' | b'/') {
            return None;
        }
    }

    let ip = ((octets[0] as u32) << 24)
        | ((octets[1] as u32) << 16)
        | ((octets[2] as u32) << 8)
        | (octets[3] as u32);
    let mask = if prefix == 0 { 0u32 } else { !0u32 << (32 - prefix) };
    let network = ip & mask;
    let broadcast = network | !mask;
    let (first_host, last_host, usable_hosts) = match prefix {
        32 => (network, network, 1u64),
        31 => (network, broadcast, 2u64),
        p => (network + 1, broadcast - 1, (1u64 << (32 - p)) - 2),
    };
    Some((
        pos,
        ParsedCidr {
            mask,
            network,
            broadcast,
            first_host,
            last_host,
            usable_hosts,
        },
    ))
}

fn scan_cidrs(content: &str, skip: &[ByteSpan]) -> Vec<(ByteSpan, ParsedCidr)> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if overlaps_any(skip, i) {
            i += 1;
            continue;
        }
        if b.is_ascii_digit() {
            let left_ok = i == 0
                || bytes.get(i - 1).is_some_and(|&prev| {
                    !(prev.is_ascii_alphanumeric() || matches!(prev, b'_' | b'.' | b'/'))
                });
            if left_ok {
                if let Some((end, cidr)) = try_parse_cidr_at(bytes, i) {
                    if !overlaps_range(skip, i, end) {
                        out.push((ByteSpan { start: i, end }, cidr));
                        i = end;
                        continue;
                    }
                }
            }
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn format_ipv4(ip: u32) -> String {
    let mut s = String::with_capacity(15);
    push_ipv4(&mut s, ip);
    s
}

fn push_ipv4(out: &mut String, ip: u32) {
    push_u64_dec(out, ((ip >> 24) & 0xff) as u64);
    out.push('.');
    push_u64_dec(out, ((ip >> 16) & 0xff) as u64);
    out.push('.');
    push_u64_dec(out, ((ip >> 8) & 0xff) as u64);
    out.push('.');
    push_u64_dec(out, (ip & 0xff) as u64);
}

fn format_cidr_host_range(cidr: &ParsedCidr) -> String {
    let mut s = String::with_capacity(34);
    push_ipv4(&mut s, cidr.first_host);
    s.push_str(" - ");
    push_ipv4(&mut s, cidr.last_host);
    s
}

fn emit_cidr_kv(cidr: &ParsedCidr, idx: usize, items: &mut Vec<JsonVal>) {
    let pfx = indexed_prefix("cidr", idx);
    let netmask = format_ipv4(cidr.mask);
    let network = format_ipv4(cidr.network);
    let broadcast = format_ipv4(cidr.broadcast);
    let host_range = format_cidr_host_range(cidr);
    let mut usable_s = String::with_capacity(12);
    push_u64_dec(&mut usable_s, cidr.usable_hosts);

    push_prefixed_kv(items, &pfx, "netmask", &netmask);
    push_prefixed_kv(items, &pfx, "network", &network);
    push_prefixed_kv(items, &pfx, "broadcast", &broadcast);
    push_prefixed_kv(items, &pfx, "host_range", &host_range);
    push_prefixed_kv(items, &pfx, "usable_hosts", &usable_s);
}

#[derive(Clone, Copy)]
enum CronItem {
    Any,
    Single(u8),
    Range(u8, u8),
    StepAny(u8),
    StepRange(u8, u8, u8),
}

fn parse_cron_field(raw: &str, min: u8, max: u8) -> Option<Vec<CronItem>> {
    if raw.is_empty() {
        return None;
    }
    let mut items = Vec::new();
    for part in split_ascii(raw, b',') {
        if part.is_empty() {
            return None;
        }
        let item = if let Some((base, step_s)) = split_once_byte(part, b'/') {
            if step_s.is_empty() || contains_byte(step_s, b'/') {
                return None;
            }
            let step_u32 = parse_u32_ascii(step_s.as_bytes())?;
            if step_u32 == 0 || step_u32 > (max as u32) {
                return None;
            }
            let step = step_u32 as u8;
            if base == "*" {
                CronItem::StepAny(step)
            } else if let Some((a_s, b_s)) = split_once_byte(base, b'-') {
                if a_s.is_empty() || b_s.is_empty() || contains_byte(b_s, b'-') {
                    return None;
                }
                let a = u8::try_from(parse_u32_ascii(a_s.as_bytes())?).ok()?;
                let b = u8::try_from(parse_u32_ascii(b_s.as_bytes())?).ok()?;
                if a < min || b > max || a > b {
                    return None;
                }
                CronItem::StepRange(a, b, step)
            } else {
                return None;
            }
        } else if part == "*" {
            CronItem::Any
        } else if let Some((a_s, b_s)) = split_once_byte(part, b'-') {
            if a_s.is_empty() || b_s.is_empty() || contains_byte(b_s, b'-') {
                return None;
            }
            let a = u8::try_from(parse_u32_ascii(a_s.as_bytes())?).ok()?;
            let b = u8::try_from(parse_u32_ascii(b_s.as_bytes())?).ok()?;
            if a < min || b > max || a > b {
                return None;
            }
            CronItem::Range(a, b)
        } else {
            let v = u8::try_from(parse_u32_ascii(part.as_bytes())?).ok()?;
            if v < min || v > max {
                return None;
            }
            CronItem::Single(v)
        };
        items.push(item);
    }
    Some(items)
}

#[derive(Clone, Copy)]
enum CronFieldKind {
    Plain,
    Month,
    Dow,
}

fn push_cron_val(out: &mut String, v: u8, kind: CronFieldKind) {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const DOWS: [&str; 8] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    match kind {
        CronFieldKind::Plain => push_u64_dec(out, v as u64),
        CronFieldKind::Month => {
            if let Some(&name) = v.checked_sub(1).and_then(|idx| MONTHS.get(idx as usize)) {
                out.push_str(name);
            } else {
                push_u64_dec(out, v as u64);
            }
        }
        CronFieldKind::Dow => {
            if let Some(&name) = DOWS.get(v as usize) {
                out.push_str(name);
            } else {
                push_u64_dec(out, v as u64);
            }
        }
    }
}

fn is_cron_any(items: &[CronItem]) -> bool {
    items.len() == 1 && matches!(items.first(), Some(CronItem::Any))
}

fn describe_cron_items(out: &mut String, items: &[CronItem], unit: &str, kind: CronFieldKind) {
    for (idx, &it) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        match it {
            CronItem::Any => {
                out.push_str("every ");
                out.push_str(unit);
            }
            CronItem::Single(v) => push_cron_val(out, v, kind),
            CronItem::Range(a, b) => {
                push_cron_val(out, a, kind);
                out.push('-');
                push_cron_val(out, b, kind);
            }
            CronItem::StepAny(s) => {
                out.push_str("every ");
                push_u64_dec(out, s as u64);
                out.push(' ');
                out.push_str(unit);
                if s != 1 {
                    out.push('s');
                }
            }
            CronItem::StepRange(a, b, s) => {
                out.push_str("every ");
                push_u64_dec(out, s as u64);
                out.push(' ');
                out.push_str(unit);
                if s != 1 {
                    out.push('s');
                }
                out.push_str(" in ");
                push_cron_val(out, a, kind);
                out.push('-');
                push_cron_val(out, b, kind);
            }
        }
    }
}

fn parse_cron_line(line: &str) -> Option<(String, String)> {
    let mut trimmed = trim_ascii_str(line);
    let tb = trimmed.as_bytes();
    if tb.len() >= 2
        && ((tb.first() == Some(&b'"') && tb.last() == Some(&b'"'))
            || (tb.first() == Some(&b'\'') && tb.last() == Some(&b'\'')))
    {
        if let Some(inner) = sub_str(trimmed, 1, tb.len() - 1) {
            trimmed = trim_ascii_str(inner);
        }
    }
    let mut iter = split_ws(trimmed);
    let f_min = iter.next()?;
    let f_hour = iter.next()?;
    let f_dom = iter.next()?;
    let f_mon = iter.next()?;
    let f_dow = iter.next()?;
    if iter.next().is_some() {
        return None;
    }

    let min_items = parse_cron_field(f_min, 0, 59)?;
    let hour_items = parse_cron_field(f_hour, 0, 23)?;
    let dom_items = parse_cron_field(f_dom, 1, 31)?;
    let mon_items = parse_cron_field(f_mon, 1, 12)?;
    let dow_items = parse_cron_field(f_dow, 0, 7)?;

    let mut norm = String::with_capacity(trimmed.len());
    norm.push_str(f_min);
    norm.push(' ');
    norm.push_str(f_hour);
    norm.push(' ');
    norm.push_str(f_dom);
    norm.push(' ');
    norm.push_str(f_mon);
    norm.push(' ');
    norm.push_str(f_dow);

    let mut desc = String::with_capacity(64);
    let mut simple_daily_at = false;
    if is_cron_any(&min_items) && is_cron_any(&hour_items) {
        desc.push_str("every minute");
    } else if let (1, 1, Some(&CronItem::Single(m)), Some(&CronItem::Single(h))) = (
        min_items.len(),
        hour_items.len(),
        min_items.first(),
        hour_items.first(),
    ) {
        desc.push_str("at ");
        push_pad2(&mut desc, h as u32);
        desc.push(':');
        push_pad2(&mut desc, m as u32);
        simple_daily_at = true;
    } else if is_cron_any(&hour_items) {
        if let (1, Some(&CronItem::Single(m))) = (min_items.len(), min_items.first()) {
            desc.push_str("at minute ");
            push_u64_dec(&mut desc, m as u64);
            desc.push_str(" of every hour");
        } else {
            describe_cron_items(&mut desc, &min_items, "minute", CronFieldKind::Plain);
        }
    } else {
        if !matches!(
            min_items.first(),
            Some(CronItem::Any | CronItem::StepAny(_) | CronItem::StepRange(..))
        ) {
            desc.push_str("minute ");
        }
        describe_cron_items(&mut desc, &min_items, "minute", CronFieldKind::Plain);
        desc.push_str(", ");
        if !matches!(
            hour_items.first(),
            Some(CronItem::Any | CronItem::StepAny(_) | CronItem::StepRange(..))
        ) {
            desc.push_str("hour ");
        }
        describe_cron_items(&mut desc, &hour_items, "hour", CronFieldKind::Plain);
    }

    if is_cron_any(&dom_items) && is_cron_any(&mon_items) && is_cron_any(&dow_items) {
        if simple_daily_at {
            desc.push_str(" every day");
        }
    } else {
        if !is_cron_any(&dom_items) {
            desc.push_str(", day-of-month ");
            describe_cron_items(&mut desc, &dom_items, "day", CronFieldKind::Plain);
        }
        if !is_cron_any(&mon_items) {
            desc.push_str(", in ");
            describe_cron_items(&mut desc, &mon_items, "month", CronFieldKind::Month);
        }
        if !is_cron_any(&dow_items) {
            desc.push_str(", on ");
            describe_cron_items(&mut desc, &dow_items, "day-of-week", CronFieldKind::Dow);
        }
    }

    Some((norm, desc))
}

fn handle_inspect_tokens(content: &str) -> String {
    let mut items: Vec<JsonVal> = Vec::new();
    let mut skip_spans: Vec<ByteSpan> = Vec::new();

    let jwts = scan_jwts(content);
    for (idx, (span, jwt)) in jwts.into_iter().enumerate() {
        emit_jwt_kv(&jwt, idx, &mut items);
        skip_spans.push(span);
    }

    let epochs = scan_epochs(content, &skip_spans);
    let mut seen_epochs: Vec<&str> = Vec::new();
    for ep in &epochs {
        if !seen_epochs.contains(&ep.raw) {
            seen_epochs.push(ep.raw);
            push_prefixed_kv(&mut items, "epoch", ep.raw, &ep.iso_utc);
        }
    }

    let urls = scan_http_urls(content, &skip_spans);
    let mut url_count = 0usize;
    let mut url_and_jwt_spans = skip_spans;
    for (span, parsed_url) in urls {
        emit_url_kv(&parsed_url, url_count, &mut items);
        url_count += 1;
        url_and_jwt_spans.push(span);
    }

    let mut cron_list: Vec<(String, String)> = Vec::new();
    let mut byte_cursor = 0usize;
    for raw_line in split_ascii(content, b'\n') {
        let line_len = raw_line.len();
        let line_start = byte_cursor;
        let line_end = line_start + line_len;
        byte_cursor = line_end + 1;

        let clean_line = strip_trailing_cr(raw_line);
        let trimmed = trim_ascii_str(clean_line);
        if trimmed.is_empty() {
            continue;
        }
        if !overlaps_range(&url_and_jwt_spans, line_start, line_end) {
            if let Some(q_url) = try_parse_standalone_query_line(trimmed) {
                emit_url_kv(&q_url, url_count, &mut items);
                url_count += 1;
                continue;
            }
            if let Some(cron_pair) = parse_cron_line(trimmed) {
                cron_list.push(cron_pair);
            }
        }
    }

    let cidrs = scan_cidrs(content, &url_and_jwt_spans);
    for (idx, (_span, cidr)) in cidrs.iter().enumerate() {
        emit_cidr_kv(cidr, idx, &mut items);
    }

    for (idx, (expr, desc)) in cron_list.iter().enumerate() {
        let pfx = indexed_prefix("cron", idx);
        push_prefixed_kv(&mut items, &pfx, "expr", expr);
        push_prefixed_kv(&mut items, &pfx, "schedule", desc);
    }

    let view = alloc::vec![
        (String::from("items"), JsonVal::Array(items)),
        (String::from("kind"), JsonVal::Str(String::from("kv"))),
    ];

    let out = alloc::vec![
        (String::from("kind"), JsonVal::Str(String::from("view"))),
        (
            String::from("title"),
            JsonVal::Str(String::from("Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)")),
        ),
        (String::from("view"), JsonVal::Object(view)),
    ];
    JsonVal::Object(out).to_compact_json()
}

fn build_jwt_gutter(jwt: &DecodedJwt) -> (String, String) {
    let mut text = String::from("jwt:");
    if let Some(alg) = obj_get(&jwt.header, "alg").and_then(JsonVal::as_str) {
        text.push(' ');
        text.push_str(alg);
    }
    if let Some(sub) = obj_get(&jwt.payload, "sub").and_then(JsonVal::as_str) {
        text.push_str(" sub=");
        text.push_str(sub);
    }
    let exp_iso = obj_get(&jwt.payload, "exp")
        .and_then(parse_json_unix_sec)
        .map(format_utc_sec);
    if let Some(ref iso) = exp_iso {
        text.push_str(" exp=");
        text.push_str(iso);
    }
    let copy = match exp_iso {
        Some(iso) => iso,
        None => JsonVal::Object(jwt.payload.clone()).to_compact_json(),
    };
    (text, copy)
}

fn handle_inline_hints(content: &str) -> String {
    let mut annotations = Vec::new();
    for (idx, raw_line) in split_ascii(content, b'\n').take(MAX_GUTTER_LINES).enumerate() {
        let line_no = (idx + 1) as u32;
        let line = strip_trailing_cr(raw_line);
        let trimmed = trim_ascii_str(line);
        if trimmed.is_empty() {
            continue;
        }

        if let Some((_expr, desc)) = parse_cron_line(trimmed) {
            let mut text = String::with_capacity(6 + desc.len());
            text.push_str("cron: ");
            text.push_str(&desc);
            annotations.push(make_gutter_obj(line_no, text, desc));
            continue;
        }

        let jwts = scan_jwts(line);
        let mut jwt_spans = Vec::with_capacity(jwts.len());
        for (s, _) in &jwts {
            jwt_spans.push(*s);
        }
        let urls = scan_http_urls(line, &jwt_spans);
        let mut cidr_skip = Vec::with_capacity(jwt_spans.len() + urls.len());
        for &s in &jwt_spans {
            cidr_skip.push(s);
        }
        for (s, _) in urls {
            cidr_skip.push(s);
        }

        let epochs = scan_epochs(line, &jwt_spans);
        let cidrs = scan_cidrs(line, &cidr_skip);

        let mut best: Option<(usize, String, String)> = None;
        if let Some((span, jwt)) = jwts.first() {
            let (t, c) = build_jwt_gutter(jwt);
            best = Some((span.start, t, c));
        }
        if let Some(ep) = epochs.first() {
            if best.as_ref().is_none_or(|(b_pos, _, _)| ep.start < *b_pos) {
                let mut t = String::with_capacity(5 + ep.iso_utc.len());
                t.push_str("utc: ");
                t.push_str(&ep.iso_utc);
                best = Some((ep.start, t, ep.iso_utc.clone()));
            }
        }
        if let Some((span, cidr)) = cidrs.first() {
            if best.as_ref().is_none_or(|(b_pos, _, _)| span.start < *b_pos) {
                let range = format_cidr_host_range(cidr);
                let mut t = String::with_capacity(24 + range.len());
                t.push_str("cidr: ");
                t.push_str(&range);
                t.push_str(" (");
                push_u64_dec(&mut t, cidr.usable_hosts);
                if cidr.usable_hosts == 1 {
                    t.push_str(" host)");
                } else {
                    t.push_str(" hosts)");
                }
                best = Some((span.start, t, range));
            }
        }

        if let Some((_pos, text, copy)) = best {
            annotations.push(make_gutter_obj(line_no, text, copy));
        }
    }

    let out = alloc::vec![
        (String::from("annotations"), JsonVal::Array(annotations)),
        (String::from("kind"), JsonVal::Str(String::from("gutter"))),
    ];
    JsonVal::Object(out).to_compact_json()
}

fn make_gutter_obj(line: u32, text: String, copy: String) -> JsonVal {
    let mut line_s = String::with_capacity(10);
    push_u64_dec(&mut line_s, line as u64);
    let ann = alloc::vec![
        (String::from("copy"), JsonVal::Str(copy)),
        (String::from("line"), JsonVal::RawNumber(line_s)),
        (String::from("text"), JsonVal::Str(text)),
    ];
    JsonVal::Object(ann)
}

// ============================================================================
// 3. Civil UTC Date-Time (Proleptic Gregorian, Howard Hinnant algorithm)
// ============================================================================

fn civil_from_days(days_since_unix_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d)
}

fn write_utc_sec_prefix(out: &mut String, unix_sec: i64) {
    let days = unix_sec.div_euclid(86_400);
    let sod = unix_sec.rem_euclid(86_400) as u32;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;
    let (year, month, day) = civil_from_days(days);

    if year < 0 {
        out.push('-');
        push_pad4(out, (-year) as u32);
    } else if year > 9_999 {
        push_u64_dec(out, year as u64);
    } else {
        push_pad4(out, year as u32);
    }
    out.push('-');
    push_pad2(out, month);
    out.push('-');
    push_pad2(out, day);
    out.push('T');
    push_pad2(out, hour);
    out.push(':');
    push_pad2(out, min);
    out.push(':');
    push_pad2(out, sec);
}

fn format_utc_sec(unix_sec: i64) -> String {
    let mut s = String::with_capacity(20);
    write_utc_sec_prefix(&mut s, unix_sec);
    s.push('Z');
    s
}

fn format_utc_ms(unix_ms: i64) -> String {
    let sec = unix_ms.div_euclid(1_000);
    let ms = unix_ms.rem_euclid(1_000) as u32;
    let mut s = String::with_capacity(24);
    write_utc_sec_prefix(&mut s, sec);
    if ms != 0 {
        s.push('.');
        push_pad3(&mut s, ms);
    }
    s.push('Z');
    s
}

// ============================================================================
// 4. Base64 & URL Percent-Encoding Codecs + Non-Empty Zero-Byte Fuse
// ============================================================================

fn emit_replace_content_with_fuse(original: &str, transformed: String) -> String {
    if !original.is_empty() && transformed.is_empty() {
        return plugin_error_json("zero-byte output refused for non-empty input (zero-byte fuse)");
    }
    // Omit `lang` (`Option::None`) so both `mynote-core` and `web/src/plugins/sandbox.ts` validate cleanly.
    let out = alloc::vec![
        (String::from("content"), JsonVal::Str(transformed)),
        (
            String::from("kind"),
            JsonVal::Str(String::from("replace_content")),
        ),
    ];
    JsonVal::Object(out).to_compact_json()
}

fn base64_encode_str(input: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return String::new();
    }
    let out_len = bytes.len().div_ceil(3) * 4;
    let mut out = String::with_capacity(out_len);
    let mut chunks = bytes.chunks_exact(3);
    for chunk in &mut chunks {
        if let [b0, b1, b2] = *chunk {
            let x0 = (b0 >> 2) & 0x3f;
            let x1 = (((b0 & 0x03) << 4) | (b1 >> 4)) & 0x3f;
            let x2 = (((b1 & 0x0f) << 2) | (b2 >> 6)) & 0x3f;
            let x3 = b2 & 0x3f;
            out.push(TABLE[x0 as usize] as char);
            out.push(TABLE[x1 as usize] as char);
            out.push(TABLE[x2 as usize] as char);
            out.push(TABLE[x3 as usize] as char);
        }
    }
    match chunks.remainder() {
        [b0] => {
            let x0 = (b0 >> 2) & 0x3f;
            let x1 = ((b0 & 0x03) << 4) & 0x3f;
            out.push(TABLE[x0 as usize] as char);
            out.push(TABLE[x1 as usize] as char);
            out.push('=');
            out.push('=');
        }
        [b0, b1] => {
            let x0 = (b0 >> 2) & 0x3f;
            let x1 = (((b0 & 0x03) << 4) | (b1 >> 4)) & 0x3f;
            let x2 = ((b1 & 0x0f) << 2) & 0x3f;
            out.push(TABLE[x0 as usize] as char);
            out.push(TABLE[x1 as usize] as char);
            out.push(TABLE[x2 as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

fn decode_b64_sextet(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

fn base64_decode_bytes(raw: &[u8], allow_ws: bool) -> Result<Vec<u8>, &'static str> {
    let mut sextets = Vec::with_capacity(raw.len());
    let mut pad_count = 0usize;
    for &b in raw {
        if allow_ws && matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
            continue;
        }
        if b == b'=' {
            pad_count += 1;
            if pad_count > 2 {
                return Err("invalid base64 padding");
            }
            continue;
        }
        if pad_count > 0 {
            return Err("invalid base64 character after '=' padding");
        }
        let Some(v) = decode_b64_sextet(b) else {
            return Err("invalid base64 character");
        };
        sextets.push(v);
    }

    if sextets.is_empty() {
        if pad_count > 0 {
            return Err("invalid base64 padding without data");
        }
        return Ok(Vec::new());
    }

    let rem = sextets.len() % 4;
    if rem == 1 {
        return Err("invalid base64 length");
    }
    if pad_count > 0 && (rem + pad_count) != 4 {
        return Err("invalid base64 padding length");
    }

    let mut out = Vec::with_capacity((sextets.len() * 3) / 4);
    let mut chunks = sextets.chunks_exact(4);
    for q in &mut chunks {
        if let [s0, s1, s2, s3] = *q {
            out.push((s0 << 2) | (s1 >> 4));
            out.push((s1 << 4) | (s2 >> 2));
            out.push((s2 << 6) | s3);
        }
    }
    match chunks.remainder() {
        [s0, s1] => {
            out.push((s0 << 2) | (s1 >> 4));
        }
        [s0, s1, s2] => {
            out.push((s0 << 2) | (s1 >> 4));
            out.push((s1 << 4) | (s2 >> 2));
        }
        _ => {}
    }
    Ok(out)
}

fn base64_decode_utf8(input: &str) -> Result<String, &'static str> {
    let bytes = base64_decode_bytes(input.as_bytes(), true)?;
    String::from_utf8(bytes).map_err(|_| "base64-decode output is not valid UTF-8")
}

fn is_rfc3986_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~')
}

fn url_encode_str(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if is_rfc3986_unreserved(b) {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[((b >> 4) & 0x0f) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn decode_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn url_decode_utf8(input: &str) -> Result<String, &'static str> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let Some(&hi_b) = bytes.get(i + 1) else {
                return Err("truncated percent-escape in url-decode");
            };
            let Some(&lo_b) = bytes.get(i + 2) else {
                return Err("truncated percent-escape in url-decode");
            };
            let Some(hi) = decode_hex_nibble(hi_b) else {
                return Err("invalid hex digit in percent-escape");
            };
            let Some(lo) = decode_hex_nibble(lo_b) else {
                return Err("invalid hex digit in percent-escape");
            };
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "url-decode output is not valid UTF-8")
}

fn percent_decode_lenient(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut raw_out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            if let (Some(&hi_b), Some(&lo_b)) = (bytes.get(i + 1), bytes.get(i + 2)) {
                if let (Some(hi), Some(lo)) = (decode_hex_nibble(hi_b), decode_hex_nibble(lo_b)) {
                    raw_out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
        }
        raw_out.push(b);
        i += 1;
    }
    utf8_lossy_to_string(&raw_out)
}

fn utf8_lossy_to_string(mut slice: &[u8]) -> String {
    let mut out = String::with_capacity(slice.len());
    while !slice.is_empty() {
        match core::str::from_utf8(slice) {
            Ok(valid) => {
                out.push_str(valid);
                break;
            }
            Err(err) => {
                let valid_len = err.valid_up_to();
                if let Some(prefix_bytes) = slice.get(..valid_len) {
                    if let Ok(valid_prefix) = core::str::from_utf8(prefix_bytes) {
                        out.push_str(valid_prefix);
                    }
                }
                out.push('\u{FFFD}');
                let skip = err.error_len().unwrap_or(slice.len().saturating_sub(valid_len));
                slice = slice.get(valid_len.saturating_add(skip)..).unwrap_or(&[]);
            }
        }
    }
    out
}

// ============================================================================
// 5. Compact Numeric / ASCII Formatting & Strict RFC 8259 JSON Codec
// ============================================================================

fn eq_ascii_nocase(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

fn parse_u32_ascii(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut acc = 0u32;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add((b - b'0') as u32)?;
    }
    Some(acc)
}

fn parse_u64_ascii(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    let mut acc = 0u64;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add((b - b'0') as u64)?;
    }
    Some(acc)
}

fn parse_i64_exact_int(raw: &str) -> Option<i64> {
    let rb = raw.as_bytes();
    let s_bytes = if rb.len() >= 2 && rb.get(rb.len() - 2..) == Some(b".0") {
        rb.get(..rb.len() - 2)?
    } else {
        rb
    };
    if s_bytes.is_empty() {
        return None;
    }
    let (neg, digits) = if s_bytes.first() == Some(&b'-') {
        (true, s_bytes.get(1..)?)
    } else {
        (false, s_bytes)
    };
    let mag = parse_u64_ascii(digits)?;
    if neg {
        if mag == (i64::MAX as u64) + 1 {
            Some(i64::MIN)
        } else if mag <= (i64::MAX as u64) {
            Some(-(mag as i64))
        } else {
            None
        }
    } else {
        i64::try_from(mag).ok()
    }
}

fn push_usize_dec(out: &mut String, n: usize) {
    push_u64_dec(out, n as u64);
}

fn push_u64_dec(out: &mut String, mut n: u64) {
    if n == 0 {
        out.push('0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut len = 0usize;
    while n > 0 {
        if let Some(slot) = buf.get_mut(len) {
            *slot = b'0' + (n % 10) as u8;
            len += 1;
        }
        n /= 10;
    }
    while len > 0 {
        len -= 1;
        if let Some(&d) = buf.get(len) {
            out.push(d as char);
        }
    }
}

fn push_i64_dec(out: &mut String, n: i64) {
    if n < 0 {
        out.push('-');
        push_u64_dec(out, n.unsigned_abs());
    } else {
        push_u64_dec(out, n as u64);
    }
}

fn push_pad2(out: &mut String, v: u32) {
    out.push((b'0' + ((v / 10) % 10) as u8) as char);
    out.push((b'0' + (v % 10) as u8) as char);
}

fn push_pad3(out: &mut String, v: u32) {
    out.push((b'0' + ((v / 100) % 10) as u8) as char);
    out.push((b'0' + ((v / 10) % 10) as u8) as char);
    out.push((b'0' + (v % 10) as u8) as char);
}

fn push_pad4(out: &mut String, v: u32) {
    out.push((b'0' + ((v / 1_000) % 10) as u8) as char);
    out.push((b'0' + ((v / 100) % 10) as u8) as char);
    out.push((b'0' + ((v / 10) % 10) as u8) as char);
    out.push((b'0' + (v % 10) as u8) as char);
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum JsonVal {
    Null,
    Bool(bool),
    RawNumber(String),
    Str(String),
    Array(Vec<JsonVal>),
    Object(JsonObj),
}

impl JsonVal {
    fn as_str(&self) -> Option<&str> {
        match self {
            JsonVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn scalar_or_compact(&self) -> String {
        match self {
            JsonVal::Null => String::from("null"),
            JsonVal::Bool(true) => String::from("true"),
            JsonVal::Bool(false) => String::from("false"),
            JsonVal::RawNumber(n) => n.clone(),
            JsonVal::Str(s) => s.clone(),
            other => other.to_compact_json(),
        }
    }

    fn parse(src: &str) -> Result<Self, &'static str> {
        let mut p = JsonParser {
            bytes: src.as_bytes(),
            pos: 0,
            depth: 0,
        };
        let val = p.parse_value()?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            return Err("trailing characters");
        }
        Ok(val)
    }

    fn to_compact_json(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }

    fn to_pretty_json(&self, indent: usize, step: usize) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, indent, step);
        out
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            JsonVal::Null => out.push_str("null"),
            JsonVal::Bool(true) => out.push_str("true"),
            JsonVal::Bool(false) => out.push_str("false"),
            JsonVal::RawNumber(n) => out.push_str(n),
            JsonVal::Str(s) => write_escaped_str(out, s),
            JsonVal::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_compact(out);
                }
                out.push(']');
            }
            JsonVal::Object(map) => {
                out.push('{');
                for (i, (k, v)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_escaped_str(out, k);
                    out.push(':');
                    v.write_compact(out);
                }
                out.push('}');
            }
        }
    }

    fn write_pretty(&self, out: &mut String, indent: usize, step: usize) {
        match self {
            JsonVal::Array(items) if !items.is_empty() => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    for _ in 0..(indent + step) {
                        out.push(' ');
                    }
                    item.write_pretty(out, indent + step, step);
                    if i + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                for _ in 0..indent {
                    out.push(' ');
                }
                out.push(']');
            }
            JsonVal::Object(map) if !map.is_empty() => {
                out.push_str("{\n");
                for (i, (k, v)) in map.iter().enumerate() {
                    for _ in 0..(indent + step) {
                        out.push(' ');
                    }
                    write_escaped_str(out, k);
                    out.push_str(": ");
                    v.write_pretty(out, indent + step, step);
                    if i + 1 < map.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                for _ in 0..indent {
                    out.push(' ');
                }
                out.push('}');
            }
            _ => self.write_compact(out),
        }
    }
}

fn push_hex4(out: &mut String, code: u32) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(HEX[((code >> 12) & 0xf) as usize] as char);
    out.push(HEX[((code >> 8) & 0xf) as usize] as char);
    out.push(HEX[((code >> 4) & 0xf) as usize] as char);
    out.push(HEX[(code & 0xf) as usize] as char);
}

fn write_escaped_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str("\\u");
                push_hex4(out, c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self) -> Result<JsonVal, &'static str> {
        if self.depth > 64 {
            return Err("nesting depth exceeded");
        }
        self.skip_ws();
        let Some(b) = self.bytes.get(self.pos).copied() else {
            return Err("unexpected EOF");
        };
        match b {
            b'n' => {
                if self.bytes.get(self.pos..self.pos + 4) == Some(b"null") {
                    self.pos += 4;
                    Ok(JsonVal::Null)
                } else {
                    Err("invalid literal")
                }
            }
            b't' => {
                if self.bytes.get(self.pos..self.pos + 4) == Some(b"true") {
                    self.pos += 4;
                    Ok(JsonVal::Bool(true))
                } else {
                    Err("invalid literal")
                }
            }
            b'f' => {
                if self.bytes.get(self.pos..self.pos + 5) == Some(b"false") {
                    self.pos += 5;
                    Ok(JsonVal::Bool(false))
                } else {
                    Err("invalid literal")
                }
            }
            b'"' => Ok(JsonVal::Str(self.parse_string()?)),
            b'[' => {
                self.pos += 1;
                self.depth += 1;
                let mut arr = Vec::new();
                self.skip_ws();
                if self.bytes.get(self.pos) == Some(&b']') {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonVal::Array(arr));
                }
                loop {
                    arr.push(self.parse_value()?);
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            self.depth -= 1;
                            return Ok(JsonVal::Array(arr));
                        }
                        _ => return Err("expected ',' or ']'"),
                    }
                }
            }
            b'{' => {
                self.pos += 1;
                self.depth += 1;
                let mut map = Vec::new();
                self.skip_ws();
                if self.bytes.get(self.pos) == Some(&b'}') {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonVal::Object(map));
                }
                loop {
                    self.skip_ws();
                    let key = self.parse_string()?;
                    self.skip_ws();
                    if self.bytes.get(self.pos) != Some(&b':') {
                        return Err("expected ':'");
                    }
                    self.pos += 1;
                    let val = self.parse_value()?;
                    obj_insert(&mut map, key, val);
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            self.depth -= 1;
                            return Ok(JsonVal::Object(map));
                        }
                        _ => return Err("expected ',' or '}'"),
                    }
                }
            }
            b'-' | b'0'..=b'9' => self.parse_raw_number(),
            _ => Err("unexpected token"),
        }
    }

    fn parse_raw_number(&mut self) -> Result<JsonVal, &'static str> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.bytes.get(self.pos).copied() {
            Some(b'0') => {
                self.pos += 1;
                if self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                    return Err("leading zero forbidden in JSON number");
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                    self.pos += 1;
                }
            }
            _ => return Err("expected digit in JSON number"),
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err("missing digits after decimal point");
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err("missing digits in exponent");
            }
        }
        let slice = self.bytes.get(start..self.pos).ok_or("invalid number range")?;
        let s = core::str::from_utf8(slice).map_err(|_| "invalid UTF-8")?;
        Ok(JsonVal::RawNumber(String::from(s)))
    }

    fn parse_hex4(&mut self) -> Result<u32, &'static str> {
        let hex_slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or("short unicode escape")?;
        let mut code = 0u32;
        for &hb in hex_slice {
            let digit = match hb {
                b'0'..=b'9' => (hb - b'0') as u32,
                b'a'..=b'f' => (hb - b'a' + 10) as u32,
                b'A'..=b'F' => (hb - b'A' + 10) as u32,
                _ => return Err("invalid hex"),
            };
            code = (code << 4) | digit;
        }
        self.pos += 4;
        Ok(code)
    }

    fn parse_string(&mut self) -> Result<String, &'static str> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err("expected '\"'");
        }
        self.pos += 1;
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                let Some(esc) = self.bytes.get(self.pos).copied() else {
                    return Err("unterminated escape");
                };
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        let scalar = if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err("invalid surrogate");
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err("invalid surrogate");
                            }
                            0x1_0000 + (((code - 0xD800) << 10) | (low - 0xDC00))
                        } else {
                            code
                        };
                        let ch = char::from_u32(scalar).ok_or("invalid surrogate")?;
                        out.push(ch);
                    }
                    _ => return Err("unknown escape"),
                }
            } else if b < 0x80 {
                if b < 0x20 {
                    return Err("unescaped control char");
                }
                out.push(b as char);
            } else {
                let start = self.pos - 1;
                let max_end = (start + 4).min(self.bytes.len());
                let window = self.bytes.get(start..max_end).ok_or("invalid UTF-8 in string")?;
                let s = match core::str::from_utf8(window) {
                    Ok(valid) => valid,
                    Err(e) => window
                        .get(..e.valid_up_to())
                        .and_then(|p| core::str::from_utf8(p).ok())
                        .unwrap_or(""),
                };
                let Some(ch) = s.chars().next() else {
                    return Err("invalid UTF-8 in string");
                };
                self.pos += ch.len_utf8() - 1;
                out.push(ch);
            }
        }
        Err("unterminated string")
    }
}

// ============================================================================
// Unit Tests (`cargo test --manifest-path plugins/dev-toolkit/Cargo.toml`)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;

    fn invoke_json(slot: &str, action: &str, content: &str, args_json: &str) -> JsonObj {
        let mut req = Vec::new();
        obj_insert(&mut req, String::from("v"), JsonVal::RawNumber(String::from("1")));
        obj_insert(
            &mut req,
            String::from("plugin_id"),
            JsonVal::Str(String::from("dev-toolkit")),
        );
        obj_insert(&mut req, String::from("slot"), JsonVal::Str(String::from(slot)));
        obj_insert(
            &mut req,
            String::from("action"),
            JsonVal::Str(String::from(action)),
        );
        obj_insert(
            &mut req,
            String::from("content"),
            JsonVal::Str(String::from(content)),
        );
        obj_insert(&mut req, String::from("lang"), JsonVal::Str(String::from("text")));
        obj_insert(
            &mut req,
            String::from("args"),
            JsonVal::parse(args_json).expect("valid test args JSON"),
        );

        let req_bytes = JsonVal::Object(req).to_compact_json().into_bytes();
        let resp_bytes = invoke_bytes(&req_bytes);
        let resp_str = core::str::from_utf8(&resp_bytes).expect("valid UTF-8 response");

        match JsonVal::parse(resp_str).expect("valid JSON response") {
            JsonVal::Object(m) => m,
            other => panic!("expected response JSON object, got {other:?}"),
        }
    }

    fn kv_map(resp: &JsonObj) -> BTreeMap<String, String> {
        assert_eq!(obj_get(resp, "kind").and_then(JsonVal::as_str), Some("view"));
        let Some(JsonVal::Object(view)) = obj_get(resp, "view") else {
            panic!("expected view object, got {resp:?}");
        };
        assert_eq!(obj_get(view, "kind").and_then(JsonVal::as_str), Some("kv"));
        let Some(JsonVal::Array(items)) = obj_get(view, "items") else {
            panic!("expected kv items array");
        };
        let mut map = BTreeMap::new();
        for item in items {
            let JsonVal::Object(obj) = item else {
                panic!("expected kv entry object");
            };
            let k = obj_get(obj, "key").and_then(JsonVal::as_str).unwrap().to_string();
            let v = obj_get(obj, "value")
                .and_then(JsonVal::as_str)
                .unwrap()
                .to_string();
            map.insert(k, v);
        }
        map
    }

    fn assert_is_execution_error(resp: &JsonObj, needle: &str) {
        let kind = obj_get(resp, "kind")
            .and_then(JsonVal::as_str)
            .expect("kind string");
        assert!(
            kind.starts_with("error: "),
            "expected execution failure kind starting with 'error: ', got '{kind}'"
        );
        let err = obj_get(resp, "error")
            .and_then(JsonVal::as_str)
            .expect("error string");
        assert!(
            err.contains(needle),
            "expected error '{err}' to contain '{needle}'"
        );
    }

    #[test]
    fn abi_exports_and_zero_length_sentinel_behave_safely() {
        assert_eq!(mynote_abi_version(), 1);
        let z_ptr = mynote_alloc(0);
        assert_eq!(z_ptr, ZERO_LEN_SENTINEL_PTR);
        mynote_dealloc(z_ptr, 0);
    }

    #[test]
    fn semantic_diff_canonicalizes_nested_json_keys_and_handles_args_right_and_delimiters() {
        let input = "{\r\n  \"z\": 1,\r\n  \"nested\": { \"b\": [true, {\"y\": 2, \"x\": 1}], \"a\": 0 },\r\n  \"a\": \"hi\"\r\n}\r\n===\r\n{\"a\":\"hi\",\"nested\":{\"a\":0,\"b\":[true,{\"x\":1,\"y\":2}]},\"z\":99}";
        let resp = invoke_json("command", "semantic-diff", input, "{}");
        assert_eq!(obj_get(&resp, "kind").and_then(JsonVal::as_str), Some("view"));
        assert_eq!(
            obj_get(&resp, "title").and_then(JsonVal::as_str),
            Some("Semantic Diff")
        );
        let Some(JsonVal::Object(view)) = obj_get(&resp, "view") else {
            panic!("missing view");
        };
        assert_eq!(obj_get(view, "kind").and_then(JsonVal::as_str), Some("diff"));
        assert_eq!(
            obj_get(view, "before_label").and_then(JsonVal::as_str),
            Some("Left")
        );
        assert_eq!(
            obj_get(view, "after_label").and_then(JsonVal::as_str),
            Some("Right")
        );
        let before = obj_get(view, "before").and_then(JsonVal::as_str).unwrap();
        let after = obj_get(view, "after").and_then(JsonVal::as_str).unwrap();
        assert_eq!(
            before,
            "{\n  \"a\": \"hi\",\n  \"nested\": {\n    \"a\": 0,\n    \"b\": [\n      true,\n      {\n        \"x\": 1,\n        \"y\": 2\n      }\n    ]\n  },\n  \"z\": 1\n}"
        );
        assert!(after.ends_with("\"z\": 99\n}"));

        // Compact indent = 0 + explicit args.right
        let compact = invoke_json(
            "inspector",
            "semantic-diff",
            "{\"b\":2,\"a\":1}",
            r#"{"indent":0,"right":"{\"a\":1,\"b\":2}"}"#,
        );
        let Some(JsonVal::Object(c_view)) = obj_get(&compact, "view") else {
            panic!("missing compact view");
        };
        assert_eq!(
            obj_get(c_view, "before").and_then(JsonVal::as_str),
            Some("{\"a\":1,\"b\":2}")
        );
        assert_eq!(
            obj_get(c_view, "after").and_then(JsonVal::as_str),
            Some("{\"a\":1,\"b\":2}")
        );

        // Non-JSON text fallback normalizes \r\n -> \n and respects custom delimiter
        let txt_resp = invoke_json(
            "command",
            "semantic-diff",
            "alpha\r\nbeta\r\n<<<SPLIT>>>\r\nalpha\r\ngamma",
            r#"{"delimiter":"<<<SPLIT>>>"}"#,
        );
        let Some(JsonVal::Object(t_view)) = obj_get(&txt_resp, "view") else {
            panic!("missing text diff view");
        };
        assert_eq!(
            obj_get(t_view, "before").and_then(JsonVal::as_str),
            Some("alpha\nbeta")
        );
        assert_eq!(
            obj_get(t_view, "after").and_then(JsonVal::as_str),
            Some("alpha\ngamma")
        );

        // Missing both args.right and delimiter line -> execution error (exit 7 in host)
        let missing = invoke_json("command", "semantic-diff", "only one side", "{}");
        assert_is_execution_error(&missing, "semantic-diff missing args.right and delimiter line");

        // Out-of-range indent or empty delimiter -> execution error
        let bad_indent = invoke_json("command", "semantic-diff", "{}\n===\n{}", r#"{"indent":12}"#);
        assert_is_execution_error(&bad_indent, "indent");

        let bad_delim = invoke_json("command", "semantic-diff", "a\n===\nb", r#"{"delimiter":""}"#);
        assert_is_execution_error(&bad_delim, "delimiter");
    }

    #[test]
    fn inspect_tokens_decodes_jwt_epoch_url_cidr_and_cron_deterministically() {
        let hdr = base64_encode_str(r#"{"alg":"HS256","kid":"key-2026","typ":"JWT"}"#)
            .trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_");
        let pay = base64_encode_str(
            r#"{"iss":"https://auth.example.com","sub":"usr_99","aud":"mynote-api","iat":1700000000,"nbf":1700000060,"exp":1700003600}"#,
        )
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_");
        let jwt = alloc::format!("{hdr}.{pay}.dGVzdC1zaWc");

        let sample = alloc::format!(
            "Bearer {jwt}\n\
             sec_ts = 1709164800\n\
             ms_ts = 1700000000456\n\
             not_ts = 999999999 and 12345678901234\n\
             endpoint: https://api.example.com:8443/v1/search?q=hello%20world&filter=a%2Bb#top\n\
             vpc = 192.168.10.42/24\n\
             */15 9-17 * 1,6 1-5"
        );

        let resp = invoke_json("inspector", "inspect-tokens", &sample, "{}");
        let kv = kv_map(&resp);

        assert_eq!(kv.get("jwt.alg").map(String::as_str), Some("HS256"));
        assert_eq!(kv.get("jwt.kid").map(String::as_str), Some("key-2026"));
        assert_eq!(
            kv.get("jwt.iss").map(String::as_str),
            Some("https://auth.example.com")
        );
        assert_eq!(kv.get("jwt.sub").map(String::as_str), Some("usr_99"));
        assert_eq!(kv.get("jwt.aud").map(String::as_str), Some("mynote-api"));
        assert_eq!(
            kv.get("jwt.iat").map(String::as_str),
            Some("2023-11-14T22:13:20Z")
        );
        assert_eq!(
            kv.get("jwt.nbf").map(String::as_str),
            Some("2023-11-14T22:14:20Z")
        );
        assert_eq!(
            kv.get("jwt.exp").map(String::as_str),
            Some("2023-11-14T23:13:20Z")
        );
        assert_eq!(kv.get("jwt.ttl_sec").map(String::as_str), Some("3600"));

        assert_eq!(
            kv.get("epoch.1709164800").map(String::as_str),
            Some("2024-02-29T00:00:00Z")
        );
        assert_eq!(
            kv.get("epoch.1700000000456").map(String::as_str),
            Some("2023-11-14T22:13:20.456Z")
        );
        assert!(!kv.contains_key("epoch.999999999"));
        assert!(!kv.contains_key("epoch.12345678901234"));

        assert_eq!(kv.get("url.scheme").map(String::as_str), Some("https"));
        assert_eq!(
            kv.get("url.host").map(String::as_str),
            Some("api.example.com:8443")
        );
        assert_eq!(kv.get("url.path").map(String::as_str), Some("/v1/search"));
        assert_eq!(kv.get("query.q").map(String::as_str), Some("hello world"));
        assert_eq!(kv.get("query.filter").map(String::as_str), Some("a+b"));

        assert_eq!(kv.get("cidr.netmask").map(String::as_str), Some("255.255.255.0"));
        assert_eq!(kv.get("cidr.network").map(String::as_str), Some("192.168.10.0"));
        assert_eq!(
            kv.get("cidr.broadcast").map(String::as_str),
            Some("192.168.10.255")
        );
        assert_eq!(
            kv.get("cidr.host_range").map(String::as_str),
            Some("192.168.10.1 - 192.168.10.254")
        );
        assert_eq!(kv.get("cidr.usable_hosts").map(String::as_str), Some("254"));

        assert_eq!(
            kv.get("cron.expr").map(String::as_str),
            Some("*/15 9-17 * 1,6 1-5")
        );
        let sched = kv.get("cron.schedule").expect("cron schedule");
        assert!(sched.contains("every 15 minutes"), "got: {sched}");
        assert!(sched.contains("9-17"), "got: {sched}");
        assert!(sched.contains("Jan, Jun"), "got: {sched}");
        assert!(sched.contains("Mon-Fri"), "got: {sched}");
    }

    #[test]
    fn cidr_edge_prefixes_and_cron_strict_domain_bounds_are_enforced() {
        let cidr_resp = invoke_json(
            "inspector",
            "inspect-tokens",
            "10.0.0.9/32\n10.0.0.4/31\n0.0.0.0/0\n10.0.0.1/33\n999.0.0.1/24",
            "{}",
        );
        let kv = kv_map(&cidr_resp);
        assert_eq!(kv.get("cidr.usable_hosts").map(String::as_str), Some("1"));
        assert_eq!(
            kv.get("cidr.host_range").map(String::as_str),
            Some("10.0.0.9 - 10.0.0.9")
        );
        assert_eq!(kv.get("cidr[1].usable_hosts").map(String::as_str), Some("2"));
        assert_eq!(
            kv.get("cidr[1].host_range").map(String::as_str),
            Some("10.0.0.4 - 10.0.0.5")
        );
        assert_eq!(
            kv.get("cidr[2].usable_hosts").map(String::as_str),
            Some("4294967294")
        );
        assert_eq!(kv.get("cidr[2].netmask").map(String::as_str), Some("0.0.0.0"));
        assert!(!kv.contains_key("cidr[3].usable_hosts"));

        let q_resp = invoke_json(
            "inspector",
            "inspect-tokens",
            "?redirect_uri=https%3A%2F%2Fapp.local%2Fcb&state=xyz%201",
            "{}",
        );
        let q_kv = kv_map(&q_resp);
        assert_eq!(
            q_kv.get("query.redirect_uri").map(String::as_str),
            Some("https://app.local/cb")
        );
        assert_eq!(q_kv.get("query.state").map(String::as_str), Some("xyz 1"));

        for bad_cron in [
            "60 * * * *",
            "0 24 * * *",
            "0 0 0 * *",
            "0 0 32 * *",
            "0 0 * 13 *",
            "0 0 * * 8",
            "*/0 * * * *",
            "0 5-2 * * *",
            "* * * *",
            "* * * * * *",
        ] {
            assert!(
                parse_cron_line(bad_cron).is_none(),
                "invalid cron '{bad_cron}' must be rejected"
            );
        }
        let (_, desc) = parse_cron_line("0-30/10 0 * * 0,7").expect("valid stepped range cron");
        assert!(desc.contains("every 10 minutes in 0-30"), "got: {desc}");
        assert!(desc.contains("Sun"), "got: {desc}");
    }

    #[test]
    fn inline_hints_emits_1_based_gutter_annotations_and_skips_plain_lines() {
        let content = "plain note line\nts = 1700000000\nsubnet 10.20.30.0/30\n0 3 * * *";
        let resp = invoke_json("inspector", "inline-hints", content, "{}");
        assert_eq!(obj_get(&resp, "kind").and_then(JsonVal::as_str), Some("gutter"));
        let Some(JsonVal::Array(anns)) = obj_get(&resp, "annotations") else {
            panic!("missing annotations");
        };
        assert_eq!(anns.len(), 3);

        let JsonVal::Object(a0) = &anns[0] else {
            panic!("expected obj");
        };
        assert_eq!(obj_get(a0, "line"), Some(&JsonVal::RawNumber(String::from("2"))));
        assert_eq!(
            obj_get(a0, "copy").and_then(JsonVal::as_str),
            Some("2023-11-14T22:13:20Z")
        );

        let JsonVal::Object(a1) = &anns[1] else {
            panic!("expected obj");
        };
        assert_eq!(obj_get(a1, "line"), Some(&JsonVal::RawNumber(String::from("3"))));
        assert_eq!(
            obj_get(a1, "text").and_then(JsonVal::as_str),
            Some("cidr: 10.20.30.1 - 10.20.30.2 (2 hosts)")
        );

        let JsonVal::Object(a2) = &anns[2] else {
            panic!("expected obj");
        };
        assert_eq!(obj_get(a2, "line"), Some(&JsonVal::RawNumber(String::from("4"))));
        assert_eq!(
            obj_get(a2, "copy").and_then(JsonVal::as_str),
            Some("at 03:00 every day")
        );
    }

    #[test]
    fn base64_and_url_codecs_roundtrip_handle_urlsafe_unpadded_and_trip_zero_byte_fuse() {
        let enc = invoke_json("transform", "base64-encode", "hello, 世界! ~?/", "{}");
        assert_eq!(
            obj_get(&enc, "kind").and_then(JsonVal::as_str),
            Some("replace_content")
        );
        assert!(
            !obj_has(&enc, "lang"),
            "lang: None must omit 'lang' key for sandbox.ts compatibility"
        );
        let b64 = obj_get(&enc, "content").and_then(JsonVal::as_str).unwrap();
        assert_eq!(b64, "aGVsbG8sIOS4lueVjCEgfj8v");

        let urlsafe_unpadded = b64.trim_end_matches('=').replace('+', "-").replace('/', "_");
        let dec = invoke_json("transform", "base64-decode", &urlsafe_unpadded, "{}");
        assert_eq!(
            obj_get(&dec, "content").and_then(JsonVal::as_str),
            Some("hello, 世界! ~?/")
        );

        let bad_b64 = invoke_json("transform", "base64-decode", "%%%not-base64%%%", "{}");
        assert_is_execution_error(&bad_b64, "invalid base64");

        let non_utf8_b64 = invoke_json("transform", "base64-decode", "//79", "{}");
        assert_is_execution_error(&non_utf8_b64, "UTF-8");

        let ws_only = invoke_json("transform", "base64-decode", "   \n\t  ", "{}");
        assert_is_execution_error(&ws_only, "zero-byte");

        let empty_ok = invoke_json("transform", "base64-encode", "", "{}");
        assert_eq!(obj_get(&empty_ok, "content").and_then(JsonVal::as_str), Some(""));

        let u_enc = invoke_json("transform", "url-encode", "a b+c=中&x~1", "{}");
        assert_eq!(
            obj_get(&u_enc, "content").and_then(JsonVal::as_str),
            Some("a%20b%2Bc%3D%E4%B8%AD%26x~1")
        );
        let u_dec = invoke_json("transform", "url-decode", "a%20b%2Bc%3D%E4%B8%AD%26x~1", "{}");
        assert_eq!(
            obj_get(&u_dec, "content").and_then(JsonVal::as_str),
            Some("a b+c=中&x~1")
        );

        let bad_pct = invoke_json("transform", "url-decode", "100%2", "{}");
        assert_is_execution_error(&bad_pct, "percent-escape");

        let bad_utf8_pct = invoke_json("transform", "url-decode", "%FF%FE", "{}");
        assert_is_execution_error(&bad_utf8_pct, "UTF-8");
    }

    #[test]
    fn surrogates_century_leap_years_ipv6_urls_and_adversarial_envelopes_are_handled_safely() {
        let hdr = base64_encode_str(r#"{"alg":"none","typ":"JWT"}"#)
            .trim_end_matches('=')
            .to_string();
        let pay = base64_encode_str(r#"{"aud":["svc-a","svc-b"],"iat":951782400,"exp":4107542400}"#)
            .trim_end_matches('=')
            .to_string();
        let unsecured_jwt = alloc::format!("{hdr}.{pay}.");

        let resp = invoke_json(
            "inspector",
            "inspect-tokens",
            &alloc::format!(
                "{unsecured_jwt}\nmax_s = 9999999999\nhttp://[::1]:19876/v1/local/plugins?x=1%202\na=hello&b=world%21"
            ),
            "{}",
        );
        let kv = kv_map(&resp);
        assert_eq!(kv.get("jwt.alg").map(String::as_str), Some("none"));
        assert_eq!(
            kv.get("jwt.aud").map(String::as_str),
            Some("[\"svc-a\",\"svc-b\"]")
        );
        assert_eq!(
            kv.get("jwt.iat").map(String::as_str),
            Some("2000-02-29T00:00:00Z")
        );
        assert_eq!(
            kv.get("jwt.exp").map(String::as_str),
            Some("2100-03-01T00:00:00Z")
        );
        assert_eq!(
            kv.get("epoch.9999999999").map(String::as_str),
            Some("2286-11-20T17:46:39Z")
        );
        assert_eq!(kv.get("url.host").map(String::as_str), Some("[::1]:19876"));
        assert_eq!(kv.get("url.path").map(String::as_str), Some("/v1/local/plugins"));
        assert_eq!(kv.get("query.x").map(String::as_str), Some("1 2"));
        assert_eq!(kv.get("query[1].a").map(String::as_str), Some("hello"));
        assert_eq!(kv.get("query[1].b").map(String::as_str), Some("world!"));

        let ok_surr = invoke_bytes(
            br#"{"v":1,"plugin_id":"dev-toolkit","slot":"transform","action":"url-encode","content":"\ud83d\ude80","lang":"text","args":{}}"#,
        );
        let ok_obj = JsonVal::parse(core::str::from_utf8(&ok_surr).unwrap()).unwrap();
        if let JsonVal::Object(m) = ok_obj {
            assert_eq!(
                obj_get(&m, "content").and_then(JsonVal::as_str),
                Some("%F0%9F%9A%80")
            );
        } else {
            panic!("expected object");
        }

        for bad_raw in [
            &b"\xff\xfe"[..],
            &br#"{"v":1,"action":"url-encode","content":"\ud83d"}"#[..],
            &br#"{"v":1,"action":"no-such-action","content":"x"}"#[..],
        ] {
            let err_bytes = invoke_bytes(bad_raw);
            let JsonVal::Object(m) = JsonVal::parse(core::str::from_utf8(&err_bytes).unwrap()).unwrap()
            else {
                panic!("expected error object");
            };
            assert!(obj_get(&m, "kind")
                .and_then(JsonVal::as_str)
                .unwrap()
                .starts_with("error: "));
        }
    }
}
