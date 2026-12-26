#!/usr/bin/env python3
"""Official `html-capsule` oneshot exec plugin.

Capabilities:
- `preview-html` / `export-html`: Escaped-first zero-CDN GFM offline HTML brief with inline theme CSS,
  strict `default-src 'none'` CSP, and ~37-day cryptographic shred boundary notice.
- `export-capsule`: Password-encrypted single-file WebCrypto `.html` capsule using `PBKDF2-HMAC-SHA256`
  (`600,000..=2,000,000` iterations) + pure-stdlib `AES-256-GCM` (verified on startup against official
  FIPS 197 & NIST SP 800-38D Known-Answer Test vectors) and `<iframe sandbox="" referrerpolicy="no-referrer">`.
"""

from __future__ import annotations

import base64
from dataclasses import dataclass
import hashlib
import hmac
import json
import os
import re
import struct
import sys
import tempfile
import urllib.parse
from typing import Any

CAPSULE_AAD = b"mynote-html-capsule:v1"
MIN_PBKDF2_ITERATIONS = 600_000
MAX_PBKDF2_ITERATIONS = 2_000_000
DEFAULT_PBKDF2_ITERATIONS = 600_000
ALLOWED_THEMES = ("auto", "light", "dark")

OFFLINE_HTML_CSP = (
    "default-src 'none'; style-src 'unsafe-inline'; img-src data:; "
    "base-uri 'none'; form-action 'none'"
)

SHRED_BOUNDARY_NOTICE = (
    "Outside cryptographic shred boundary: This standalone HTML file is an unmanaged local copy "
    "outside MyNote's ~37-day cloud and multi-device cryptographic shred boundary. "
    "Delete exported files manually when no longer needed."
)

REAL_PLUGIN_DIR = os.path.realpath(os.path.dirname(os.path.abspath(__file__)))


class PluginError(Exception):
    """Domain validation or execution error mapped to non-zero process exit."""


def _pow_gf256(base: int, exp: int, mul_fn: Any) -> int:
    acc, cur, e = 1, base, exp
    while e > 0:
        if e & 1:
            acc = mul_fn(acc, cur)
        cur = mul_fn(cur, cur)
        e >>= 1
    return acc


def _build_aes_tables() -> tuple[tuple[int, ...], tuple[int, ...], tuple[int, ...], tuple[int, ...], tuple[int, ...]]:
    def gf_mul(a: int, b: int) -> int:
        p = 0
        for _ in range(8):
            if b & 1:
                p ^= a
            hi = a & 0x80
            a = ((a << 1) ^ 0x1B) & 0xFF if hi else ((a << 1) & 0xFF)
            b >>= 1
        return p

    sbox = [0] * 256
    for x in range(256):
        inv = 0 if x == 0 else _pow_gf256(x, 254, gf_mul)
        y = inv
        for shift in (1, 2, 3, 4):
            y ^= ((inv << shift) | (inv >> (8 - shift))) & 0xFF
        sbox[x] = y ^ 0x63

    te0, te1, te2, te3 = [0] * 256, [0] * 256, [0] * 256, [0] * 256
    for x, s in enumerate(sbox):
        s2 = ((s << 1) ^ 0x1B) & 0xFF if (s & 0x80) else (s << 1)
        s3 = s2 ^ s
        te0[x] = (s2 << 24) | (s << 16) | (s << 8) | s3
        te1[x] = (s3 << 24) | (s2 << 16) | (s << 8) | s
        te2[x] = (s << 24) | (s3 << 16) | (s2 << 8) | s
        te3[x] = (s << 24) | (s << 16) | (s3 << 8) | s2
    return tuple(sbox), tuple(te0), tuple(te1), tuple(te2), tuple(te3)


_SBOX, _TE0, _TE1, _TE2, _TE3 = _build_aes_tables()
_RCON = (0x01000000, 0x02000000, 0x04000000, 0x08000000, 0x10000000, 0x20000000, 0x40000000)
_GCM_REDUCTION_POLY = 0xE1 << 120
_MAX_GCM_PLAINTEXT_BYTES = ((1 << 32) - 2) * 16


def _sub_word(word: int) -> int:
    sbox = _SBOX
    return (
        (sbox[(word >> 24) & 0xFF] << 24)
        | (sbox[(word >> 16) & 0xFF] << 16)
        | (sbox[(word >> 8) & 0xFF] << 8)
        | sbox[word & 0xFF]
    )


def _aes256_expand_key(key: bytes) -> tuple[int, ...]:
    if len(key) != 32:
        raise ValueError(f"AES-256 requires a 32-byte key, got {len(key)} bytes")
    w = list(struct.unpack(">8I", key))
    for i in range(8, 60):
        temp = w[i - 1]
        rem = i & 7
        if rem == 0:
            temp = _sub_word(((temp << 8) & 0xFFFFFFFF) | (temp >> 24)) ^ _RCON[(i >> 3) - 1]
        elif rem == 4:
            temp = _sub_word(temp)
        w.append(w[i - 8] ^ temp)
    return tuple(w)


def _aes256_encrypt_words(rk: tuple[int, ...], b0: int, b1: int, b2: int, b3: int) -> bytes:
    sbox = _SBOX
    te0, te1, te2, te3 = _TE0, _TE1, _TE2, _TE3
    s0, s1, s2, s3 = b0 ^ rk[0], b1 ^ rk[1], b2 ^ rk[2], b3 ^ rk[3]
    for base in range(4, 56, 4):
        s0, s1, s2, s3 = (
            te0[(s0 >> 24) & 0xFF] ^ te1[(s1 >> 16) & 0xFF] ^ te2[(s2 >> 8) & 0xFF] ^ te3[s3 & 0xFF] ^ rk[base],
            te0[(s1 >> 24) & 0xFF] ^ te1[(s2 >> 16) & 0xFF] ^ te2[(s3 >> 8) & 0xFF] ^ te3[s0 & 0xFF] ^ rk[base + 1],
            te0[(s2 >> 24) & 0xFF] ^ te1[(s3 >> 16) & 0xFF] ^ te2[(s0 >> 8) & 0xFF] ^ te3[s1 & 0xFF] ^ rk[base + 2],
            te0[(s3 >> 24) & 0xFF] ^ te1[(s0 >> 16) & 0xFF] ^ te2[(s1 >> 8) & 0xFF] ^ te3[s2 & 0xFF] ^ rk[base + 3],
        )
    o0 = ((sbox[(s0 >> 24) & 0xFF] << 24) | (sbox[(s1 >> 16) & 0xFF] << 16) | (sbox[(s2 >> 8) & 0xFF] << 8) | sbox[s3 & 0xFF]) ^ rk[56]
    o1 = ((sbox[(s1 >> 24) & 0xFF] << 24) | (sbox[(s2 >> 16) & 0xFF] << 16) | (sbox[(s3 >> 8) & 0xFF] << 8) | sbox[s0 & 0xFF]) ^ rk[57]
    o2 = ((sbox[(s2 >> 24) & 0xFF] << 24) | (sbox[(s3 >> 16) & 0xFF] << 16) | (sbox[(s0 >> 8) & 0xFF] << 8) | sbox[s1 & 0xFF]) ^ rk[58]
    o3 = ((sbox[(s3 >> 24) & 0xFF] << 24) | (sbox[(s0 >> 16) & 0xFF] << 16) | (sbox[(s1 >> 8) & 0xFF] << 8) | sbox[s2 & 0xFF]) ^ rk[59]
    return struct.pack(">4I", o0, o1, o2, o3)


def _aes256_encrypt_block(rk: tuple[int, ...], block16: bytes) -> bytes:
    b0, b1, b2, b3 = struct.unpack(">4I", block16)
    return _aes256_encrypt_words(rk, b0, b1, b2, b3)


