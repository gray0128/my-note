#!/usr/bin/env python3
"""Official PicList (`piclist`) Tier-1 Markdown image localizer & health inspector for my-note.

Features:
- Connects directly to PicList HTTP Server (`http://192.168.31.254:36677/upload` by default)
  using RFC 7578 `multipart/form-data` in memory (zero temporary files, zero local image backups).
- Supports PicList `?key=`, `?picbed=`, `?configName=`, `/heartbeat` probing, and automatic
  one-shot retry when PicList returns `{"success": false, "stage": "finalization", "finalizationId": "..."}`.
- Operates strictly on Markdown (`markdown` / `md`) content: downloads external raster images
  (`PNG`, `JPEG`, `WebP`, `GIF`; hard-rejecting `SVG` per `SEC-09`), skips fenced code blocks,
  inline code spans, `skip_domains`, and already-hosted PicList/CDN domains, deduplicates by URL
  and SHA-256 content hash, and rewrites links in place (converting raw HTML `<img src="...">`
  tags into clean CommonMark `![alt](url)` syntax so my-note's sanitized preview renders them inline).
- Persists discovered PicList CDN output hosts (`known_image_hosts`, zero image payloads) inside
  `0600` `MYNOTE_DATA_DIR/plugin_state/piclist.json` so the local Daemon image proxy automatically
  allowlists returned图床 domains.
"""
from __future__ import annotations

from contextlib import contextmanager
from dataclasses import dataclass
import hashlib
import html
import ipaddress
import json
import math
import os
import re
import socket
import sys
import tempfile
import time
from typing import Any, Iterator
import urllib.error
import urllib.parse
import urllib.request
import uuid

fcntl: Any
try:
    import fcntl
except ImportError:
    fcntl = None

msvcrt: Any
try:
    import msvcrt
except ImportError:
    msvcrt = None

PLUGIN_ID = "piclist"
DEFAULT_PICLIST_ENDPOINT = "http://192.168.31.254:36677/upload"
STATE_SCHEMA_V1 = 1
MAX_KNOWN_HOSTS = 128
MAX_IMAGE_BYTES = 20 * 1024 * 1024
MAX_PICLIST_JSON_BYTES = 1024 * 1024
MAX_REDIRECTS = 3

PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
BIDI_CONTROL_CHARS = frozenset(
    chr(cp) for cp in (*range(0x202A, 0x202F), *range(0x2066, 0x206A))
)
MARKDOWN_LANGUAGES = frozenset({"markdown", "md", ""})

BROWSER_USER_AGENT = (
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) "
    "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
)
IMAGE_ACCEPT_HEADER = "image/webp,image/png,image/jpeg,image/gif,*/*;q=0.5"

OPEN_FENCE_RE = re.compile(r"^[ \t]{0,3}(`{3,}|~{3,})(.*)$")
HTML_IMG_TAG_RE = re.compile(r"<img\b[^>]*>", re.IGNORECASE)
HTML_ATTR_RE = re.compile(
    r"""([a-zA-Z_:][-a-zA-Z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))"""
)
REF_DEF_LINE_RE = re.compile(
    r"""^([ \t]{0,3}\[([^\]]+)\]:[ \t]*)(<[^>\r\n]+>|\S+)([ \t]+(?:"[^"\r\n]*"|'[^'\r\n]*'|\([^)\r\n]*\)))?([ \t]*)$"""
)
REF_IMG_USE_RE = re.compile(r"!\[([^\]]*)\](?:\[([^\]]*)\])?")


class PiclistError(Exception):
    pass


class NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


@dataclass(frozen=True)
class PiclistEndpoints:
    upload_url: str
    heartbeat_url: str
    host_only: str
    host_port: str


@dataclass(frozen=True)
class PiclistOptions:
    endpoints: PiclistEndpoints
    server_key: str
    picbed: str
    config_name: str
    auto_upload_paste: bool
    trusted_image_hosts: tuple[str, ...]
    skip_domains: tuple[str, ...]
    download_timeout_sec: int
    max_images_per_run: int
    allow_private_download: bool


@dataclass
class PiclistState:
    known_image_hosts: list[str]
    total_uploaded: int


@dataclass(frozen=True)
class ImageCandidate:
    start: int
    end: int
    line: int
    syntax: str  # "markdown" | "ref_def" | "html_img"
    url: str
    alt: str
    title: str
    ref_prefix: str = ""
    ref_title_part: str = ""
    ref_trailing: str = ""
    use_angle_brackets: bool = False


def scrub_secret(text: str, secret: str) -> str:
    if not text:
        return ""
    out = text
    if secret:
        out = out.replace(secret, "***")
        encoded = urllib.parse.quote(secret, safe="")
        if encoded:
            out = out.replace(encoded, "***")
    return out


def sanitize_inline(raw: str | None, max_chars: int = 160) -> str:
    if not raw:
        return ""
    chars: list[str] = []
    for ch in raw:
        code = ord(ch)
        if ch in ("\r", "\n", "\t"):
            chars.append(" ")
        elif code < 0x20 or code == 0x7F or ch in BIDI_CONTROL_CHARS:
            continue
        else:
            chars.append(ch)
    collapsed = " ".join("".join(chars).split())
    if len(collapsed) > max_chars:
        return collapsed[: max_chars - 3].rstrip() + "..."
    return collapsed


def _format_host_port(hostname: str, port: int | None) -> tuple[str, str]:
    host_lower = hostname.strip().lower().rstrip(".")
    host_bracketed = f"[{host_lower}]" if ":" in host_lower and not host_lower.startswith("[") else host_lower
    if port is not None:
        return host_lower, f"{host_bracketed}:{port}"
    return host_lower, host_bracketed


def normalize_piclist_endpoints(raw_endpoint: str) -> PiclistEndpoints:
    cleaned = raw_endpoint.strip()
    if not cleaned:
        cleaned = DEFAULT_PICLIST_ENDPOINT
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F or ch in BIDI_CONTROL_CHARS for ch in cleaned):
        raise PiclistError("option 'endpoint' contains forbidden control characters")

    parsed = urllib.parse.urlsplit(cleaned)
    scheme = parsed.scheme.lower()
    if scheme not in ("http", "https"):
        raise PiclistError(f"option 'endpoint' must use http:// or https:// (got '{parsed.scheme or 'none'}')")
    if parsed.username or parsed.password:
        raise PiclistError("option 'endpoint' must not embed URL userinfo credentials; use 'server_key' secret option")
    if not parsed.hostname:
        raise PiclistError("option 'endpoint' is missing a valid hostname")
    try:
        port = parsed.port
    except ValueError as exc:
        raise PiclistError(f"option 'endpoint' has an invalid port: {exc}") from exc

    host_only, host_port = _format_host_port(parsed.hostname, port)
    path = parsed.path or "/upload"
    if path == "/":
        path = "/upload"

    if path.rstrip("/").endswith("/upload"):
        prefix = path.rstrip("/")[: -len("/upload")]
        hb_path = f"{prefix}/heartbeat" or "/heartbeat"
    else:
        hb_path = "/heartbeat"

    upload_url = urllib.parse.urlunsplit((scheme, host_port, path, parsed.query, ""))
    heartbeat_url = urllib.parse.urlunsplit((scheme, host_port, hb_path, "", ""))
    return PiclistEndpoints(
        upload_url=upload_url,
        heartbeat_url=heartbeat_url,
        host_only=host_only,
        host_port=host_port,
    )


