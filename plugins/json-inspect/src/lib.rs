//! Zero-import Core WASM 3-Export ABI v1 reference plugin: `json-inspect` (`< 50 KiB`, D10 / `M5-P2`).
//!
//! Capabilities:
//! - `canonical-json`: Lossless RFC 8259 recursive key sorting & JSON / JSONL formatting (`ReplaceContent`)
//! - `inspect-kv`: Flattened JSON path & structure summary (`View { Kv }`)
//! - `inspect-table`: Array-of-objects / object table projection (`View { Table }`)

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;

pub const PLUGIN_WASM_ABI_VERSION: u32 = 1;
const ZERO_LEN_SENTINEL_PTR: u32 = 1;
const WASM_PAGE_BYTES: usize = 65_536;
const NUM_SIZE_CLASSES: usize = 22;
const MAX_KV_ITEMS: usize = 200;
const MAX_TABLE_ROWS: usize = 500;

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
        let head = st.free_lists[class];
        if head != 0 {
            st.free_lists[class] = unsafe { *(head as *const usize) };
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
        let addr = ptr as usize;
        unsafe {
            *(addr as *mut usize) = st.free_lists[class];
        }
        st.free_lists[class] = addr;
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
    let response_json = match core::str::from_utf8(input_bytes) {
        Ok(req_str) => handle_request_str(req_str),
        Err(_) => toast_error_json("invalid UTF-8 request payload"),
    };
    pack_response(response_json.into_bytes())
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

fn handle_request_str(req_str: &str) -> String {
    let parsed = match JsonVal::parse(req_str) {
        Ok(v) => v,
        Err(msg) => return toast_error_json_prefix("invalid request JSON: ", msg),
    };
    let JsonVal::Object(map) = parsed else {
        return toast_error_json("request root must be a JSON object");
    };

    let slot = map.get("slot").and_then(JsonVal::as_str).unwrap_or("transform");
    let default_action = if slot == "inspector" {
        "inspect-kv"
    } else {
        "canonical-json"
    };
    let action = map
        .get("action")
        .and_then(JsonVal::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_action);
    let content = map.get("content").and_then(JsonVal::as_str).unwrap_or("");
    let lang = map.get("lang").and_then(JsonVal::as_str).unwrap_or("json");
    let indent = extract_indent(&map);

    match action {
        "canonical-json" | "json_canonicalize" | "sort-keys" | "default" => {
            handle_canonical_json(content, lang, indent)
        }
        "inspect-kv" | "kv" => handle_inspect_kv(content, lang),
        "inspect-table" | "table" => handle_inspect_table(content, lang),
        other => toast_error_json_prefix("unknown json-inspect action: ", other),
    }
}

fn extract_indent(root: &BTreeMap<String, JsonVal>) -> usize {
    let Some(JsonVal::Object(args)) = root.get("args") else {
        return 2;
    };
    match args.get("compact") {
        Some(JsonVal::Bool(true)) => return 0,
        Some(JsonVal::Str(s)) if s == "true" || s == "1" => return 0,
        _ => {}
    }
    match args.get("indent") {
        Some(JsonVal::RawNumber(s)) => parse_u32_ascii(s.as_bytes()).unwrap_or(2).min(8) as usize,
        Some(JsonVal::Str(s)) => parse_u32_ascii(s.as_bytes()).unwrap_or(2).min(8) as usize,
        _ => 2,
    }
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

fn parse_json_or_jsonl(content: &str, lang: &str) -> Result<(JsonVal, bool), &'static str> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("empty JSON input");
    }
    if lang != "jsonl" {
        if let Ok(single) = JsonVal::parse(trimmed) {
            return Ok((single, false));
        }
    }
    let mut rows = Vec::new();
    for line in trimmed.lines() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        rows.push(JsonVal::parse(l)?);
    }
    if rows.is_empty() {
        return Err("empty JSONL input");
    }
    if lang != "jsonl" && rows.len() == 1 {
        return Ok((rows.remove(0), false));
    }
    Ok((JsonVal::Array(rows), true))
}

fn handle_canonical_json(content: &str, lang: &str, indent: usize) -> String {
    match parse_json_or_jsonl(content, lang) {
        Ok((val, is_jsonl)) => {
            let (formatted, out_lang) = if is_jsonl {
                let mut out = String::new();
                if let JsonVal::Array(items) = &val {
                    for (i, item) in items.iter().enumerate() {
                        if i > 0 {
                            out.push('\n');
                        }
                        item.write_compact(&mut out);
                    }
                }
                (out, "jsonl")
            } else if indent == 0 {
                (val.to_compact_json(), "json")
            } else {
                (val.to_pretty_json(0, indent), "json")
            };

            let mut out = BTreeMap::new();
            out.insert(
                String::from("kind"),
                JsonVal::Str(String::from("replace_content")),
            );
            out.insert(String::from("content"), JsonVal::Str(formatted));
            out.insert(String::from("lang"), JsonVal::Str(String::from(out_lang)));
            JsonVal::Object(out).to_compact_json()
        }
        Err(msg) => toast_error_json_prefix("JSON syntax error: ", msg),
    }
}