def _build_ghash_byte_tables(h_int: int) -> list[list[int]]:
    """Precompute 16x256 GF(2^128) product lookup tables from NIST SP 800-38D Algorithm 1."""
    basis = [0] * 128
    v = h_int
    for i in range(128):
        basis[i] = v
        v = ((v >> 1) ^ _GCM_REDUCTION_POLY) if (v & 1) else (v >> 1)

    tables: list[list[int]] = []
    for byte_pos in range(16):
        tbl = [0] * 256
        base_bit = byte_pos * 8
        for bit_idx in range(8):
            step = 1 << bit_idx
            bval = basis[base_bit + 7 - bit_idx]
            for j in range(step):
                tbl[step + j] = tbl[j] ^ bval
        tables.append(tbl)
    return tables


def _ghash_mul_block(x: int, tables: list[list[int]]) -> int:
    t0, t1, t2, t3, t4, t5, t6, t7, t8, t9, t10, t11, t12, t13, t14, t15 = tables
    return (
        t0[(x >> 120) & 0xFF] ^ t1[(x >> 112) & 0xFF] ^ t2[(x >> 104) & 0xFF] ^ t3[(x >> 96) & 0xFF]
        ^ t4[(x >> 88) & 0xFF] ^ t5[(x >> 80) & 0xFF] ^ t6[(x >> 72) & 0xFF] ^ t7[(x >> 64) & 0xFF]
        ^ t8[(x >> 56) & 0xFF] ^ t9[(x >> 48) & 0xFF] ^ t10[(x >> 40) & 0xFF] ^ t11[(x >> 32) & 0xFF]
        ^ t12[(x >> 24) & 0xFF] ^ t13[(x >> 16) & 0xFF] ^ t14[(x >> 8) & 0xFF] ^ t15[x & 0xFF]
    )