def parse_host_patterns(raw: Any, key: str) -> tuple[str, ...]:
    if raw is None:
        return ()
    if not isinstance(raw, str):
        raise PiclistError(f"option '{key}' must be a comma-separated string")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F or ch in BIDI_CONTROL_CHARS for ch in raw):
        raise PiclistError(f"option '{key}' contains forbidden control characters")

    out: list[str] = []
    seen: set[str] = set()
    for token in re.split(r"[,\s;]+", raw.strip()):
        item = token.strip().lower().rstrip(".")
        if not item:
            continue
        if "://" in item:
            sp = urllib.parse.urlsplit(item)
            if sp.hostname:
                try:
                    p = sp.port
                except ValueError:
                    p = None
                _, item = _format_host_port(sp.hostname, p)
        item = item.rstrip("/")
        if item and item not in seen:
            seen.add(item)
            out.append(item)
    return tuple(out)


def _parse_bool(raw: Any, key: str, default: bool) -> bool:
    if raw is None:
        return default
    if isinstance(raw, bool):
        return raw
    if isinstance(raw, str):
        low = raw.strip().lower()
        if low in ("true", "1", "yes", "on"):
            return True
        if low in ("false", "0", "no", "off"):
            return False
    raise PiclistError(f"option '{key}' must be a boolean")


def _parse_int_range(raw: Any, key: str, default: int, lo: int, hi: int) -> int:
    if raw is None:
        return default
    if isinstance(raw, bool):
        raise PiclistError(f"option '{key}' must be an integer in {lo}..={hi}")
    if isinstance(raw, int):
        val = raw
    elif isinstance(raw, float) and math.isfinite(raw) and raw.is_integer():
        val = int(raw)
    elif isinstance(raw, str) and re.match(r"^[+-]?\d+$", raw.strip()):
        val = int(raw.strip(), 10)
    else:
        raise PiclistError(f"option '{key}' must be an integer in {lo}..={hi}")
    if val < lo or val > hi:
        raise PiclistError(f"option '{key}' ({val}) out of bounds ({lo}..={hi})")
    return val


def _parse_optional_token(raw: Any, key: str, max_len: int = 128) -> str:
    if raw is None:
        return ""
    if not isinstance(raw, str):
        raise PiclistError(f"option '{key}' must be a string")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F or ch in BIDI_CONTROL_CHARS for ch in raw):
        raise PiclistError(f"option '{key}' contains forbidden control characters")
    val = raw.strip()
    if len(val) > max_len:
        raise PiclistError(f"option '{key}' exceeds {max_len} characters")
    return val


def parse_options(raw_args: Any) -> PiclistOptions:
    if raw_args is None:
        args: dict[str, Any] = {}
    elif isinstance(raw_args, dict):
        args = raw_args
    else:
        raise PiclistError("request 'args' must be a JSON object")

    raw_ep = args.get("endpoint")
    if raw_ep is None:
        ep_str = DEFAULT_PICLIST_ENDPOINT
    elif isinstance(raw_ep, str):
        ep_str = raw_ep
    else:
        raise PiclistError("option 'endpoint' must be a string")

    return PiclistOptions(
        endpoints=normalize_piclist_endpoints(ep_str),
        server_key=_parse_optional_token(args.get("server_key"), "server_key", 256),
        picbed=_parse_optional_token(args.get("picbed"), "picbed", 64),
        config_name=_parse_optional_token(args.get("config_name"), "config_name", 128),
        auto_upload_paste=_parse_bool(args.get("auto_upload_paste"), "auto_upload_paste", True),
        trusted_image_hosts=parse_host_patterns(args.get("trusted_image_hosts"), "trusted_image_hosts"),
        skip_domains=parse_host_patterns(args.get("skip_domains"), "skip_domains"),
        download_timeout_sec=_parse_int_range(
            args.get("download_timeout_sec"), "download_timeout_sec", 15, 2, 25
        ),
        max_images_per_run=_parse_int_range(args.get("max_images_per_run"), "max_images_per_run", 20, 1, 50),
        allow_private_download=_parse_bool(
            args.get("allow_private_download"), "allow_private_download", False
        ),
    )


# ---------------------------------------------------------------------------
# Hardened State Persistence (`MYNOTE_DATA_DIR/plugin_state/piclist.json`, 0600)
# Stores ONLY non-secret `known_image_hosts` & `total_uploaded` counter (ZERO image backups!)
# ---------------------------------------------------------------------------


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
    if not advapi32.ConvertStringSecurityDescriptorToSecurityDescriptorW(
        wintypes.LPCWSTR(f"D:P(A;;FA;;;{trustee})"), 1, ctypes.byref(psd), None
    ):
        raise OSError(ctypes.get_last_error(), "ConvertStringSecurityDescriptorToSecurityDescriptorW failed")
    try:
        present, dacl, defaulted = wintypes.BOOL(), wintypes.LPVOID(), wintypes.BOOL()
        if (
            not advapi32.GetSecurityDescriptorDacl(
                psd, ctypes.byref(present), ctypes.byref(dacl), ctypes.byref(defaulted)
            )
            or not present.value
        ):
            raise OSError(ctypes.get_last_error(), "GetSecurityDescriptorDacl failed")
        rc = advapi32.SetNamedSecurityInfoW(wintypes.LPCWSTR(path_str), 1, 0x80000004, None, None, dacl, None)
        if rc != 0:
            raise OSError(rc, "SetNamedSecurityInfoW failed")
    finally:
        kernel32.LocalFree(psd)


def _resolve_optional_state_paths(environ: dict[str, str]) -> tuple[str, str, str] | None:
    raw_data_dir = environ.get("MYNOTE_DATA_DIR", "").strip()
    if not raw_data_dir or any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in raw_data_dir):
        return None
    base_dir = os.path.abspath(os.path.expanduser(raw_data_dir))
    state_dir = os.path.join(base_dir, "plugin_state")
    state_path = os.path.join(state_dir, "piclist.json")
    lock_path = os.path.join(state_dir, "piclist.lock")
    return state_dir, state_path, lock_path


@contextmanager
def _locked_state_dir(state_dir: str, state_path: str, lock_path: str) -> Iterator[None]:
    if os.path.lexists(state_dir) and os.path.islink(state_dir):
        raise PiclistError(f"refusing symlink plugin_state directory: {state_dir}")
    os.makedirs(state_dir, mode=0o700, exist_ok=True)
    for p in (state_path, lock_path):
        if os.path.lexists(p) and os.path.islink(p):
            raise PiclistError(f"refusing symlink state file: {p}")

    flags = os.O_CREAT | os.O_RDWR | getattr(os, "O_NOFOLLOW", 0)
    lock_fd = os.open(lock_path, flags, 0o600)
    locked = False
    try:
        if hasattr(os, "fchmod"):
            os.fchmod(lock_fd, 0o600)
        if fcntl is not None:
            fcntl.flock(lock_fd, fcntl.LOCK_EX)
            locked = True
        elif msvcrt is not None:
            deadline = time.monotonic() + 5.0
            while True:
                try:
                    os.lseek(lock_fd, 0, os.SEEK_SET)
                    msvcrt.locking(lock_fd, msvcrt.LK_NBLCK, 1)
                    locked = True
                    break
                except OSError:
                    if time.monotonic() >= deadline:
                        raise PiclistError("timed out acquiring piclist state lock")
                    time.sleep(0.005)
        yield
    finally:
        if locked:
            try:
                if fcntl is not None:
                    fcntl.flock(lock_fd, fcntl.LOCK_UN)
                elif msvcrt is not None:
                    os.lseek(lock_fd, 0, os.SEEK_SET)
                    msvcrt.locking(lock_fd, msvcrt.LK_UNLCK, 1)
            except OSError:
                pass
        os.close(lock_fd)