fn handle_inspect_kv(content: &str, lang: &str) -> String {
    let (val, _) = match parse_json_or_jsonl(content, lang) {
        Ok(v) => v,
        Err(msg) => return toast_error_json_prefix("JSON syntax error: ", msg),
    };

    let mut items = Vec::new();
    let root_kind = val.type_label();
    items.push(make_kv_obj("$type", root_kind));

    match &val {
        JsonVal::Object(m) => {
            let mut count_s = String::new();
            push_usize_dec(&mut count_s, m.len());
            items.push(make_kv_obj("$keys", &count_s));
        }
        JsonVal::Array(a) => {
            let mut count_s = String::new();
            push_usize_dec(&mut count_s, a.len());
            items.push(make_kv_obj("$length", &count_s));
        }
        _ => {}
    }

    let mut prefix = String::new();
    flatten_into_kv(&val, &mut prefix, &mut items);

    let mut view = BTreeMap::new();
    view.insert(String::from("kind"), JsonVal::Str(String::from("kv")));
    view.insert(String::from("items"), JsonVal::Array(items));

    let mut out = BTreeMap::new();
    out.insert(String::from("kind"), JsonVal::Str(String::from("view")));
    out.insert(
        String::from("title"),
        JsonVal::Str(String::from("JSON Structure")),
    );
    out.insert(String::from("view"), JsonVal::Object(view));
    JsonVal::Object(out).to_compact_json()
}

fn flatten_into_kv(val: &JsonVal, path: &mut String, out: &mut Vec<JsonVal>) {
    if out.len() >= MAX_KV_ITEMS {
        return;
    }
    match val {
        JsonVal::Object(map) if !map.is_empty() => {
            let orig_len = path.len();
            for (k, child) in map {
                if out.len() >= MAX_KV_ITEMS {
                    break;
                }
                if orig_len > 0 {
                    path.push('.');
                }
                path.push_str(k);
                flatten_into_kv(child, path, out);
                path.truncate(orig_len);
            }
        }
        JsonVal::Array(arr) if !arr.is_empty() => {
            let orig_len = path.len();
            for (idx, child) in arr.iter().enumerate() {
                if out.len() >= MAX_KV_ITEMS {
                    break;
                }
                path.push('[');
                push_usize_dec(path, idx);
                path.push(']');
                flatten_into_kv(child, path, out);
                path.truncate(orig_len);
            }
        }
        leaf => {
            let key_label = if path.is_empty() { "$" } else { path.as_str() };
            let display = leaf.scalar_or_compact();
            out.push(make_kv_obj(key_label, &display));
        }
    }
}

fn make_kv_obj(k: &str, v: &str) -> JsonVal {
    let mut entry = BTreeMap::new();
    entry.insert(String::from("key"), JsonVal::Str(String::from(k)));
    entry.insert(String::from("value"), JsonVal::Str(String::from(v)));
    JsonVal::Object(entry)
}