def _ghash_update_bytes(acc: int, data: bytes, tables: list[list[int]]) -> int:
    n = len(data)
    full_end = (n // 16) * 16
    for off in range(0, full_end, 16):
        acc = _ghash_mul_block(acc ^ int.from_bytes(data[off : off + 16], "big"), tables)
    if full_end < n:
        rem = data[full_end:] + b"\x00" * (16 - (n - full_end))
        acc = _ghash_mul_block(acc ^ int.from_bytes(rem, "big"), tables)
    return acc


def _gctr_96iv(rk: tuple[int, ...], iv12: bytes, start_ctr: int, src: bytes) -> bytes:
    if not src:
        return b""
    iv0, iv1, iv2 = struct.unpack(">3I", iv12)
    out = bytearray(len(src))
    n = len(src)
    ctr = start_ctr & 0xFFFFFFFF
    full_end = (n // 16) * 16
    for off in range(0, full_end, 16):
        ks = _aes256_encrypt_words(rk, iv0, iv1, iv2, ctr)
        ctr = (ctr + 1) & 0xFFFFFFFF
        out[off : off + 16] = (int.from_bytes(src[off : off + 16], "big") ^ int.from_bytes(ks, "big")).to_bytes(16, "big")
    if full_end < n:
        ks = _aes256_encrypt_words(rk, iv0, iv1, iv2, ctr)
        for idx in range(n - full_end):
            out[full_end + idx] = src[full_end + idx] ^ ks[idx]
    return bytes(out)


def _compute_gcm_tag(rk: tuple[int, ...], iv: bytes, aad: bytes, ciphertext: bytes) -> bytes:
    h_int = int.from_bytes(_aes256_encrypt_words(rk, 0, 0, 0, 0), "big")
    tables = _build_ghash_byte_tables(h_int)
    acc = 0
    if aad:
        acc = _ghash_update_bytes(acc, aad, tables)
    if ciphertext:
        acc = _ghash_update_bytes(acc, ciphertext, tables)
    acc = _ghash_update_bytes(acc, struct.pack(">QQ", len(aad) * 8, len(ciphertext) * 8), tables)
    iv0, iv1, iv2 = struct.unpack(">3I", iv)
    j0_mask = int.from_bytes(_aes256_encrypt_words(rk, iv0, iv1, iv2, 1), "big")
    return (acc ^ j0_mask).to_bytes(16, "big")


def aes256_gcm_encrypt(key: bytes, iv: bytes, plaintext: bytes, aad: bytes = b"") -> bytes:
    """Encrypt with AES-256-GCM (96-bit IV, 128-bit tag), returning `ciphertext || tag`."""
    if len(key) != 32:
        raise ValueError(f"AES-256-GCM requires a 32-byte key, got {len(key)}")
    if len(iv) != 12:
        raise ValueError(f"AES-256-GCM requires a 12-byte (96-bit) IV, got {len(iv)}")
    if len(plaintext) > _MAX_GCM_PLAINTEXT_BYTES:
        raise ValueError("AES-256-GCM plaintext exceeds NIST SP 800-38D 2^39-256 bit limit")
    rk = _aes256_expand_key(key)
    ciphertext = _gctr_96iv(rk, iv, 2, plaintext)
    return ciphertext + _compute_gcm_tag(rk, iv, aad, ciphertext)


def aes256_gcm_decrypt(key: bytes, iv: bytes, ct_and_tag: bytes, aad: bytes = b"") -> bytes:
    """Authenticate and decrypt `ciphertext || tag (16B)` with constant-time tag verification."""
    if len(key) != 32:
        raise ValueError(f"AES-256-GCM requires a 32-byte key, got {len(key)}")
    if len(iv) != 12:
        raise ValueError(f"AES-256-GCM requires a 12-byte (96-bit) IV, got {len(iv)}")
    if len(ct_and_tag) < 16:
        raise ValueError("AES-256-GCM input shorter than 16-byte authentication tag")
    ct_len = len(ct_and_tag) - 16
    if ct_len > _MAX_GCM_PLAINTEXT_BYTES:
        raise ValueError("AES-256-GCM ciphertext exceeds NIST SP 800-38D 2^39-256 bit limit")
    ciphertext, received_tag = ct_and_tag[:ct_len], ct_and_tag[ct_len:]
    rk = _aes256_expand_key(key)
    expected_tag = _compute_gcm_tag(rk, iv, aad, ciphertext)
    if not hmac.compare_digest(received_tag, expected_tag):
        raise ValueError("AES-256-GCM authentication tag mismatch")
    return _gctr_96iv(rk, iv, 2, ciphertext)


def run_nist_kat_selftest() -> bool:
    """Mandatory startup Known-Answer Self-Test against FIPS 197 & NIST SP 800-38D vectors."""
    fips_key = bytes.fromhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
    fips_pt = bytes.fromhex("00112233445566778899aabbccddeeff")
    if _aes256_encrypt_block(_aes256_expand_key(fips_key), fips_pt) != bytes.fromhex("8ea2b7ca516745bfeafc49904b496089"):
        raise RuntimeError("KAT failure: FIPS 197 Appendix C.3 AES-256 block vector mismatch")

    vectors = (
        ("00" * 32, "00" * 12, "", "", "", "530f8afbc74536b9a963b4f1c4cb738b"),
        ("00" * 32, "00" * 12, "", "00" * 16, "cea7403d4d606b6e074ec5d3baf39d18", "d0d1c8a799996bf0265b98b5d48ab919"),
        (
            "feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308",
            "cafebabefacedbaddecaf888",
            "",
            "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72"
            "1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b391aafd255",
            "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa"
            "8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662898015ad",
            "b094dac5d93471bdec1a502270e3cc6c",
        ),
        (
            "feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308",
            "cafebabefacedbaddecaf888",
            "feedfacedeadbeeffeedfacedeadbeefabaddad2",
            "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72"
            "1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39",
            "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa"
            "8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662",
            "76fc6ece0f4e1768cddf8853bb2d551b",
        ),
    )

    for idx, (k_hex, iv_hex, aad_hex, pt_hex, ct_hex, tag_hex) in enumerate(vectors):
        key, iv, aad, pt = bytes.fromhex(k_hex), bytes.fromhex(iv_hex), bytes.fromhex(aad_hex), bytes.fromhex(pt_hex)
        expected = bytes.fromhex(ct_hex + tag_hex)
        got = aes256_gcm_encrypt(key, iv, pt, aad)
        if got != expected:
            raise RuntimeError(f"KAT failure: NIST SP 800-38D vector #{idx} encryption mismatch")
        if aes256_gcm_decrypt(key, iv, got, aad) != pt:
            raise RuntimeError(f"KAT failure: NIST SP 800-38D vector #{idx} decryption mismatch")

        bad_tag = bytearray(got)
        bad_tag[-1] ^= 0x01
        for bad_ct, bad_aad, reason in ((bytes(bad_tag), aad, "tampered tag"), (got, aad + b"\x00", "tampered AAD")):
            try:
                aes256_gcm_decrypt(key, iv, bad_ct, bad_aad)
            except ValueError:
                pass
            else:
                raise RuntimeError(f"KAT failure: {reason} accepted on vector #{idx}")
    return True


_KAT_OK = run_nist_kat_selftest()


def escape_html_entities(raw: str) -> str:
    """Escape `&`, `<`, `>`, `"`, and `'` FIRST so raw HTML/scripts become inert text."""
    return raw.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;").replace("'", "&#x27;")


def _unescape_single_layer(escaped: str) -> str:
    return escaped.replace("&#x27;", "'").replace("&quot;", '"').replace("&gt;", ">").replace("&lt;", "<").replace("&amp;", "&")


def _validate_safe_href(escaped_target: str) -> str | None:
    """Allow only `http://`, `https://`, and `mailto:` destinations; reject all other schemes."""
    raw = _unescape_single_layer(escaped_target.strip())
    if raw:
        m_title = re.match(r'^(\S+)\s+(?:"[^"]*"|\'[^\']*\')$', raw)
        if m_title:
            raw = m_title.group(1)
    if not raw or any(ord(ch) <= 0x20 or ord(ch) == 0x7F or ch in '<>"\'`' for ch in raw):
        return None
    try:
        parts = urllib.parse.urlsplit(raw)
    except ValueError:
        return None
    scheme = parts.scheme.lower()
    if scheme in ("http", "https"):
        if not parts.netloc:
            return None
    elif scheme == "mailto":
        if not parts.path or parts.netloc:
            return None
    else:
        return None
    return escape_html_entities(raw)


_INLINE_CODE_RE = re.compile(r"(`+)([^`]+?)\1")
_IMAGE_RE = re.compile(r"!\[([^\]]*)\]\(((?:[^()\n]|\([^()\n]*\))+)\)")
_LINK_RE = re.compile(r"\[([^\]]+)\]\(((?:[^()\n]|\([^()\n]*\))+)\)")
_AUTOLINK_RE = re.compile(r"&lt;((?:https?://|mailto:)[^&\s]+(?:&amp;[^&\s]+)*)&gt;", re.IGNORECASE)
_BOLD_ITALIC_RE = re.compile(r"\*\*\*(.+?)\*\*\*")
_BOLD_STAR_RE = re.compile(r"\*\*(.+?)\*\*")
_BOLD_UNDER_RE = re.compile(r"(?<![A-Za-z0-9])__(.+?)__(?![A-Za-z0-9])")
_ITALIC_STAR_RE = re.compile(r"(?<!\*)\*([^*\n]+?)\*(?!\*)")
_ITALIC_UNDER_RE = re.compile(r"(?<![A-Za-z0-9_])_([^_\n]+?)_(?![A-Za-z0-9_])")
_STRIKE_RE = re.compile(r"~~(.+?)~~")

_FENCE_OPEN_RE = re.compile(r"^ {0,3}(`{3,}|~{3,})([^\n]*)$")
_HEADING_RE = re.compile(r"^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+[ \t]*)?$")
_HR_RE = re.compile(r"^ {0,3}(?:-\s*-\s*-[-\s]*|\*\s*\*\s*\*[\*\s]*|_\s*_\s*_[_\s]*)$")
_BLOCKQUOTE_RE = re.compile(r"^ {0,3}&gt; ?(.*)$")
_UL_ITEM_RE = re.compile(r"^( {0,3})[-*+][ \t]+(.*)$")
_OL_ITEM_RE = re.compile(r"^( {0,3})(\d{1,9})[.)][ \t]+(.*)$")
_TASK_BOX_RE = re.compile(r"^\[([ xX])\][ \t]+(.*)$")
_SAFE_LANG_RE = re.compile(r"^[A-Za-z0-9_+-]{1,32}$")


def _apply_emphasis(s: str) -> str:
    s = _BOLD_ITALIC_RE.sub(r"<strong><em>\1</em></strong>", s)
    s = _BOLD_STAR_RE.sub(r"<strong>\1</strong>", s)
    s = _BOLD_UNDER_RE.sub(r"<strong>\1</strong>", s)
    s = _STRIKE_RE.sub(r"<del>\1</del>", s)
    s = _ITALIC_STAR_RE.sub(r"<em>\1</em>", s)
    return _ITALIC_UNDER_RE.sub(r"<em>\1</em>", s)


def _format_inline_escaped(escaped_line: str, token_seed: str) -> str:
    """Render inline GFM spans on text whose HTML special chars are already entity-escaped."""
    stash: list[str] = []

    def put_token(html_fragment: str) -> str:
        idx = len(stash)
        stash.append(html_fragment)
        return f"\x01{token_seed}:{idx}\x02"

    def repl_code(m: re.Match[str]) -> str:
        inner = m.group(2)
        if len(inner) >= 2 and inner.startswith(" ") and inner.endswith(" ") and inner.strip():
            inner = inner[1:-1]
        return put_token(f"<code>{inner}</code>")

    def repl_img(m: re.Match[str]) -> str:
        safe_href = _validate_safe_href(m.group(2))
        if safe_href is None:
            return put_token(m.group(0))
        label = m.group(1).strip() or safe_href
        return put_token(f'<a href="{safe_href}" class="external-image-link" rel="noopener noreferrer">[Image: {label}]</a>')

    def repl_link(m: re.Match[str]) -> str:
        safe_href = _validate_safe_href(m.group(2))
        if safe_href is None:
            return put_token(m.group(0))
        return put_token(f'<a href="{safe_href}" rel="noopener noreferrer">{_apply_emphasis(m.group(1))}</a>')

    def repl_autolink(m: re.Match[str]) -> str:
        safe_href = _validate_safe_href(m.group(1))
        if safe_href is None:
            return put_token(m.group(0))
        return put_token(f'<a href="{safe_href}" rel="noopener noreferrer">{safe_href}</a>')

    work = _INLINE_CODE_RE.sub(repl_code, escaped_line)
    work = _IMAGE_RE.sub(repl_img, work)
    work = _LINK_RE.sub(repl_link, work)
    work = _AUTOLINK_RE.sub(repl_autolink, work)
    work = _apply_emphasis(work)
    for idx in range(len(stash) - 1, -1, -1):
        work = work.replace(f"\x01{token_seed}:{idx}\x02", stash[idx])
    return work


def _split_table_row(escaped_row: str) -> list[str]:
    stripped = escaped_row.strip()
    if stripped.startswith("|"):
        stripped = stripped[1:]
    if stripped.endswith("|") and not stripped.endswith(r"\|"):
        stripped = stripped[:-1]
    cells: list[str] = []
    cur: list[str] = []
    i, n = 0, len(stripped)
    while i < n:
        if stripped[i] == "\\" and i + 1 < n and stripped[i + 1] == "|":
            cur.append("|")
            i += 2
        elif stripped[i] == "|":
            cells.append("".join(cur).strip())
            cur = []
            i += 1
        else:
            cur.append(stripped[i])
            i += 1
    cells.append("".join(cur).strip())
    return cells


def _parse_table_delimiter(escaped_line: str) -> list[str | None] | None:
    s = escaped_line.strip()
    if "|" not in s:
        return None
    cells = _split_table_row(s)
    if not cells:
        return None
    aligns: list[str | None] = []
    for cell in cells:
        c = cell.strip()
        if not re.match(r"^:?-+:?$", c):
            return None
        left, right = c.startswith(":"), c.endswith(":")
        aligns.append("center" if (left and right) else ("right" if right else ("left" if left else None)))
    return aligns


def _is_block_starter(lines: list[str], idx: int) -> bool:
    line = lines[idx]
    if not line.strip():
        return True
    if _FENCE_OPEN_RE.match(line) or _HEADING_RE.match(line) or _HR_RE.match(line):
        return True
    if _BLOCKQUOTE_RE.match(line) or _UL_ITEM_RE.match(line) or _OL_ITEM_RE.match(line):
        return True
    return "|" in line and idx + 1 < len(lines) and _parse_table_delimiter(lines[idx + 1]) is not None


def render_escaped_gfm_blocks(escaped_text: str, token_seed: str) -> tuple[str, str | None]:
    """Parse already-HTML-escaped text into semantic GFM HTML blocks + optional first heading."""
    lines = escaped_text.split("\n")
    out: list[str] = []
    first_heading: str | None = None
    i, n = 0, len(lines)

    while i < n:
        line = lines[i]
        if not line.strip():
            i += 1
            continue

        m_fence = _FENCE_OPEN_RE.match(line)
        if m_fence:
            fence_seq = m_fence.group(1)
            info = m_fence.group(2).strip().split()[0] if m_fence.group(2).strip() else ""
            safe_lang = info.lower() if _SAFE_LANG_RE.match(info) else ""
            i += 1
            code_lines: list[str] = []
            close_re = re.compile(rf"^ {{0,3}}{re.escape(fence_seq[0])}{{{len(fence_seq)},}}[ \t]*$")
            while i < n and not close_re.match(lines[i]):
                code_lines.append(lines[i])
                i += 1
            if i < n:
                i += 1
            code_body = "\n".join(code_lines)
            if safe_lang:
                out.append(f'<pre class="code-block" data-lang="{safe_lang}"><code class="language-{safe_lang}">{code_body}</code></pre>')
            else:
                out.append(f'<pre class="code-block"><code>{code_body}</code></pre>')
            continue

        m_head = _HEADING_RE.match(line)
        if m_head:
            level = len(m_head.group(1))
            raw_title = (m_head.group(2) or "").strip()
            if first_heading is None and raw_title:
                first_heading = re.sub(r"[*_`~]+", "", raw_title).strip() or None
            out.append(f"<h{level}>{_format_inline_escaped(raw_title, token_seed)}</h{level}>")
            i += 1
            continue

        if _HR_RE.match(line):
            out.append("<hr>")
            i += 1
            continue

        if "|" in line and i + 1 < n:
            aligns = _parse_table_delimiter(lines[i + 1])
            if aligns is not None:
                headers = _split_table_row(line)
                col_count = len(aligns)
                i += 2
                align_attrs = [f' class="align-{aligns[c]}"' if aligns[c] else "" for c in range(col_count)]
                thead_cells = [
                    f"<th{align_attrs[c]}>"
                    f"{_format_inline_escaped(headers[c] if c < len(headers) else '', token_seed)}</th>"
                    for c in range(col_count)
                ]
                tbody_rows: list[str] = []
                while i < n and lines[i].strip() and "|" in lines[i]:
                    if _FENCE_OPEN_RE.match(lines[i]) or _HEADING_RE.match(lines[i]) or _HR_RE.match(lines[i]):
                        break
                    row_cells = _split_table_row(lines[i])
                    tds = [
                        f"<td{align_attrs[c]}>"
                        f"{_format_inline_escaped(row_cells[c] if c < len(row_cells) else '', token_seed)}</td>"
                        for c in range(col_count)
                    ]
                    tbody_rows.append(f"<tr>{''.join(tds)}</tr>")
                    i += 1
                tbody_html = f"<tbody>{''.join(tbody_rows)}</tbody>" if tbody_rows else ""
                out.append(f'<div class="table-wrap"><table><thead><tr>{"".join(thead_cells)}</tr></thead>{tbody_html}</table></div>')
                continue

        if _BLOCKQUOTE_RE.match(line):
            bq_lines: list[str] = []
            while i < n:
                m_bq = _BLOCKQUOTE_RE.match(lines[i])
                if not m_bq:
                    break
                bq_lines.append(m_bq.group(1))
                i += 1
            inner_html, inner_h = render_escaped_gfm_blocks("\n".join(bq_lines), token_seed)
            if first_heading is None and inner_h is not None:
                first_heading = inner_h
            out.append(f"<blockquote>{inner_html}</blockquote>")
            continue

        if _UL_ITEM_RE.match(line):
            items: list[str] = []
            has_tasks = False
            while i < n:
                m_item = _UL_ITEM_RE.match(lines[i])
                if not m_item:
                    break
                item_body = m_item.group(2)
                m_task = _TASK_BOX_RE.match(item_body)
                if m_task:
                    has_tasks = True
                    checked = " checked" if m_task.group(1).lower() == "x" else ""
                    items.append(
                        f'<li class="task-list-item"><input type="checkbox"{checked} disabled> '
                        f"{_format_inline_escaped(m_task.group(2), token_seed)}</li>"
                    )
                else:
                    items.append(f"<li>{_format_inline_escaped(item_body, token_seed)}</li>")
                i += 1
            ul_attr = ' class="task-list"' if has_tasks else ""
            out.append(f"<ul{ul_attr}>{''.join(items)}</ul>")
            continue

        m_ol = _OL_ITEM_RE.match(line)
        if m_ol:
            start_num = int(m_ol.group(2))
            items = []
            while i < n:
                m_item = _OL_ITEM_RE.match(lines[i])
                if not m_item:
                    break
                items.append(f"<li>{_format_inline_escaped(m_item.group(3), token_seed)}</li>")
                i += 1
            ol_attr = f' start="{start_num}"' if start_num != 1 else ""
            out.append(f"<ol{ol_attr}>{''.join(items)}</ol>")
            continue

        para_parts: list[str] = []
        while i < n and not _is_block_starter(lines, i):
            cur_line = lines[i]
            if cur_line.endswith("  "):
                para_parts.append(_format_inline_escaped(cur_line.rstrip(" "), token_seed) + "<br>")
            elif cur_line.endswith("\\"):
                para_parts.append(_format_inline_escaped(cur_line[:-1], token_seed) + "<br>")
            else:
                para_parts.append(_format_inline_escaped(cur_line.strip(), token_seed))
            i += 1
        out.append(f"<p>{chr(10).join(para_parts).replace('<br>' + chr(10), '<br>')}</p>")

    return "\n".join(out), first_heading


_BRIEF_DARK_TOKENS = (
    "color-scheme: dark; --bg: #0f1217; --surface: #171c24; --fg: #e7ebf3; "
    "--muted: #98a3b5; --border: #28303d; --accent: #6da8ff; --code-bg: #161b22; "
    "--banner-bg: #29200b; --banner-border: #856418; --banner-fg: #f3d78d;"
)

OFFLINE_BRIEF_CSS = f"""
:root {{
  color-scheme: light; --bg: #ffffff; --surface: #f7f8fa; --fg: #14171f;
  --muted: #596273; --border: #dfe3eb; --accent: #0f5bd8; --code-bg: #f3f5f8;
  --banner-bg: #fff8e6; --banner-border: #e0b44c; --banner-fg: #5c4200;
}}
:root[data-theme="dark"] {{ {_BRIEF_DARK_TOKENS} }}
@media (prefers-color-scheme: dark) {{ :root[data-theme="auto"] {{ {_BRIEF_DARK_TOKENS} }} }}
*, *::before, *::after {{ box-sizing: border-box; }}
html, body {{
  margin: 0; padding: 0; background: var(--bg); color: var(--fg);
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif;
  font-size: 16px; line-height: 1.65; -webkit-font-smoothing: antialiased;
}}
main.brief-container {{ max-width: 48rem; margin: 0 auto; padding: 2.25rem 1.5rem 3.5rem; }}
h1, h2, h3, h4, h5, h6 {{ margin: 1.6em 0 0.6em; line-height: 1.28; font-weight: 650; letter-spacing: -0.015em; }}
h1 {{ font-size: 1.875rem; margin-top: 0; }}
h2 {{ font-size: 1.425rem; border-bottom: 1px solid var(--border); padding-bottom: 0.3em; }}
h3 {{ font-size: 1.175rem; }}
p, ul, ol, blockquote, pre, .table-wrap {{ margin: 0 0 1rem; }}
ul, ol {{ padding-left: 1.5rem; }}
ul.task-list {{ list-style: none; padding-left: 0.25rem; }}
li.task-list-item {{ display: flex; align-items: baseline; gap: 0.5rem; }}
li.task-list-item input[type="checkbox"] {{ margin: 0; }}
a {{ color: var(--accent); text-decoration: underline; text-underline-offset: 2px; }}
code {{
  font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", monospace;
  font-size: 0.875em; background: var(--code-bg); padding: 0.15em 0.35em; border-radius: 4px;
}}
pre.code-block {{ background: var(--code-bg); border: 1px solid var(--border); border-radius: 6px; padding: 0.9rem 1rem; overflow-x: auto; }}
pre.code-block code {{ background: transparent; padding: 0; font-size: 0.85rem; line-height: 1.55; }}
blockquote {{ border-left: 3px solid var(--border); padding: 0.1rem 0 0.1rem 1rem; color: var(--muted); }}
hr {{ border: 0; border-top: 1px solid var(--border); margin: 1.75rem 0; }}
.table-wrap {{ overflow-x: auto; }}
table {{ width: 100%; border-collapse: collapse; font-size: 0.925rem; }}
th, td {{ border: 1px solid var(--border); padding: 0.5rem 0.75rem; text-align: left; }}
th {{ background: var(--surface); font-weight: 600; }}
.align-left {{ text-align: left; }}
.align-center {{ text-align: center; }}
.align-right {{ text-align: right; }}
@media print {{
  :root, :root[data-theme="dark"], :root[data-theme="auto"] {{
    --bg: #ffffff; --surface: #f5f5f5; --fg: #000000; --muted: #333333; --border: #cccccc; --code-bg: #f7f7f7;
  }}
  main.brief-container {{ max-width: none; padding: 0; }}
  pre.code-block, blockquote, table {{ break-inside: avoid; }}
}}
""".strip()


def render_offline_html(content: str, lang: str, theme: str, include_shred_banner: bool) -> str:
    normalized = content.replace("\r\n", "\n").replace("\r", "\n").replace("\x00", "")
    escaped_all = escape_html_entities(normalized)

    norm_lang = (lang or "markdown").strip().lower()
    if norm_lang in ("", "markdown", "md", "text", "txt", "plaintext"):
        body_html, extracted_title = render_escaped_gfm_blocks(escaped_all, os.urandom(8).hex())
        doc_title = extracted_title if extracted_title else "MyNote Offline Brief"
    else:
        safe_lang = norm_lang if _SAFE_LANG_RE.match(norm_lang) else "text"
        body_html = f'<pre class="code-block" data-lang="{safe_lang}"><code class="language-{safe_lang}">{escaped_all}</code></pre>'
        doc_title = f"MyNote {safe_lang.upper()} Brief"

    banner_css = ""
    banner_html = ""
    if include_shred_banner:
        banner_css = (
            "\n.shred-boundary-banner { margin: 0 0 1.75rem; padding: 0.75rem 1rem; "
            "border: 1px solid var(--banner-border); border-radius: 6px; "
            "background: var(--banner-bg); color: var(--banner-fg); font-size: 0.875rem; line-height: 1.5; }"
        )
        banner_html = f'<aside class="shred-boundary-banner" role="note">{escape_html_entities(SHRED_BOUNDARY_NOTICE)}</aside>\n    '

    return (
        "<!DOCTYPE html>\n"
        f'<html lang="en" data-theme="{theme}">\n'
        "<head>\n"
        '  <meta charset="utf-8">\n'
        '  <meta name="viewport" content="width=device-width, initial-scale=1">\n'
        '  <meta name="referrer" content="no-referrer">\n'
        f'  <meta http-equiv="Content-Security-Policy" content="{OFFLINE_HTML_CSP}">\n'
        f"  <title>{doc_title}</title>\n"
        f"  <style>\n{OFFLINE_BRIEF_CSS}{banner_css}\n  </style>\n"
        "</head>\n"
        "<body>\n"
        '  <main class="brief-container">\n'
        f'    {banner_html}<article class="brief-body">\n{body_html}\n    </article>\n'
        "  </main>\n"
        "</body>\n"
        "</html>\n"
    )


_CAPSULE_DARK_TOKENS = (
    "color-scheme: dark; --bg: #0d1015; --card: #161b23; --fg: #e7ebf3; --muted: #98a3b5; "
    "--border: #2a3240; --accent: #4c8dff; --accent-fg: #081120; --err-bg: #2c1416; "
    "--err-border: #7d2d34; --err-fg: #f7b4b8; --banner-bg: #29200b; --banner-border: #856418; --banner-fg: #f3d78d;"
)

CAPSULE_SHELL_CSS = f"""
:root {{
  color-scheme: light; --bg: #f6f7f9; --card: #ffffff; --fg: #14171f; --muted: #5a6374;
  --border: #d8dde6; --accent: #0f5bd8; --accent-fg: #ffffff; --err-bg: #fdf1f1;
  --err-border: #e09494; --err-fg: #8a1c1c; --banner-bg: #fff8e6; --banner-border: #e0b44c; --banner-fg: #5c4200;
}}
:root[data-theme="dark"] {{ {_CAPSULE_DARK_TOKENS} }}
@media (prefers-color-scheme: dark) {{ :root[data-theme="auto"] {{ {_CAPSULE_DARK_TOKENS} }} }}
*, *::before, *::after {{ box-sizing: border-box; }}
html, body {{ margin: 0; padding: 0; height: 100%; background: var(--bg); color: var(--fg); font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif; }}
[hidden] {{ display: none !important; }}
.capsule-shell {{ min-height: 100%; display: flex; flex-direction: column; }}
.unlock-stage {{ margin: auto; width: 100%; max-width: 28rem; padding: 1.5rem; }}
.unlock-card {{ background: var(--card); border: 1px solid var(--border); border-radius: 8px; padding: 1.5rem; }}
.unlock-card h1 {{ margin: 0 0 0.5rem; font-size: 1.2rem; line-height: 1.3; }}
.unlock-meta {{ margin: 0 0 1rem; color: var(--muted); font-size: 0.875rem; line-height: 1.5; }}
.field-row {{ display: flex; gap: 0.5rem; }}
input[type="password"] {{ flex: 1; min-width: 0; padding: 0.55rem 0.75rem; border: 1px solid var(--border); border-radius: 6px; background: var(--bg); color: var(--fg); font-size: 0.95rem; }}
button#capsule-unlock-btn {{ padding: 0.55rem 1rem; border: 0; border-radius: 6px; background: var(--accent); color: var(--accent-fg); font-size: 0.925rem; font-weight: 600; cursor: pointer; }}
button#capsule-unlock-btn:disabled {{ opacity: 0.6; cursor: default; }}
.status-box {{ margin: 0.85rem 0 0; padding: 0.65rem 0.8rem; border: 1px solid var(--err-border); border-radius: 6px; background: var(--err-bg); color: var(--err-fg); font-size: 0.85rem; line-height: 1.45; }}
.viewer-stage {{ flex: 1; display: flex; flex-direction: column; min-height: 100vh; }}
iframe#capsule-frame {{ flex: 1; width: 100%; min-height: 100vh; border: 0; background: #ffffff; }}
""".strip()

CAPSULE_BOOTSTRAP_JS = """
(function () {
  "use strict";
  var unlockStage = document.getElementById("capsule-unlock-stage");
  var viewerStage = document.getElementById("capsule-viewer-stage");
  var passInput = document.getElementById("capsule-passphrase");
  var unlockBtn = document.getElementById("capsule-unlock-btn");
  var statusEl = document.getElementById("capsule-status");
  var payloadEl = document.getElementById("capsule-payload");
  var frame = document.getElementById("capsule-frame");

  function showError(msg) { statusEl.textContent = msg; statusEl.hidden = false; }
  function clearError() { statusEl.textContent = ""; statusEl.hidden = true; }
  function b64ToBytes(b64) {
    var bin = window.atob(b64);
    var out = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }

  if (!window.crypto || !window.crypto.subtle) {
    passInput.disabled = true;
    unlockBtn.disabled = true;
    showError("WebCrypto API (window.crypto.subtle) is unavailable in this browser or restricted WebView. Open this HTML capsule in a modern desktop or mobile browser to decrypt offline.");
    return;
  }

  var envelope;
  try {
    envelope = JSON.parse(payloadEl.textContent || "{}");
  } catch (_err) {
    passInput.disabled = true;
    unlockBtn.disabled = true;
    showError("Capsule envelope metadata is corrupted.");
    return;
  }

  async function unlockCapsule() {
    var passphrase = passInput.value || "";
    if (!passphrase.trim()) {
      showError("Enter a non-empty passphrase to decrypt this capsule.");
      return;
    }
    clearError();
    unlockBtn.disabled = true;
    passInput.disabled = true;
    try {
      var enc = new TextEncoder();
      var dec = new TextDecoder("utf-8", { fatal: true });
      var baseKey = await window.crypto.subtle.importKey("raw", enc.encode(passphrase), "PBKDF2", false, ["deriveKey"]);
      var aesKey = await window.crypto.subtle.deriveKey(
        { name: "PBKDF2", hash: "SHA-256", salt: b64ToBytes(envelope.salt_b64), iterations: envelope.iterations },
        baseKey,
        { name: "AES-GCM", length: 256 },
        false,
        ["decrypt"]
      );
      var plainBuf = await window.crypto.subtle.decrypt(
        { name: "AES-GCM", iv: b64ToBytes(envelope.iv_b64), additionalData: enc.encode("mynote-html-capsule:v1"), tagLength: 128 },
        aesKey,
        b64ToBytes(envelope.ct_b64)
      );
      var plaintextHtml = dec.decode(plainBuf);
      passInput.value = "";
      frame.setAttribute("sandbox", "");
      frame.setAttribute("referrerpolicy", "no-referrer");
      frame.srcdoc = plaintextHtml;
      frame.hidden = false;
      viewerStage.hidden = false;
      unlockStage.hidden = true;
    } catch (_err) {
      passInput.disabled = false;
      unlockBtn.disabled = false;
      passInput.focus();
      showError("Decryption failed. Verify the passphrase and try again.");
    }
  }

  unlockBtn.addEventListener("click", function () { void unlockCapsule(); });
  passInput.addEventListener("keydown", function (ev) {
    if (ev.key === "Enter") { ev.preventDefault(); void unlockCapsule(); }
  });
})();
""".strip()


def build_encrypted_capsule_html(
    content: str,
    lang: str,
    theme: str,
    include_shred_banner: bool,
    passphrase: str,
    iterations: int,
) -> str:
    if not passphrase or not passphrase.strip():
        raise PluginError("export-capsule requires a non-empty passphrase")
    if iterations < MIN_PBKDF2_ITERATIONS or iterations > MAX_PBKDF2_ITERATIONS:
        raise PluginError(f"pbkdf2_iterations ({iterations}) must be within {MIN_PBKDF2_ITERATIONS}..={MAX_PBKDF2_ITERATIONS}")

    inner_html = render_offline_html(content=content, lang=lang, theme=theme, include_shred_banner=include_shred_banner)
    plaintext_bytes = inner_html.encode("utf-8")

    salt = os.urandom(16)
    iv = os.urandom(12)
    derived_key = hashlib.pbkdf2_hmac("sha256", passphrase.encode("utf-8"), salt, iterations, dklen=32)
    ct_and_tag = aes256_gcm_encrypt(derived_key, iv, plaintext_bytes, CAPSULE_AAD)
    if aes256_gcm_decrypt(derived_key, iv, ct_and_tag, CAPSULE_AAD) != plaintext_bytes:
        raise RuntimeError("AES-256-GCM post-encrypt verification failed")

    envelope_json = json.dumps(
        {
            "v": 1,
            "kdf": "PBKDF2-HMAC-SHA256",
            "cipher": "AES-256-GCM",
            "aad": "mynote-html-capsule:v1",
            "iterations": iterations,
            "salt_b64": base64.b64encode(salt).decode("ascii"),
            "iv_b64": base64.b64encode(iv).decode("ascii"),
            "ct_b64": base64.b64encode(ct_and_tag).decode("ascii"),
        },
        separators=(",", ":"),
    ).replace("<", "\\u003c")

    script_body = "\n" + CAPSULE_BOOTSTRAP_JS + "\n"
    script_hash_b64 = base64.b64encode(hashlib.sha256(script_body.encode("utf-8")).digest()).decode("ascii")
    outer_csp = (
        f"connect-src 'none'; img-src data:; font-src 'none'; media-src 'none'; "
        f"object-src 'none'; worker-src 'none'; style-src 'unsafe-inline'; "
        f"script-src 'sha256-{script_hash_b64}'; base-uri 'none'; form-action 'none'"
    )

    banner_css = ""
    banner_html = ""
    if include_shred_banner:
        banner_css = (
            "\n.shred-boundary-banner { margin: 0 0 1rem; padding: 0.65rem 0.85rem; "
            "border: 1px solid var(--banner-border); border-radius: 6px; "
            "background: var(--banner-bg); color: var(--banner-fg); font-size: 0.8125rem; line-height: 1.45; }"
        )
        banner_html = f'<aside class="shred-boundary-banner" role="note">{escape_html_entities(SHRED_BOUNDARY_NOTICE)}</aside>\n        '

    return (
        "<!DOCTYPE html>\n"
        f'<html lang="en" data-theme="{theme}">\n'
        "<head>\n"
        '  <meta charset="utf-8">\n'
        '  <meta name="viewport" content="width=device-width, initial-scale=1">\n'
        '  <meta name="referrer" content="no-referrer">\n'
        f'  <meta http-equiv="Content-Security-Policy" content="{outer_csp}">\n'
        "  <title>Encrypted HTML Capsule</title>\n"
        f"  <style>\n{CAPSULE_SHELL_CSS}{banner_css}\n  </style>\n"
        "</head>\n"
        "<body>\n"
        '  <div class="capsule-shell">\n'
        '    <main id="capsule-unlock-stage" class="unlock-stage">\n'
        '      <section class="unlock-card" aria-labelledby="capsule-heading">\n'
        '        <h1 id="capsule-heading">Encrypted HTML Capsule</h1>\n'
        f'        <p class="unlock-meta">Protected offline with PBKDF2-HMAC-SHA256 ({iterations:,} iterations) and AES-256-GCM.</p>\n'
        f'        {banner_html}<div class="field-row" role="group" aria-label="Unlock capsule">\n'
        '          <input id="capsule-passphrase" name="passphrase" type="password" autocomplete="off" placeholder="Enter passphrase" aria-label="Passphrase">\n'
        '          <button id="capsule-unlock-btn" type="button">Unlock</button>\n'
        "        </div>\n"
        '        <p id="capsule-status" class="status-box" role="alert" aria-live="polite" hidden></p>\n'
        "      </section>\n"
        "    </main>\n"
        '    <section id="capsule-viewer-stage" class="viewer-stage" hidden>\n'
        '      <iframe id="capsule-frame" sandbox="" referrerpolicy="no-referrer" title="Decrypted Offline Brief" hidden></iframe>\n'
        "    </section>\n"
        "  </div>\n"
        f'  <script id="capsule-payload" type="application/json">{envelope_json}</script>\n'
        f"  <script>{script_body}</script>\n"
        "</body>\n"
        "</html>\n"
    )


def _has_dotdot_segment(raw_path: str) -> bool:
    return any(part == ".." for part in re.split(r"[/\\]", raw_path))


def _is_within_dir(candidate_real: str, forbidden_real: str) -> bool:
    pairs = [(candidate_real, forbidden_real)]
    if sys.platform in ("darwin", "win32"):
        pairs.append((candidate_real.lower(), forbidden_real.lower()))
    for cand, forb in pairs:
        try:
            if os.path.commonpath([cand, forb]) == forb:
                return True
        except ValueError:
            continue
    return False


def _validate_not_forbidden_dir(path_str: str, label: str) -> str:
    if not path_str or any(ord(c) < 0x20 or ord(c) == 0x7F for c in path_str):
        raise PluginError(f"invalid {label}: contains control characters or is empty")
    if _has_dotdot_segment(path_str):
        raise PluginError(f"refusing {label} containing '..' parent traversal: {path_str}")
    expanded = os.path.expanduser(path_str)
    if _has_dotdot_segment(expanded):
        raise PluginError(f"refusing {label} containing '..' traversal: {path_str}")

    real_path = os.path.realpath(os.path.abspath(expanded))
    data_dir_raw = os.environ.get("MYNOTE_DATA_DIR", "").strip()
    if data_dir_raw:
        real_data_dir = os.path.realpath(os.path.abspath(os.path.expanduser(data_dir_raw)))
        if _is_within_dir(real_path, real_data_dir):
            raise PluginError(f"refusing {label} inside MYNOTE_DATA_DIR ('{real_data_dir}'): export outside data directory")

    if _is_within_dir(real_path, REAL_PLUGIN_DIR):
        raise PluginError(f"refusing {label} inside plugin directory ('{REAL_PLUGIN_DIR}')")

    leaf_lower = os.path.basename(real_path).lower()
    if leaf_lower in ("mynote.db", "mynote.db-wal", "mynote.db-shm") or leaf_lower.startswith("mynote-pre-"):
        raise PluginError(f"refusing {label} targeting reserved database filename '{leaf_lower}'")
    return real_path


def _resolve_export_target(action: str, block_id: str | None, args: dict[str, Any]) -> str | None:
    if action == "preview-html":
        return None

    raw_out_dir = args.get("output_dir", "")
    if raw_out_dir is None:
        raw_out_dir = ""
    if not isinstance(raw_out_dir, str):
        raise PluginError("option 'output_dir' must be a string")
    out_dir_clean = raw_out_dir.strip()
    real_out_dir = _validate_not_forbidden_dir(out_dir_clean, "output_dir") if out_dir_clean else None

    has_out_key = "out" in args and args["out"] is not None
    raw_out = args.get("out")
    if has_out_key and not isinstance(raw_out, str):
        raise PluginError("argument 'out' must be a string file path")
    out_str = raw_out.strip() if isinstance(raw_out, str) else ""
    if has_out_key and isinstance(raw_out, str) and raw_out != "" and not out_str:
        raise PluginError("argument 'out' cannot be whitespace-only")

    if out_str:
        if _has_dotdot_segment(out_str):
            raise PluginError(f"refusing 'out' path containing '..' traversal: {out_str}")
        expanded_out = os.path.expanduser(out_str)
        candidate = (
            os.path.join(real_out_dir, expanded_out)
            if (not os.path.isabs(expanded_out) and real_out_dir is not None)
            else os.path.abspath(expanded_out)
        )
    elif real_out_dir is not None:
        safe_id = re.sub(r"[^A-Za-z0-9_-]", "", block_id or "")[:32]
        stem = "mynote-capsule" if action == "export-capsule" else "mynote-brief"
        candidate = os.path.join(real_out_dir, f"{stem}-{safe_id}.html" if safe_id else f"{stem}.html")
    else:
        return None

    if os.path.lexists(candidate):
        if os.path.islink(candidate):
            raise PluginError(f"refusing symlink export target: {candidate}")
        if os.path.isdir(candidate):
            raise PluginError(f"export target is an existing directory, expected file path: {candidate}")

    parent_dir = os.path.dirname(candidate)
    if parent_dir:
        _validate_not_forbidden_dir(parent_dir, "export parent directory")
    real_target = _validate_not_forbidden_dir(candidate, "export path")
    if os.path.isdir(real_target):
        raise PluginError(f"export target resolves to a directory: {real_target}")
    return real_target


def _apply_windows_user_only_dacl(path_str: str) -> None:
    if os.name != "nt":
        return
    import ctypes
    from ctypes import wintypes

    advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)

    class SID_AND_ATTRIBUTES(ctypes.Structure):
        _fields_ = [("Sid", wintypes.LPVOID), ("Attributes", wintypes.DWORD)]

    class TOKEN_USER(ctypes.Structure):
        _fields_ = [("User", SID_AND_ATTRIBUTES)]

    trustee = "OW"
    token = wintypes.HANDLE()
    if advapi32.OpenProcessToken(kernel32.GetCurrentProcess(), 0x0008, ctypes.byref(token)):
        try:
            needed = wintypes.DWORD(0)
            advapi32.GetTokenInformation(token, 1, None, 0, ctypes.byref(needed))
            if needed.value > 0:
                buf = ctypes.create_string_buffer(needed.value)
                if advapi32.GetTokenInformation(token, 1, buf, needed, ctypes.byref(needed)):
                    tu = ctypes.cast(buf, ctypes.POINTER(TOKEN_USER)).contents
                    sid_ptr = wintypes.LPWSTR()
                    if advapi32.ConvertSidToStringSidW(tu.User.Sid, ctypes.byref(sid_ptr)):
                        try:
                            if sid_ptr.value:
                                trustee = sid_ptr.value
                        finally:
                            kernel32.LocalFree(sid_ptr)
        finally:
            kernel32.CloseHandle(token)

    psd = wintypes.LPVOID()
    if not advapi32.ConvertStringSecurityDescriptorToSecurityDescriptorW(wintypes.LPCWSTR(f"D:P(A;;FA;;;{trustee})"), 1, ctypes.byref(psd), None):
        raise OSError(ctypes.get_last_error(), "ConvertStringSecurityDescriptorToSecurityDescriptorW failed")
    try:
        present, dacl, defaulted = wintypes.BOOL(), wintypes.LPVOID(), wintypes.BOOL()
        if not advapi32.GetSecurityDescriptorDacl(psd, ctypes.byref(present), ctypes.byref(dacl), ctypes.byref(defaulted)) or not present.value:
            raise OSError(ctypes.get_last_error(), "GetSecurityDescriptorDacl failed")
        rc = advapi32.SetNamedSecurityInfoW(wintypes.LPCWSTR(path_str), 1, 0x80000004, None, None, dacl, None)
        if rc != 0:
            raise OSError(rc, "SetNamedSecurityInfoW failed")
    finally:
        kernel32.LocalFree(psd)


def write_private_html_file(target_path: str, html_text: str) -> None:
    parent_dir = os.path.dirname(target_path)
    if parent_dir:
        os.makedirs(parent_dir, mode=0o700, exist_ok=True)
        _validate_not_forbidden_dir(parent_dir, "export parent directory")
    if os.path.lexists(target_path) and os.path.islink(target_path):
        raise PluginError(f"refusing to overwrite symlink: {target_path}")

    data = html_text.encode("utf-8")
    fd, tmp_path = tempfile.mkstemp(prefix=".mynote-capsule-", suffix=".tmp", dir=parent_dir or ".")
    try:
        if hasattr(os, "fchmod"):
            os.fchmod(fd, 0o600)
        view = memoryview(data)
        written = 0
        while written < len(data):
            written += os.write(fd, view[written:])
        os.fsync(fd)
    except Exception:
        os.close(fd)
        try:
            os.unlink(tmp_path)
        except OSError:
            pass
        raise
    os.close(fd)

    try:
        if os.name == "nt":
            _apply_windows_user_only_dacl(tmp_path)
        else:
            os.chmod(tmp_path, 0o600)
        os.replace(tmp_path, target_path)
        if os.name == "nt":
            _apply_windows_user_only_dacl(target_path)
        else:
            os.chmod(target_path, 0o600)
    except Exception:
        try:
            if os.path.exists(tmp_path):
                os.unlink(tmp_path)
        except OSError:
            pass
        raise


@dataclass(frozen=True)
class ParsedRequest:
    slot: str
    action: str
    content: str
    lang: str
    block_id: str | None
    theme: str
    include_shred_banner: bool
    target_path: str | None
    passphrase: str | None
    pbkdf2_iterations: int


def _parse_bool_option(val: Any, name: str) -> bool:
    if isinstance(val, bool):
        return val
    if isinstance(val, str) and val.strip().lower() in ("true", "false"):
        return val.strip().lower() == "true"
    raise PluginError(f"option '{name}' must be a boolean ('true' or 'false')")


def _parse_iterations_option(val: Any) -> int:
    if isinstance(val, bool):
        raise PluginError("option 'pbkdf2_iterations' must be an integer in 600000..=2000000")
    if isinstance(val, int):
        n = val
    elif isinstance(val, float) and val.is_integer():
        n = int(val)
    elif isinstance(val, str) and re.match(r"^\s*[+-]?\d+\s*$", val):
        n = int(val.strip())
    else:
        raise PluginError("option 'pbkdf2_iterations' must be an integer in 600000..=2000000")
    if n < MIN_PBKDF2_ITERATIONS or n > MAX_PBKDF2_ITERATIONS:
        raise PluginError(f"option 'pbkdf2_iterations' ({n}) out of range (expected {MIN_PBKDF2_ITERATIONS}..={MAX_PBKDF2_ITERATIONS})")
    return n


def _parse_passphrase_option(val: Any) -> str | None:
    if val is None:
        return None
    if isinstance(val, bool):
        raise PluginError("option 'passphrase' must be a non-empty string")
    if isinstance(val, (int, float)):
        return str(val)
    if isinstance(val, str):
        return val
    raise PluginError("option 'passphrase' must be a string")


def parse_request(raw_json: str) -> ParsedRequest:
    try:
        obj = json.loads(raw_json)
    except json.JSONDecodeError as exc:
        raise PluginError(f"invalid request JSON envelope: {exc}") from exc
    if not isinstance(obj, dict):
        raise PluginError("request envelope must be a JSON object")
    if obj.get("v", 1) != 1:
        raise PluginError(f"unsupported request schema version v={obj.get('v')!r} (expected 1)")

    slot = obj.get("slot", "command")
    if slot not in ("command", "inspector"):
        raise PluginError(f"unsupported slot '{slot}' for html-capsule")
    action = obj.get("action", "")
    if not isinstance(action, str) or action not in ("preview-html", "export-html", "export-capsule"):
        raise PluginError(f"unsupported action '{action}' for html-capsule")
    if slot == "inspector" and action != "preview-html":
        raise PluginError(f"inspector slot only supports 'preview-html', got '{action}'")

    content = obj.get("content", "")
    if not isinstance(content, str):
        raise PluginError("request 'content' must be a UTF-8 string")
    lang = obj.get("lang", "markdown")
    if not isinstance(lang, str):
        raise PluginError("request 'lang' must be a string")
    block_id = obj.get("block_id")
    if block_id is not None and not isinstance(block_id, str):
        raise PluginError("request 'block_id' must be a string when present")

    args = obj.get("args", {})
    if args is None:
        args = {}
    if not isinstance(args, dict):
        raise PluginError("request 'args' must be a JSON object")

    raw_theme = args.get("theme", "auto")
    if not isinstance(raw_theme, str) or raw_theme.strip().lower() not in ALLOWED_THEMES:
        raise PluginError(f"option 'theme' must be one of {ALLOWED_THEMES}, got {raw_theme!r}")

    return ParsedRequest(
        slot=slot,
        action=action,
        content=content,
        lang=lang,
        block_id=block_id,
        theme=raw_theme.strip().lower(),
        include_shred_banner=_parse_bool_option(args.get("include_shred_banner", True), "include_shred_banner"),
        target_path=_resolve_export_target(action, block_id, args),
        passphrase=_parse_passphrase_option(args.get("passphrase")),
        pbkdf2_iterations=_parse_iterations_option(args.get("pbkdf2_iterations", DEFAULT_PBKDF2_ITERATIONS)),
    )


def dispatch(req: ParsedRequest) -> dict[str, Any]:
    if req.action in ("preview-html", "export-html"):
        html_doc = render_offline_html(req.content, req.lang, req.theme, req.include_shred_banner)
        if req.target_path is not None:
            write_private_html_file(req.target_path, html_doc)
            return {"kind": "toast", "level": "success", "message": f"Exported self-contained offline HTML to {req.target_path}"}
        return {"kind": "view", "title": "Self-Contained Offline HTML", "view": {"kind": "code", "lang": "html", "code": html_doc}}

    if req.passphrase is None or not req.passphrase.strip():
        raise PluginError(
            "export-capsule requires a non-empty passphrase "
            "(set 'passphrase' in Desktop Plugin Settings, or configure via "
            "'mynote ext config html-capsule --set-secret passphrase' / '--arg passphrase=...')"
        )
    capsule_doc = build_encrypted_capsule_html(
        req.content, req.lang, req.theme, req.include_shred_banner, req.passphrase, req.pbkdf2_iterations
    )
    if req.target_path is not None:
        write_private_html_file(req.target_path, capsule_doc)
        return {"kind": "toast", "level": "success", "message": f"Exported encrypted WebCrypto HTML capsule to {req.target_path}"}
    return {"kind": "view", "title": "Encrypted WebCrypto HTML Capsule", "view": {"kind": "code", "lang": "html", "code": capsule_doc}}


def main() -> int:
    if not _KAT_OK:
        sys.stderr.write("html-capsule fatal: NIST SP 800-38D AES-256-GCM KAT self-test did not run\n")
        return 1
    try:
        result = dispatch(parse_request(sys.stdin.read()))
    except PluginError as exc:
        sys.stderr.write(f"html-capsule error: {exc}\n")
        sys.stderr.flush()
        return 1
    except Exception as exc:
        sys.stderr.write(f"html-capsule unexpected failure: {exc}\n")
        sys.stderr.flush()
        return 1

    sys.stdout.write(json.dumps(result, ensure_ascii=False) + "\n")
    sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