def _dedup_bounded_hosts(raw_hosts: list[Any]) -> list[str]:
    seen: set[str] = set()
    ordered_rev: list[str] = []
    for item in reversed(raw_hosts):
        if isinstance(item, str):
            clean = item.strip().lower().rstrip("./")
            if clean and clean not in seen and len(clean) <= 160:
                seen.add(clean)
                ordered_rev.append(clean)
                if len(ordered_rev) >= MAX_KNOWN_HOSTS:
                    break
    ordered_rev.reverse()
    return ordered_rev


def _read_state_unlocked(state_path: str) -> PiclistState:
    if not os.path.exists(state_path):
        return PiclistState(known_image_hosts=[], total_uploaded=0)
    if os.path.islink(state_path):
        raise PiclistError(f"refusing symlink state file: {state_path}")
    try:
        with open(state_path, "r", encoding="utf-8") as fh:
            raw = json.load(fh)
    except (OSError, json.JSONDecodeError):
        return PiclistState(known_image_hosts=[], total_uploaded=0)
    if not isinstance(raw, dict):
        return PiclistState(known_image_hosts=[], total_uploaded=0)
    raw_hosts = raw.get("known_image_hosts", [])
    hosts = _dedup_bounded_hosts(raw_hosts if isinstance(raw_hosts, list) else [])
    raw_total = raw.get("total_uploaded", 0)
    total = int(raw_total) if isinstance(raw_total, int) and not isinstance(raw_total, bool) and raw_total >= 0 else 0
    return PiclistState(known_image_hosts=hosts, total_uploaded=total)


def _write_state_atomic_unlocked(state_dir: str, state_path: str, state: PiclistState) -> None:
    if os.path.lexists(state_path) and os.path.islink(state_path):
        raise PiclistError(f"refusing to overwrite symlink state file: {state_path}")

    payload_bytes = (
        json.dumps(
            {
                "schema_version": STATE_SCHEMA_V1,
                "known_image_hosts": _dedup_bounded_hosts(state.known_image_hosts),
                "total_uploaded": max(0, int(state.total_uploaded)),
            },
            indent=2,
            ensure_ascii=False,
        )
        + "\n"
    ).encode("utf-8")

    fd, tmp_path = tempfile.mkstemp(prefix=".piclist-", suffix=".tmp", dir=state_dir)
    try:
        if hasattr(os, "fchmod"):
            os.fchmod(fd, 0o600)
        view = memoryview(payload_bytes)
        written = 0
        while written < len(payload_bytes):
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
        os.replace(tmp_path, state_path)
        if os.name == "nt":
            _apply_windows_user_only_dacl(state_path)
        else:
            os.chmod(state_path, 0o600)
    except Exception:
        try:
            if os.path.exists(tmp_path):
                os.unlink(tmp_path)
        except OSError:
            pass
        raise


def load_known_image_hosts(environ: dict[str, str]) -> tuple[str, ...]:
    paths = _resolve_optional_state_paths(environ)
    if paths is None:
        return ()
    state_dir, state_path, lock_path = paths
    if not os.path.exists(state_path):
        return ()
    with _locked_state_dir(state_dir, state_path, lock_path):
        return tuple(_read_state_unlocked(state_path).known_image_hosts)


def record_uploaded_image_hosts(environ: dict[str, str], new_hosts: list[str], uploaded_delta: int) -> None:
    paths = _resolve_optional_state_paths(environ)
    if paths is None or (not new_hosts and uploaded_delta <= 0):
        return
    state_dir, state_path, lock_path = paths
    with _locked_state_dir(state_dir, state_path, lock_path):
        st = _read_state_unlocked(state_path)
        st.known_image_hosts.extend(new_hosts)
        st.known_image_hosts = _dedup_bounded_hosts(st.known_image_hosts)
        st.total_uploaded += max(0, uploaded_delta)
        _write_state_atomic_unlocked(state_dir, state_path, st)


# ---------------------------------------------------------------------------
# Host Matching, Raster Magic-Byte Sniffing & SSRF IP Verification
# ---------------------------------------------------------------------------


def extract_url_host_tokens(raw_url: str) -> tuple[str, str, str] | None:
    """Return `(scheme, host_only, host_port)` for valid `http(s)://` URLs, else `None`."""
    cleaned = raw_url.strip()
    if not cleaned or any(ord(ch) <= 0x1F or ord(ch) == 0x7F for ch in cleaned):
        return None
    try:
        sp = urllib.parse.urlsplit(cleaned)
    except ValueError:
        return None
    scheme = sp.scheme.lower()
    if scheme not in ("http", "https") or not sp.hostname:
        return None
    if sp.username or sp.password:
        return None
    try:
        port = sp.port
    except ValueError:
        return None
    host_only, host_port = _format_host_port(sp.hostname, port)
    return scheme, host_only, host_port


def host_matches_pattern(host_only: str, host_port: str, pattern: str) -> bool:
    pat = pattern.strip().lower().rstrip("./")
    if not pat:
        return False
    if pat.startswith("*."):
        suffix = pat[2:]
        return bool(suffix) and (host_only == suffix or host_only.endswith("." + suffix))
    if ":" in pat and not pat.endswith("]"):
        return host_port == pat
    return host_only == pat or host_port == pat


def is_host_in_patterns(host_only: str, host_port: str, patterns: tuple[str, ...]) -> bool:
    return any(host_matches_pattern(host_only, host_port, pat) for pat in patterns)


def build_trusted_host_patterns(opts: PiclistOptions, known_hosts: tuple[str, ...]) -> tuple[str, ...]:
    merged: list[str] = [opts.endpoints.host_port]
    merged.extend(opts.trusted_image_hosts)
    merged.extend(known_hosts)
    out: list[str] = []
    seen: set[str] = set()
    for item in merged:
        clean = item.strip().lower()
        if clean and clean not in seen:
            seen.add(clean)
            out.append(clean)
    return tuple(out)


def is_svg_bytes(data: bytes) -> bool:
    head = data[:1024].decode("utf-8", errors="ignore").lstrip("\ufeff \t\r\n").lower()
    return (
        head.startswith("<svg")
        or (head.startswith("<?xml") and "<svg" in head)
        or head.startswith("<!doctype svg")
        or "<svg" in head[:256]
    )