fn handle_inspect_table(content: &str, lang: &str) -> String {
    let (val, _) = match parse_json_or_jsonl(content, lang) {
        Ok(v) => v,
        Err(msg) => return toast_error_json_prefix("JSON syntax error: ", msg),
    };

    let (columns, rows) = match &val {
        JsonVal::Array(items)
            if items.iter().all(|v| matches!(v, JsonVal::Object(_))) && !items.is_empty() =>
        {
            let mut col_set = BTreeSet::new();
            for item in items.iter().take(MAX_TABLE_ROWS) {
                if let JsonVal::Object(m) = item {
                    for k in m.keys() {
                        col_set.insert(k.clone());
                    }
                }
            }
            let cols: Vec<String> = col_set.into_iter().collect();
            let mut table_rows = Vec::new();
            for item in items.iter().take(MAX_TABLE_ROWS) {
                if let JsonVal::Object(m) = item {
                    let mut r = Vec::with_capacity(cols.len());
                    for c in &cols {
                        let cell = m.get(c).map(JsonVal::scalar_or_compact).unwrap_or_default();
                        r.push(JsonVal::Str(cell));
                    }
                    table_rows.push(JsonVal::Array(r));
                }
            }
            let col_vals = cols.into_iter().map(JsonVal::Str).collect();
            (col_vals, table_rows)
        }
        JsonVal::Object(map) => {
            let cols = alloc::vec![
                JsonVal::Str(String::from("key")),
                JsonVal::Str(String::from("type")),
                JsonVal::Str(String::from("value")),
            ];
            let mut table_rows = Vec::with_capacity(map.len().min(MAX_TABLE_ROWS));
            for (k, v) in map.iter().take(MAX_TABLE_ROWS) {
                table_rows.push(JsonVal::Array(alloc::vec![
                    JsonVal::Str(k.clone()),
                    JsonVal::Str(String::from(v.type_label())),
                    JsonVal::Str(v.scalar_or_compact()),
                ]));
            }
            (cols, table_rows)
        }
        JsonVal::Array(items) => {
            let cols = alloc::vec![
                JsonVal::Str(String::from("index")),
                JsonVal::Str(String::from("type")),
                JsonVal::Str(String::from("value")),
            ];
            let mut table_rows = Vec::with_capacity(items.len().min(MAX_TABLE_ROWS));
            for (idx, v) in items.iter().take(MAX_TABLE_ROWS).enumerate() {
                let mut idx_s = String::new();
                push_usize_dec(&mut idx_s, idx);
                table_rows.push(JsonVal::Array(alloc::vec![
                    JsonVal::Str(idx_s),
                    JsonVal::Str(String::from(v.type_label())),
                    JsonVal::Str(v.scalar_or_compact()),
                ]));
            }
            (cols, table_rows)
        }
        scalar => {
            let cols = alloc::vec![
                JsonVal::Str(String::from("type")),
                JsonVal::Str(String::from("value")),
            ];
            let rows = alloc::vec![JsonVal::Array(alloc::vec![
                JsonVal::Str(String::from(scalar.type_label())),
                JsonVal::Str(scalar.scalar_or_compact()),
            ])];
            (cols, rows)
        }
    };

    let mut view = BTreeMap::new();
    view.insert(String::from("kind"), JsonVal::Str(String::from("table")));
    view.insert(String::from("columns"), JsonVal::Array(columns));
    view.insert(String::from("rows"), JsonVal::Array(rows));

    let mut out = BTreeMap::new();
    out.insert(String::from("kind"), JsonVal::Str(String::from("view")));
    out.insert(String::from("title"), JsonVal::Str(String::from("JSON Table")));
    out.insert(String::from("view"), JsonVal::Object(view));
    JsonVal::Object(out).to_compact_json()
}

fn push_usize_dec(out: &mut String, mut n: usize) {
    if n == 0 {
        out.push('0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut len = 0;
    while n > 0 {
        buf[len] = b'0' + (n % 10) as u8;
        n /= 10;
        len += 1;
    }
    while len > 0 {
        len -= 1;
        out.push(buf[len] as char);
    }
}

fn toast_error_json(msg: &str) -> String {
    let mut out = BTreeMap::new();
    out.insert(String::from("kind"), JsonVal::Str(String::from("toast")));
    out.insert(String::from("level"), JsonVal::Str(String::from("error")));
    out.insert(String::from("message"), JsonVal::Str(String::from(msg)));
    JsonVal::Object(out).to_compact_json()
}

fn toast_error_json_prefix(prefix: &str, detail: &str) -> String {
    let mut s = String::with_capacity(prefix.len() + detail.len());
    s.push_str(prefix);
    s.push_str(detail);
    toast_error_json(&s)
}

#[derive(Clone)]
enum JsonVal {
    Null,
    Bool(bool),
    RawNumber(String),
    Str(String),
    Array(Vec<JsonVal>),
    Object(BTreeMap<String, JsonVal>),
}

impl JsonVal {
    fn as_str(&self) -> Option<&str> {
        match self {
            JsonVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn type_label(&self) -> &'static str {
        match self {
            JsonVal::Null => "null",
            JsonVal::Bool(_) => "boolean",
            JsonVal::RawNumber(_) => "number",
            JsonVal::Str(_) => "string",
            JsonVal::Array(_) => "array",
            JsonVal::Object(_) => "object",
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
        while self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r') {
            self.pos += 1;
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
                if self.bytes[self.pos..].starts_with(b"null") {
                    self.pos += 4;
                    Ok(JsonVal::Null)
                } else {
                    Err("invalid literal")
                }
            }
            b't' => {
                if self.bytes[self.pos..].starts_with(b"true") {
                    self.pos += 4;
                    Ok(JsonVal::Bool(true))
                } else {
                    Err("invalid literal")
                }
            }
            b'f' => {
                if self.bytes[self.pos..].starts_with(b"false") {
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
                let mut map = BTreeMap::new();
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
                    map.insert(key, val);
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
                while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
            }
            _ => return Err("expected digit in JSON number"),
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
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
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err("missing digits in exponent");
            }
        }
        let s = core::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| "invalid UTF-8")?;
        Ok(JsonVal::RawNumber(String::from(s)))
    }

    fn parse_hex4(&mut self) -> Result<u32, &'static str> {
        if self.pos + 4 > self.bytes.len() {
            return Err("short unicode escape");
        }
        let mut code = 0u32;
        for &hb in &self.bytes[self.pos..self.pos + 4] {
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
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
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
                let rem = &self.bytes[self.pos - 1..];
                let window = &rem[..rem.len().min(4)];
                let s = match core::str::from_utf8(window) {
                    Ok(valid) => valid,
                    Err(e) => core::str::from_utf8(&window[..e.valid_up_to()]).unwrap_or(""),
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