def sniff_raster_image(data: bytes) -> tuple[str, str]:
    """Verify raster magic bytes (`SEC-09`) and return `(mime, ext)` or raise `PiclistError`."""
    if not data:
        raise PiclistError("downloaded image payload is empty (0 bytes)")
    if is_svg_bytes(data):
        raise PiclistError("SEC-09 guard: SVG (image/svg+xml) payloads are forbidden")
    if len(data) >= 8 and data[:8] == PNG_MAGIC:
        return "image/png", ".png"
    if len(data) >= 3 and data[:3] == b"\xff\xd8\xff":
        return "image/jpeg", ".jpg"
    if len(data) >= 12 and data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "image/webp", ".webp"
    if len(data) >= 6 and data[:6] in (b"GIF87a", b"GIF89a"):
        return "image/gif", ".gif"
    raise PiclistError("unsupported or non-raster payload (only PNG, JPEG, WebP, and GIF bitmaps are allowed)")


def looks_like_svg_url(raw_url: str) -> bool:
    try:
        path = urllib.parse.urlsplit(raw_url).path.lower()
    except ValueError:
        return False
    return path.endswith((".svg", ".svgz"))


FAKE_IPV4_NET = ipaddress.IPv4Network("198.18.0.0/15")
FAKE_IPV6_NETS = (
    ipaddress.IPv6Network("fc00::/18"),
    ipaddress.IPv6Network("fdfe:dcba:9876::/48"),
)
LOCAL_HOST_SUFFIXES = (".local", ".localhost", ".lan", ".home.arpa", ".internal")


def _parse_canonical_ip(ip_str: str) -> ipaddress.IPv4Address | ipaddress.IPv6Address | None:
    try:
        addr = ipaddress.ip_address(ip_str.split("%", 1)[0])
    except ValueError:
        return None
    if isinstance(addr, ipaddress.IPv6Address) and addr.ipv4_mapped is not None:
        return addr.ipv4_mapped
    return addr


def _is_public_fqdn(host_only: str) -> bool:
    clean = host_only.strip().lower().strip("[]").rstrip(".")
    if not clean or clean == "localhost" or "." not in clean:
        return False
    try:
        ipaddress.ip_address(clean)
        return False
    except ValueError:
        pass
    return not any(clean.endswith(sfx) for sfx in LOCAL_HOST_SUFFIXES)


def _is_fake_ipv4(addr: ipaddress.IPv4Address | ipaddress.IPv6Address) -> bool:
    return isinstance(addr, ipaddress.IPv4Address) and addr in FAKE_IPV4_NET


def _is_fake_ipv6(addr: ipaddress.IPv4Address | ipaddress.IPv6Address) -> bool:
    return (
        isinstance(addr, ipaddress.IPv6Address)
        and addr.ipv4_mapped is None
        and any(addr in net for net in FAKE_IPV6_NETS)
    )


def _is_forbidden_download_ip(ip_str: str) -> bool:
    addr = _parse_canonical_ip(ip_str)
    if addr is None:
        return True
    return (
        addr.is_loopback
        or addr.is_private
        or addr.is_link_local
        or addr.is_multicast
        or addr.is_reserved
        or addr.is_unspecified
    )


def verify_download_target_ssrf(raw_url: str, allow_private: bool) -> None:
    tokens = extract_url_host_tokens(raw_url)
    if tokens is None:
        raise PiclistError(f"unsupported image URL '{sanitize_inline(raw_url, 80)}'")
    scheme, host_only, _ = tokens
    if allow_private:
        return
    sp = urllib.parse.urlsplit(raw_url)
    port = sp.port or (443 if scheme == "https" else 80)
    try:
        infos = socket.getaddrinfo(host_only.strip("[]"), port, type=socket.SOCK_STREAM)
    except OSError as exc:
        raise PiclistError(f"DNS lookup failed for '{host_only}': {exc}") from exc
    if not infos:
        raise PiclistError(f"DNS lookup returned no addresses for '{host_only}'")

    ip_strs = [str(info[4][0]) for info in infos]
    parsed_addrs = [_parse_canonical_ip(ip_str) for ip_str in ip_strs]
    is_public_fqdn = _is_public_fqdn(host_only)
    has_fake_v4 = is_public_fqdn and any(
        addr is not None and _is_fake_ipv4(addr) for addr in parsed_addrs
    )

    for ip_str, addr in zip(ip_strs, parsed_addrs):
        if addr is not None:
            if is_public_fqdn and _is_fake_ipv4(addr):
                continue
            if has_fake_v4 and _is_fake_ipv6(addr):
                continue
        if _is_forbidden_download_ip(ip_str):
            raise PiclistError(
                f"SSRF guard blocked private/loopback address '{ip_str}' for '{host_only}' "
                "(enable allow_private_download only for trusted LAN image sources)"
            )


# ---------------------------------------------------------------------------
# HTTP Download & PicList Multipart Upload
# ---------------------------------------------------------------------------


def derive_safe_filename(raw_url: str, ext: str, digest_hex: str) -> str:
    try:
        leaf = os.path.basename(urllib.parse.unquote(urllib.parse.urlsplit(raw_url).path))
    except ValueError:
        leaf = ""
    stem, _ = os.path.splitext(leaf)
    clean_stem = re.sub(r"[^A-Za-z0-9._-]+", "-", stem).strip("-._")[:40]
    if not clean_stem:
        clean_stem = f"img-{digest_hex[:10]}"
    return f"{clean_stem}{ext}"


def _read_bounded(resp: Any, max_bytes: int, label: str) -> bytes:
    chunks: list[bytes] = []
    total = 0
    while True:
        chunk = resp.read(65536)
        if not chunk:
            break
        total += len(chunk)
        if total > max_bytes:
            raise PiclistError(f"{label} exceeds {max_bytes // (1024 * 1024)} MiB safety cap")
        chunks.append(chunk)
    return b"".join(chunks)


def download_external_image(raw_url: str, opts: PiclistOptions) -> tuple[bytes, str, str]:
    """Download external image in memory with redirect validation, anti-hotlink fallback, and magic-byte verification."""
    if looks_like_svg_url(raw_url):
        raise PiclistError("SEC-09 guard: skipping .svg vector image URL")

    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirectHandler())
    current_url = raw_url

    for attempt_without_referer in (False, True):
        current_url = raw_url
        try:
            for _hop in range(MAX_REDIRECTS + 1):
                verify_download_target_ssrf(current_url, opts.allow_private_download)
                sp = urllib.parse.urlsplit(current_url)
                origin_referer = f"{sp.scheme}://{sp.netloc}/"
                headers = {
                    "User-Agent": BROWSER_USER_AGENT,
                    "Accept": IMAGE_ACCEPT_HEADER,
                }
                if not attempt_without_referer:
                    headers["Referer"] = origin_referer

                req = urllib.request.Request(current_url, method="GET", headers=headers)
                try:
                    with opener.open(req, timeout=float(opts.download_timeout_sec)) as resp:
                        ctype = (resp.headers.get("Content-Type") or "").lower()
                        if "image/svg" in ctype:
                            raise PiclistError("SEC-09 guard: remote server returned image/svg+xml")
                        raw_bytes = _read_bounded(resp, MAX_IMAGE_BYTES, "external image")
                        mime, ext = sniff_raster_image(raw_bytes)
                        digest_hex = hashlib.sha256(raw_bytes).hexdigest()
                        filename = derive_safe_filename(current_url, ext, digest_hex)
                        return raw_bytes, mime, filename
                except urllib.error.HTTPError as http_err:
                    if http_err.code in (301, 302, 303, 307, 308):
                        loc = http_err.headers.get("Location") if http_err.headers else None
                        http_err.close()
                        if not loc:
                            raise PiclistError(f"HTTP {http_err.code} redirect missing Location header") from None
                        current_url = urllib.parse.urljoin(current_url, loc.strip())
                        if looks_like_svg_url(current_url):
                            raise PiclistError("SEC-09 guard: redirect target is an .svg URL") from None
                        continue
                    code = http_err.code
                    http_err.close()
                    if code == 403 and not attempt_without_referer:
                        # Retry once without Referer for CDNs that block non-empty Referer
                        break
                    raise PiclistError(f"HTTP {code} while downloading image") from None
            else:
                raise PiclistError(f"exceeded {MAX_REDIRECTS} HTTP redirects")
        except urllib.error.URLError as url_err:
            raise PiclistError(f"download failed: {url_err.reason}") from None

    raise PiclistError("HTTP 403 forbidden while downloading image")


def _build_piclist_query_url(base_upload_url: str, extra_params: list[tuple[str, str]]) -> str:
    sp = urllib.parse.urlsplit(base_upload_url)
    existing = urllib.parse.parse_qsl(sp.query, keep_blank_values=True)
    extra_keys = {k for k, _ in extra_params}
    merged = [(k, v) for (k, v) in existing if k not in extra_keys]
    merged.extend((k, v) for (k, v) in extra_params if v != "")
    query_str = urllib.parse.urlencode(merged)
    return urllib.parse.urlunsplit((sp.scheme, sp.netloc, sp.path, query_str, ""))


def build_multipart_form_data(field_name: str, filename: str, mime: str, file_bytes: bytes) -> tuple[str, bytes]:
    boundary = f"----MyNotePicList{uuid.uuid4().hex}"
    safe_name = re.sub(r'["\\\r\n]', "_", filename) or "image.png"
    safe_mime = re.sub(r"[\r\n]", "", mime) or "image/png"
    header = (
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="{field_name}"; filename="{safe_name}"\r\n'
        f"Content-Type: {safe_mime}\r\n\r\n"
    ).encode("utf-8")
    footer = f"\r\n--{boundary}--\r\n".encode("utf-8")
    body = header + file_bytes + footer
    return f"multipart/form-data; boundary={boundary}", body


def _post_piclist_request(url: str, content_type: str, body: bytes, timeout_sec: int, secret: str) -> dict[str, Any]:
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirectHandler())
    req = urllib.request.Request(
        url,
        data=body,
        method="POST",
        headers={
            "Content-Type": content_type,
            "Accept": "application/json",
            "User-Agent": "mynote-piclist/0.1.0",
        },
    )
    try:
        with opener.open(req, timeout=float(timeout_sec)) as resp:
            raw = _read_bounded(resp, MAX_PICLIST_JSON_BYTES, "PicList response")
    except urllib.error.HTTPError as http_err:
        try:
            err_body = http_err.read(4096).decode("utf-8", errors="replace")
        except Exception:
            err_body = ""
        finally:
            http_err.close()
        try:
            parsed_err = json.loads(err_body)
            if isinstance(parsed_err, dict):
                return parsed_err
        except json.JSONDecodeError:
            pass
        detail = sanitize_inline(scrub_secret(err_body, secret), 140)
        suffix = f": {detail}" if detail else ""
        raise PiclistError(f"PicList server returned HTTP {http_err.code}{suffix}") from None
    except (urllib.error.URLError, OSError) as exc:
        msg = scrub_secret(str(getattr(exc, "reason", exc)), secret)
        raise PiclistError(f"cannot reach PicList server ({opts_host_hint(url)}): {msg}") from None

    try:
        parsed = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise PiclistError(f"PicList server emitted invalid JSON: {exc}") from None
    if not isinstance(parsed, dict):
        raise PiclistError("PicList server JSON response is not an object")
    return parsed


def opts_host_hint(url: str) -> str:
    sp = urllib.parse.urlsplit(url)
    return f"{sp.scheme}://{sp.netloc}{sp.path}"


def _extract_piclist_result_url(payload: dict[str, Any], secret: str) -> str | None:
    if payload.get("success") is not True:
        return None
    res = payload.get("result")
    if isinstance(res, list) and res and isinstance(res[0], str):
        candidate = res[0].strip()
    elif isinstance(res, str) and res.strip():
        candidate = res.strip()
    else:
        raise PiclistError("PicList returned success=true without a valid result URL list")
    if extract_url_host_tokens(candidate) is None:
        raise PiclistError(
            f"PicList returned non-HTTP(S) URL '{sanitize_inline(scrub_secret(candidate, secret), 100)}'"
        )
    return candidate


def upload_bytes_to_piclist(image_bytes: bytes, mime: str, filename: str, opts: PiclistOptions) -> str:
    """Upload raster bytes to PicList via RFC 7578 `multipart/form-data`, handling `finalizationId` recovery."""
    sniffed_mime, _ = sniff_raster_image(image_bytes)
    effective_mime = sniffed_mime or mime
    content_type, body = build_multipart_form_data("file", filename, effective_mime, image_bytes)

    params: list[tuple[str, str]] = []
    if opts.server_key:
        params.append(("key", opts.server_key))
    if opts.picbed:
        params.append(("picbed", opts.picbed))
    if opts.config_name:
        params.append(("configName", opts.config_name))
    target_url = _build_piclist_query_url(opts.endpoints.upload_url, params)

    resp_json = _post_piclist_request(
        target_url, content_type, body, opts.download_timeout_sec, opts.server_key
    )
    uploaded_url = _extract_piclist_result_url(resp_json, opts.server_key)
    if uploaded_url is not None:
        return uploaded_url

    # PicList v3+ finalization retry protocol (`?finalizationId=<id>`)
    if resp_json.get("stage") == "finalization":
        fin_id = resp_json.get("finalizationId")
        if isinstance(fin_id, str) and fin_id.strip():
            retry_params: list[tuple[str, str]] = [("finalizationId", fin_id.strip())]
            if opts.server_key:
                retry_params.append(("key", opts.server_key))
            if opts.picbed:
                retry_params.append(("picbed", opts.picbed))
            if opts.config_name:
                retry_params.append(("configName", opts.config_name))
            retry_url = _build_piclist_query_url(opts.endpoints.upload_url, retry_params)
            retry_json = _post_piclist_request(
                retry_url, "application/json", b"{}", opts.download_timeout_sec, opts.server_key
            )
            retried_url = _extract_piclist_result_url(retry_json, opts.server_key)
            if retried_url is not None:
                return retried_url
            resp_json = retry_json

    raw_msg = str(resp_json.get("message") or resp_json.get("error") or "PicList upload failed")
    clean_msg = sanitize_inline(scrub_secret(raw_msg, opts.server_key), 180)
    raise PiclistError(f"PicList upload failed: {clean_msg}")


def probe_piclist_heartbeat(opts: PiclistOptions) -> tuple[bool, str]:
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirectHandler())
    req = urllib.request.Request(
        opts.endpoints.heartbeat_url,
        method="GET",
        headers={"Accept": "application/json", "User-Agent": "mynote-piclist/0.1.0"},
    )
    timeout = min(float(opts.download_timeout_sec), 5.0)
    try:
        with opener.open(req, timeout=timeout) as resp:
            raw = _read_bounded(resp, 65536, "PicList heartbeat")
        parsed = json.loads(raw.decode("utf-8", errors="replace"))
        if isinstance(parsed, dict) and parsed.get("success") is True:
            return True, sanitize_inline(str(parsed.get("result") or "alive"), 64)
        return False, sanitize_inline(str(parsed), 120)
    except Exception as exc:
        return False, sanitize_inline(scrub_secret(str(exc), opts.server_key), 140)


# ---------------------------------------------------------------------------
# CommonMark-Aware Markdown & HTML `<img>` Image Scanner (Skips Code Fences & Spans)
# ---------------------------------------------------------------------------


def _compute_protected_spans(markdown: str) -> list[tuple[int, int]]:
    """Return sorted disjoint `[start, end)` character spans for fenced code blocks and inline code spans."""
    spans: list[tuple[int, int]] = []
    line_Parts = markdown.splitlines(keepends=True)

    offset = 0
    in_fence = False
    fence_char = ""
    fence_len = 0
    fence_start = 0

    non_fenced_segments: list[tuple[int, int]] = []
    seg_start = 0

    for line in line_Parts:
        line_len = len(line)
        stripped_nl = line.rstrip("\r\n")
        if not in_fence:
            m = OPEN_FENCE_RE.match(stripped_nl)
            if m:
                marker, info = m.group(1), m.group(2)
                if marker[0] != "`" or "`" not in info:
                    if offset > seg_start:
                        non_fenced_segments.append((seg_start, offset))
                    in_fence = True
                    fence_char = marker[0]
                    fence_len = len(marker)
                    fence_start = offset
        else:
            m_close = re.match(r"^[ \t]{0,3}(`{3,}|~{3,})[ \t]*$", stripped_nl)
            if m_close and m_close.group(1)[0] == fence_char and len(m_close.group(1)) >= fence_len:
                spans.append((fence_start, offset + line_len))
                in_fence = False
                seg_start = offset + line_len
        offset += line_len

    if in_fence:
        spans.append((fence_start, len(markdown)))
    elif len(markdown) > seg_start:
        non_fenced_segments.append((seg_start, len(markdown)))

    # Scan inline backtick code spans inside non-fenced segments
    for s_start, s_end in non_fenced_segments:
        i = s_start
        while i < s_end:
            ch = markdown[i]
            if ch == "\\":
                i += 2
                continue
            if ch == "`":
                run_start = i
                while i < s_end and markdown[i] == "`":
                    i += 1
                tick_len = i - run_start
                # Find matching closing backtick run of exact length `tick_len`
                j = i
                closed = False
                while j < s_end:
                    if markdown[j] == "`":
                        c_start = j
                        while j < s_end and markdown[j] == "`":
                            j += 1
                        if j - c_start == tick_len:
                            spans.append((run_start, j))
                            i = j
                            closed = True
                            break
                    else:
                        j += 1
                if not closed:
                    i = run_start + tick_len
            else:
                i += 1

    spans.sort()
    return spans


def _build_line_offsets(text: str) -> list[int]:
    offsets = [0]
    for idx, ch in enumerate(text):
        if ch == "\n":
            offsets.append(idx + 1)
    return offsets


def _offset_to_line(line_offsets: list[int], pos: int) -> int:
    lo, hi = 0, len(line_offsets) - 1
    while lo <= hi:
        mid = (lo + hi) // 2
        if line_offsets[mid] <= pos:
            lo = mid + 1
        else:
            hi = mid - 1
    return hi + 1


def _overlaps_protected(start: int, end: int, protected: list[tuple[int, int]]) -> bool:
    lo, hi = 0, len(protected) - 1
    while lo <= hi:
        mid = (lo + hi) // 2
        p_start, p_end = protected[mid]
        if p_end <= start:
            lo = mid + 1
        elif p_start >= end:
            hi = mid - 1
        else:
            return True
    return False


def _parse_inline_md_image_at(text: str, bang_idx: int, limit: int) -> tuple[int, str, str, str, bool] | None:
    """Parse `![alt](dest "optional title")` starting at `bang_idx`.

    Returns `(end_idx, alt, url, title, use_angle_brackets)` or `None`.
    """
    if bang_idx + 4 > limit or text[bang_idx : bang_idx + 2] != "![":
        return None
    if bang_idx > 0 and text[bang_idx - 1] == "\\":
        return None

    # Parse `[alt]` with balanced nested brackets
    i = bang_idx + 2
    bracket_depth = 1
    while i < limit and bracket_depth > 0:
        ch = text[i]
        if ch == "\\":
            i += 2
            continue
        if ch == "\n":
            return None
        if ch == "[":
            bracket_depth += 1
        elif ch == "]":
            bracket_depth -= 1
        i += 1
    if bracket_depth != 0 or i >= limit or text[i] != "(":
        return None

    alt = text[bang_idx + 2 : i - 1]
    i += 1  # skip '('
    while i < limit and text[i] in (" ", "\t"):
        i += 1
    if i >= limit:
        return None

    use_angle = False
    if text[i] == "<":
        use_angle = True
        url_start = i + 1
        close_angle = text.find(">", url_start, limit)
        if close_angle == -1 or "\n" in text[url_start:close_angle]:
            return None
        url = text[url_start:close_angle].strip()
        i = close_angle + 1
    else:
        url_start = i
        paren_depth = 0
        while i < limit:
            ch = text[i]
            if ch in (" ", "\t", "\r", "\n"):
                break
            if ch == "\\":
                i += 2
                continue
            if ch == "(":
                paren_depth += 1
            elif ch == ")":
                if paren_depth == 0:
                    break
                paren_depth -= 1
            i += 1
        url = text[url_start:i]

    if not url:
        return None

    while i < limit and text[i] in (" ", "\t"):
        i += 1
    if i >= limit:
        return None

    title = ""
    if text[i] in ('"', "'"):
        quote_ch = text[i]
        i += 1
        t_start = i
        while i < limit:
            ch = text[i]
            if ch == "\n":
                return None
            if ch == "\\" and i + 1 < limit:
                i += 2
                continue
            if ch == quote_ch:
                title = text[t_start:i]
                i += 1
                break
            i += 1
        else:
            return None
        while i < limit and text[i] in (" ", "\t"):
            i += 1

    if i >= limit or text[i] != ")":
        return None
    return i + 1, alt, url, title, use_angle


def scan_markdown_images(markdown: str) -> list[ImageCandidate]:
    """Scan all Markdown inline images, referenced image definitions, and raw HTML `<img>` tags outside code."""
    protected = _compute_protected_spans(markdown)
    line_offsets = _build_line_offsets(markdown)
    candidates: list[ImageCandidate] = []
    occupied: list[tuple[int, int]] = list(protected)

    # 1. Inline Markdown images `![alt](url "title")`
    n = len(markdown)
    idx = 0
    while idx < n:
        bang = markdown.find("![", idx)
        if bang == -1:
            break
        if _overlaps_protected(bang, bang + 2, protected):
            idx = bang + 2
            continue
        parsed = _parse_inline_md_image_at(markdown, bang, n)
        if parsed is None:
            idx = bang + 2
            continue
        end_idx, alt, url, title, use_angle = parsed
        if _overlaps_protected(bang, end_idx, protected):
            idx = bang + 2
            continue
        candidates.append(
            ImageCandidate(
                start=bang,
                end=end_idx,
                line=_offset_to_line(line_offsets, bang),
                syntax="markdown",
                url=url,
                alt=alt,
                title=title,
                use_angle_brackets=use_angle,
            )
        )
        occupied.append((bang, end_idx))
        idx = end_idx

    occupied.sort()

    # 2. Collect reference image labels `![alt][label]` / `![label][]` / `![label]` outside protected/inline spans
    referenced_image_labels: set[str] = set()
    for m_ref in REF_IMG_USE_RE.finditer(markdown):
        if _overlaps_protected(m_ref.start(), m_ref.end(), occupied):
            continue
        alt_part = m_ref.group(1)
        explicit_label = m_ref.group(2)
        label = explicit_label if explicit_label is not None and explicit_label != "" else alt_part
        norm_label = " ".join(label.split()).casefold()
        if norm_label:
            referenced_image_labels.add(norm_label)

    # 3. Reference definitions `[label]: url "title"` ONLY for labels used by `![...][label]`
    if referenced_image_labels:
        pos = 0
        for raw_line in markdown.splitlines(keepends=True):
            line_end = pos + len(raw_line)
            content_line = raw_line.rstrip("\r\n")
            content_end = pos + len(content_line)
            if not _overlaps_protected(pos, max(pos + 1, content_end), occupied):
                m_def = REF_DEF_LINE_RE.match(content_line)
                if m_def:
                    prefix, raw_label, raw_dest, title_part, trailing = (
                        m_def.group(1),
                        m_def.group(2),
                        m_def.group(3),
                        m_def.group(4) or "",
                        m_def.group(5) or "",
                    )
                    norm_label = " ".join(raw_label.split()).casefold()
                    if norm_label in referenced_image_labels:
                        use_angle = raw_dest.startswith("<") and raw_dest.endswith(">")
                        clean_url = raw_dest[1:-1].strip() if use_angle else raw_dest.strip()
                        candidates.append(
                            ImageCandidate(
                                start=pos,
                                end=content_end,
                                line=_offset_to_line(line_offsets, pos),
                                syntax="ref_def",
                                url=clean_url,
                                alt=raw_label,
                                title=title_part.strip(),
                                ref_prefix=prefix,
                                ref_title_part=title_part,
                                ref_trailing=trailing,
                                use_angle_brackets=use_angle,
                            )
                        )
                        occupied.append((pos, content_end))
                        occupied.sort()
            pos = line_end

    # 4. Raw HTML `<img ... src="..." ...>` tags outside code spans/fences
    for m_html in HTML_IMG_TAG_RE.finditer(markdown):
        h_start, h_end = m_html.start(), m_html.end()
        if _overlaps_protected(h_start, h_end, occupied):
            continue
        tag_text = m_html.group(0)
        attrs: dict[str, str] = {}
        for am in HTML_ATTR_RE.finditer(tag_text):
            k = am.group(1).lower()
            val = am.group(2) if am.group(2) is not None else (am.group(3) if am.group(3) is not None else am.group(4) or "")
            attrs[k] = html.unescape(val).strip()
        src_url = attrs.get("src", "")
        if not src_url:
            continue
        candidates.append(
            ImageCandidate(
                start=h_start,
                end=h_end,
                line=_offset_to_line(line_offsets, h_start),
                syntax="html_img",
                url=src_url,
                alt=attrs.get("alt", ""),
                title=attrs.get("title", ""),
            )
        )

    candidates.sort(key=lambda c: c.start)
    return candidates


def classify_candidate(
    cand: ImageCandidate,
    trusted_patterns: tuple[str, ...],
    skip_patterns: tuple[str, ...],
) -> tuple[str, str]:
    """Return `(status, host_display)` where status is one of:
    - `hosted_trusted`: already hosted on PicList endpoint, `trusted_image_hosts`, or `known_image_hosts`
    - `skipped_domain`: matches `skip_domains`
    - `blocked_svg_or_scheme`: non-HTTP(S) URI (`data:`, `javascript:`, relative path) or `.svg`
    - `external_pending`: eligible external `http(s)://` image ready to download & upload to PicList
    """
    if cand.alt.startswith("Uploading piclist-") and not cand.url.strip():
        return "uploading_placeholder", "-"
    tokens = extract_url_host_tokens(cand.url)
    if tokens is None:
        return "blocked_svg_or_scheme", "-"
    _scheme, host_only, host_port = tokens
    if looks_like_svg_url(cand.url):
        return "blocked_svg_or_scheme", host_port
    if is_host_in_patterns(host_only, host_port, trusted_patterns):
        return "hosted_trusted", host_port
    if is_host_in_patterns(host_only, host_port, skip_patterns):
        return "skipped_domain", host_port
    return "external_pending", host_port


def format_replacement_markdown(cand: ImageCandidate, new_url: str) -> str:
    needs_angle = cand.use_angle_brackets or any(ch in new_url for ch in (" ", "(", ")"))
    dest = f"<{new_url}>" if needs_angle else new_url

    if cand.syntax == "ref_def":
        return f"{cand.ref_prefix}{dest}{cand.ref_title_part}{cand.ref_trailing}"

    safe_alt = cand.alt.replace("\r", " ").replace("\n", " ")
    if cand.syntax == "html_img":
        safe_alt = safe_alt.replace("[", "\\[").replace("]", "\\]")
    clean_title = cand.title.replace("\r", " ").replace("\n", " ").replace('"', '\\"').strip()
    if clean_title:
        return f'![{safe_alt}]({dest} "{clean_title}")'
    return f"![{safe_alt}]({dest})"


# ---------------------------------------------------------------------------
# Plugin Slot Actions (`localize-images`, `inspect-images`, `check-health`)
# ---------------------------------------------------------------------------


def ensure_markdown_lang(lang: str, action: str) -> None:
    norm = lang.strip().lower()
    if norm not in MARKDOWN_LANGUAGES:
        raise PiclistError(
            f"action '{action}' only supports Markdown blocks (lang='markdown' or 'md'), got '{lang}'"
        )


def execute_localize_images(
    content: str,
    lang: str,
    slot: str,
    opts: PiclistOptions,
    environ: dict[str, str],
) -> dict[str, Any]:
    ensure_markdown_lang(lang, "localize-images")
    known_hosts = load_known_image_hosts(environ)
    trusted_patterns = build_trusted_host_patterns(opts, known_hosts)
    candidates = scan_markdown_images(content)

    pending: list[ImageCandidate] = []
    already_hosted = 0
    for cand in candidates:
        status, _ = classify_candidate(cand, trusted_patterns, opts.skip_domains)
        if status == "external_pending":
            pending.append(cand)
        elif status == "hosted_trusted":
            already_hosted += 1

    if not pending:
        if slot == "transform":
            return {"kind": "replace_content", "content": content}
        msg = (
            f"All {already_hosted} image(s) are already hosted on trusted PicList/CDN domains"
            if already_hosted > 0
            else "No external HTTP(S) raster images found in this Markdown block"
        )
        return {"kind": "toast", "level": "info", "message": msg}

    url_map: dict[str, str] = {}
    sha256_map: dict[str, str] = {}
    failures: list[str] = []
    learned_hosts: list[str] = []
    unique_processed = 0
    uploaded_network_calls = 0

    for cand in pending:
        if cand.url in url_map:
            continue
        if unique_processed >= opts.max_images_per_run:
            break
        unique_processed += 1
        try:
            img_bytes, mime, filename = download_external_image(cand.url, opts)
            digest = hashlib.sha256(img_bytes).hexdigest()
            if digest in sha256_map:
                uploaded_url = sha256_map[digest]
            else:
                uploaded_url = upload_bytes_to_piclist(img_bytes, mime, filename, opts)
                uploaded_network_calls += 1
                sha256_map[digest] = uploaded_url
                tokens = extract_url_host_tokens(uploaded_url)
                if tokens is not None:
                    _, _h_only, h_port = tokens
                    learned_hosts.append(h_port)
            url_map[cand.url] = uploaded_url
        except PiclistError as exc:
            failures.append(f"L{cand.line} ({sanitize_inline(cand.url, 48)}): {exc}")

    if not url_map:
        first_err = failures[0] if failures else "no images could be localized"
        raise PiclistError(f"failed localizing {len(failures)} external image(s) — {first_err}")

    record_uploaded_image_hosts(environ, learned_hosts, uploaded_network_calls)

    # Rewrite matched candidates from right to left so character offsets remain exact
    out_parts: list[str] = []
    cursor = 0
    replaced_occurrences = 0
    for cand in candidates:
        new_url = url_map.get(cand.url)
        if new_url is None:
            continue
        out_parts.append(content[cursor : cand.start])
        out_parts.append(format_replacement_markdown(cand, new_url))
        cursor = cand.end
        replaced_occurrences += 1
    out_parts.append(content[cursor:])
    updated_content = "".join(out_parts)

    if replaced_occurrences == 0 or updated_content == content:
        if slot == "transform":
            return {"kind": "replace_content", "content": content}
        return {"kind": "toast", "level": "info", "message": "No Markdown image links changed"}

    return {
        "kind": "replace_content",
        "content": updated_content,
    }


def execute_inspect_images(
    content: str,
    lang: str,
    opts: PiclistOptions,
    environ: dict[str, str],
) -> dict[str, Any]:
    ensure_markdown_lang(lang, "inspect-images")
    known_hosts = load_known_image_hosts(environ)
    trusted_patterns = build_trusted_host_patterns(opts, known_hosts)
    candidates = scan_markdown_images(content)

    rows: list[list[str]] = []
    for cand in candidates:
        status, host_disp = classify_candidate(cand, trusted_patterns, opts.skip_domains)
        label = sanitize_inline(cand.alt, 32) or "(no alt)"
        short_url = sanitize_inline(cand.url, 64)
        rows.append([f"L{cand.line}", cand.syntax, status, host_disp, f"{label} -> {short_url}"])

    if not rows:
        rows.append(["-", "-", "empty", "-", "No Markdown or HTML image references detected"])

    return {
        "kind": "view",
        "title": "Markdown Image Links Audit (PicList)",
        "view": {
            "kind": "table",
            "columns": ["Line", "Syntax", "Status", "Host", "Alt & URL"],
            "rows": rows,
        },
    }


def execute_check_health(opts: PiclistOptions, environ: dict[str, str]) -> dict[str, Any]:
    alive, detail = probe_piclist_heartbeat(opts)
    known_hosts = load_known_image_hosts(environ)
    trusted_patterns = build_trusted_host_patterns(opts, known_hosts)
    return {
        "kind": "view",
        "title": "PicList Server Status",
        "view": {
            "kind": "kv",
            "items": [
                {"key": "status", "value": f"online ({detail})" if alive else f"unreachable ({detail})"},
                {"key": "upload_endpoint", "value": opts.endpoints.upload_url},
                {"key": "heartbeat_url", "value": opts.endpoints.heartbeat_url},
                {"key": "picbed", "value": opts.picbed or "(PicList default)"},
                {"key": "config_name", "value": opts.config_name or "(default)"},
                {"key": "server_key", "value": "configured (OS vault)" if opts.server_key else "not set"},
                {"key": "auto_upload_paste", "value": "true" if opts.auto_upload_paste else "false"},
                {"key": "local_backup", "value": "disabled (zero local image backups)"},
                {"key": "trusted_image_hosts", "value": ", ".join(trusted_patterns) or "(none)"},
                {"key": "skip_domains", "value": ", ".join(opts.skip_domains) or "(none)"},
            ],
        },
    }


def handle_request(req: dict[str, Any], environ: dict[str, str]) -> dict[str, Any]:
    if req.get("v", 1) != 1:
        raise PiclistError(f"unsupported request envelope version v={req.get('v')!r} (expected 1)")

    slot = req.get("slot", "command")
    if slot not in ("transform", "command", "inspector"):
        raise PiclistError(f"unsupported slot '{slot}' for {PLUGIN_ID}")

    action = req.get("action")
    if not isinstance(action, str) or not action:
        raise PiclistError("request 'action' must be a non-empty string")

    content = req.get("content", "")
    if not isinstance(content, str):
        raise PiclistError("request 'content' must be a string")

    lang = req.get("lang", "markdown")
    if not isinstance(lang, str):
        raise PiclistError("request 'lang' must be a string")

    opts = parse_options(req.get("args"))

    if slot == "inspector" and action != "inspect-images":
        raise PiclistError(f"read-only 'inspector' slot cannot execute '{action}'")

    if action == "localize-images":
        if slot not in ("transform", "command"):
            raise PiclistError(f"action 'localize-images' requires 'transform' or 'command' slot, got '{slot}'")
        return execute_localize_images(content, lang, slot, opts, environ)

    if action == "inspect-images":
        return execute_inspect_images(content, lang, opts, environ)

    if action == "check-health":
        if slot != "command":
            raise PiclistError(f"action 'check-health' requires 'command' slot, got '{slot}'")
        return execute_check_health(opts, environ)

    raise PiclistError(f"unknown {PLUGIN_ID} action '{action}'")


def main() -> int:
    environ = dict(os.environ)
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        secret_for_scrub = ""
        try:
            payload = json.loads(line)
            if not isinstance(payload, dict):
                raise PiclistError("worker request line must be a JSON object")
            raw_args = payload.get("args")
            if isinstance(raw_args, dict) and isinstance(raw_args.get("server_key"), str):
                secret_for_scrub = raw_args["server_key"]
            result = handle_request(payload, environ)
            sys.stdout.write(json.dumps(result, ensure_ascii=False) + "\n")
            sys.stdout.flush()
        except Exception as exc:
            err_msg = scrub_secret(str(exc) or exc.__class__.__name__, secret_for_scrub)
            sys.stderr.write(f"{PLUGIN_ID} error: {err_msg}\n")
            sys.stderr.flush()
            sys.stdout.write(json.dumps({"kind": "error", "error": err_msg}, ensure_ascii=False) + "\n")
            sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
