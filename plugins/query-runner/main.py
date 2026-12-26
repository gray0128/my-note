#!/usr/bin/env python3
from __future__ import annotations

import base64
from dataclasses import dataclass
import http.client
import ipaddress
import json
import math
import os
from pathlib import Path
import re
import shutil
import socket
import sqlite3
import ssl
import subprocess
import sys
import threading
import time
from typing import Any
import unicodedata
import urllib.error
import urllib.parse
import urllib.request

ALLOWED_HTTP_METHODS = frozenset({"GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"})
HTTP_VERSION_RE = re.compile(r"^HTTP/\d+(?:\.\d+)?$", re.ASCII)
HEADER_NAME_RE = re.compile(r"^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$", re.ASCII)
HURL_BARE_KEY_CHARS = frozenset("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-.")
HURL_VALUE_ESCAPES = str.maketrans({"\\": "\\\\", "#": "\\#", "{": "\\u{7b}", "}": "\\u{7d}", "\t": "\\t"})
MAX_HURL_HEADER_BYTES = 65536
MAX_HURL_STDERR_BYTES = 16384
SQL_TOKEN_RE = re.compile(
    r"--[^\n]*(?:\n|$)|/\*[\s\S]*?\*/|'(?:''|[^'])*'|\"(?:\"\"|[^\"])*\"|`(?:``|[^`])*`|\[[^\]]*\]|;|[^;'\"`\[/-]+|.",
)

BLOCKED_IPV4_NETWORKS = (
    ipaddress.IPv4Network("0.0.0.0/8"),
    ipaddress.IPv4Network("10.0.0.0/8"),
    ipaddress.IPv4Network("100.64.0.0/10"),
    ipaddress.IPv4Network("127.0.0.0/8"),
    ipaddress.IPv4Network("169.254.0.0/16"),
    ipaddress.IPv4Network("172.16.0.0/12"),
    ipaddress.IPv4Network("192.0.0.0/24"),
    ipaddress.IPv4Network("192.0.2.0/24"),
    ipaddress.IPv4Network("192.168.0.0/16"),
    ipaddress.IPv4Network("198.18.0.0/15"),
    ipaddress.IPv4Network("198.51.100.0/24"),
    ipaddress.IPv4Network("203.0.113.0/24"),
    ipaddress.IPv4Network("224.0.0.0/4"),
    ipaddress.IPv4Network("240.0.0.0/4"),
)

BLOCKED_IPV6_NETWORKS = (
    ipaddress.IPv6Network("::/128"),
    ipaddress.IPv6Network("::1/128"),
    ipaddress.IPv6Network("::/96"),
    ipaddress.IPv6Network("::ffff:0:0/96"),
    ipaddress.IPv6Network("64:ff9b::/96"),
    ipaddress.IPv6Network("64:ff9b:1::/48"),
    ipaddress.IPv6Network("100::/64"),
    ipaddress.IPv6Network("2001::/32"),
    ipaddress.IPv6Network("2001:db8::/32"),
    ipaddress.IPv6Network("2002::/16"),
    ipaddress.IPv6Network("fc00::/7"),
    ipaddress.IPv6Network("fe80::/10"),
    ipaddress.IPv6Network("ff00::/8"),
)

SQLITE_RECURSIVE_CODE = getattr(sqlite3, "SQLITE_RECURSIVE", 33)
READONLY_ALLOWED_PRAGMAS = frozenset(
    {"table_info", "table_xinfo", "table_list", "index_list", "index_info", "index_xinfo", "foreign_key_list"}
)


class RunnerError(Exception):
    pass


@dataclass(frozen=True)
class RunnerOptions:
    allow_private_network: bool
    http_timeout_sec: float
    max_response_bytes: int
    use_hurl_if_available: bool
    bearer_token: str | None
    sql_db_path: str
    max_sql_rows: int


@dataclass(frozen=True)
class ParsedHttpRequest:
    method: str
    url: str
    scheme: str
    hostname: str
    port: int
    headers: list[tuple[str, str]]
    body: str


@dataclass(frozen=True)
class ResolvedTarget:
    family: int
    socktype: int
    proto: int
    sockaddr: tuple[Any, ...]


def scrub_secret(text: str, secret: str | None) -> str:
    if not secret or not text:
        return text
    out = text.replace(secret, "[REDACTED]")
    json_escaped = json.dumps(secret, ensure_ascii=False)[1:-1]
    for variant in (json_escaped, urllib.parse.quote(secret, safe=""), urllib.parse.quote_plus(secret)):
        if variant and variant != secret:
            out = out.replace(variant, "[REDACTED]")
    return out


def _scrub_json_tree(value: Any, secret: str | None) -> Any:
    if not secret:
        return value
    if isinstance(value, str):
        return scrub_secret(value, secret)
    if isinstance(value, list):
        return [_scrub_json_tree(item, secret) for item in value]
    if isinstance(value, dict):
        return {scrub_secret(str(k), secret): _scrub_json_tree(v, secret) for k, v in value.items()}
    return value


def _parse_bool(raw: Any, key: str, default: bool) -> bool:
    if raw is None:
        return default
    if isinstance(raw, bool):
        return raw
    if isinstance(raw, str) and raw.strip().lower() in ("true", "false"):
        return raw.strip().lower() == "true"
    raise RunnerError(f"option '{key}' must be a boolean")


def _parse_float_range(raw: Any, key: str, default: float, lo: float, hi: float) -> float:
    if raw is None:
        return default
    if isinstance(raw, bool):
        raise RunnerError(f"option '{key}' must be a number in {lo}..={hi}")
    try:
        val = float(raw)
    except (TypeError, ValueError) as exc:
        raise RunnerError(f"option '{key}' must be a number in {lo}..={hi}") from exc
    if not math.isfinite(val) or val < lo or val > hi:
        raise RunnerError(f"option '{key}' ({val}) out of bounds ({lo}..={hi})")
    return val


def _parse_int_range(raw: Any, key: str, default: int, lo: int, hi: int) -> int:
    if raw is None:
        return default
    if isinstance(raw, bool):
        raise RunnerError(f"option '{key}' must be an integer in {lo}..={hi}")
    if isinstance(raw, int):
        val = raw
    elif isinstance(raw, float) and math.isfinite(raw) and raw.is_integer():
        val = int(raw)
    elif isinstance(raw, str) and re.match(r"^[+-]?\d+$", raw.strip()):
        val = int(raw.strip(), 10)
    else:
        raise RunnerError(f"option '{key}' must be an integer in {lo}..={hi}")
    if val < lo or val > hi:
        raise RunnerError(f"option '{key}' ({val}) out of bounds ({lo}..={hi})")
    return val


def parse_options(raw_args: Any) -> RunnerOptions:
    args = raw_args if isinstance(raw_args, dict) else {}
    raw_token = args.get("bearer_token")
    if raw_token is None or raw_token == "":
        bearer_token = None
    elif isinstance(raw_token, str):
        if any(ord(c) < 0x20 or ord(c) == 0x7F for c in raw_token):
            raise RunnerError("option 'bearer_token' contains forbidden control characters")
        bearer_token = raw_token
    else:
        raise RunnerError("option 'bearer_token' must be a string")

    raw_db = args.get("sql_db_path")
    if raw_db is None:
        sql_db_path = ":memory:"
    elif isinstance(raw_db, str) and raw_db.strip():
        sql_db_path = ":memory:" if raw_db.strip() == ":memory:" else raw_db
    else:
        raise RunnerError("option 'sql_db_path' must be a non-empty string")

    return RunnerOptions(
        allow_private_network=_parse_bool(args.get("allow_private_network"), "allow_private_network", False),
        http_timeout_sec=_parse_float_range(args.get("http_timeout_sec"), "http_timeout_sec", 10.0, 1.0, 25.0),
        max_response_bytes=_parse_int_range(args.get("max_response_bytes"), "max_response_bytes", 262144, 1024, 1048576),
        use_hurl_if_available=_parse_bool(args.get("use_hurl_if_available"), "use_hurl_if_available", False),
        bearer_token=bearer_token,
        sql_db_path=sql_db_path,
        max_sql_rows=_parse_int_range(args.get("max_sql_rows"), "max_sql_rows", 200, 1, 1000),
    )


def parse_http_block(content: str) -> ParsedHttpRequest:
    lines = content.replace("\r\n", "\n").replace("\r", "\n").split("\n")
    req_idx = next((i for i, ln in enumerate(lines) if ln.strip() and not ln.lstrip().startswith("#")), None)
    if req_idx is None:
        raise RunnerError("HTTP block contains no request line (expected 'METHOD https://...')")

    parts = lines[req_idx].strip().split()
    if len(parts) == 2:
        raw_method, raw_url = parts
    elif len(parts) == 3 and HTTP_VERSION_RE.match(parts[2]):
        raw_method, raw_url, _ = parts
    else:
        raise RunnerError("invalid HTTP request line (expected 'METHOD <URL>')")

    method = raw_method.upper()
    if method not in ALLOWED_HTTP_METHODS:
        raise RunnerError(f"unsupported HTTP method '{raw_method}'")
    if any(ord(c) <= 0x20 or ord(c) == 0x7F for c in raw_url):
        raise RunnerError("HTTP request URL contains forbidden whitespace or control characters")

    try:
        split = urllib.parse.urlsplit(raw_url)
        port = split.port
    except ValueError as exc:
        raise RunnerError(f"invalid HTTP URL: {exc}") from exc

    scheme = split.scheme.lower()
    if scheme not in ("http", "https"):
        raise RunnerError(
            f"unsupported URI scheme '{split.scheme or '<empty>'}' (only http:// and https:// are allowed)"
        )
    if split.username is not None or split.password is not None:
        raise RunnerError("URL userinfo credentials are not permitted in HTTP target URLs")
    if not split.hostname:
        raise RunnerError("HTTP URL is missing a target hostname")

    effective_port = port if port is not None else (443 if scheme == "https" else 80)
    if effective_port < 1 or effective_port > 65535:
        raise RunnerError(f"invalid TCP port {effective_port}")

    headers: list[tuple[str, str]] = []
    body = ""
    for offset, line in enumerate(lines[req_idx + 1 :], start=req_idx + 1):
        if not line.strip():
            body = "\n".join(lines[offset + 1 :])
            break
        if line.lstrip().startswith("#"):
            continue
        if ":" not in line:
            raise RunnerError(f"malformed HTTP header line: '{line}'")
        raw_name, raw_val = line.split(":", 1)
        name, val = raw_name.strip(), raw_val.strip()
        if not name or not HEADER_NAME_RE.match(name):
            raise RunnerError(f"invalid HTTP header name '{name}'")
        if any((ord(c) < 0x20 and c != "\t") or ord(c) == 0x7F for c in val):
            raise RunnerError(f"HTTP header '{name}' contains forbidden control characters")
        headers.append((name, val))

    return ParsedHttpRequest(method, raw_url, scheme, split.hostname, effective_port, headers, body)


def _is_forbidden_ipv4(ip: ipaddress.IPv4Address) -> bool:
    return (
        ip.is_loopback
        or ip.is_private
        or ip.is_link_local
        or ip.is_multicast
        or ip.is_reserved
        or ip.is_unspecified
        or not ip.is_global
        or any(ip in net for net in BLOCKED_IPV4_NETWORKS)
    )


def _is_forbidden_ip(ip: ipaddress.IPv4Address | ipaddress.IPv6Address) -> bool:
    if isinstance(ip, ipaddress.IPv4Address):
        return _is_forbidden_ipv4(ip)
    if ip.ipv4_mapped is not None:
        return True
    if ip.sixtofour is not None and _is_forbidden_ipv4(ip.sixtofour):
        return True
    if ip.teredo is not None and (_is_forbidden_ipv4(ip.teredo[0]) or _is_forbidden_ipv4(ip.teredo[1])):
        return True
    return (
        ip.is_loopback
        or ip.is_private
        or ip.is_link_local
        or ip.is_multicast
        or ip.is_reserved
        or ip.is_unspecified
        or not ip.is_global
        or any(ip in net for net in BLOCKED_IPV6_NETWORKS)
    )


def validate_ip_address(raw_ip: str, allow_private_network: bool) -> ipaddress.IPv4Address | ipaddress.IPv6Address:
    if "%" in raw_ip and not allow_private_network:
        raise RunnerError(f"SSRF guard blocked zone-scoped IP address '{raw_ip}'")
    try:
        ip_obj = ipaddress.ip_address(raw_ip.split("%", 1)[0])
    except ValueError as exc:
        raise RunnerError(f"invalid resolved IP address '{raw_ip}'") from exc
    if not allow_private_network and _is_forbidden_ip(ip_obj):
        raise RunnerError(f"SSRF guard blocked non-public IP address '{raw_ip}'")
    return ip_obj


def validate_hostname(hostname: str, allow_private_network: bool) -> None:
    norm = hostname.rstrip(".").strip().lower()
    if not norm:
        raise RunnerError("HTTP URL hostname cannot be empty")
    if not allow_private_network:
        if norm == "localhost" or norm.endswith(".localhost"):
            raise RunnerError(f"SSRF guard blocked loopback hostname '{hostname}'")
        if "%" in norm:
            raise RunnerError(f"SSRF guard blocked zone-scoped host '{hostname}'")
        try:
            literal_ip = ipaddress.ip_address(norm)
        except ValueError:
            literal_ip = None
        if literal_ip is not None and _is_forbidden_ip(literal_ip):
            raise RunnerError(f"SSRF guard blocked non-public literal IP '{hostname}'")


def resolve_and_validate_targets(hostname: str, port: int, allow_private_network: bool) -> list[ResolvedTarget]:
    validate_hostname(hostname, allow_private_network)
    try:
        infos = socket.getaddrinfo(hostname, port, socket.AF_UNSPEC, socket.SOCK_STREAM)
    except socket.gaierror as exc:
        raise RunnerError(f"DNS resolution failed for '{hostname}': {exc}") from exc
    if not infos:
        raise RunnerError(f"DNS resolution returned no addresses for '{hostname}'")

    targets: list[ResolvedTarget] = []
    seen: set[tuple[int, int, int, tuple[Any, ...]]] = set()
    for family, socktype, proto, _canon, sockaddr in infos:
        if not sockaddr:
            continue
        validate_ip_address(str(sockaddr[0]), allow_private_network)
        key = (family, socktype, proto, sockaddr)
        if key not in seen:
            seen.add(key)
            targets.append(ResolvedTarget(family, socktype, proto, sockaddr))
    if not targets:
        raise RunnerError(f"no usable stream socket addresses resolved for '{hostname}'")
    return targets


def connect_pinned_socket(targets: list[ResolvedTarget], timeout: float, allow_private_network: bool) -> socket.socket:
    last_err: Exception | None = None
    for target in targets:
        validate_ip_address(str(target.sockaddr[0]), allow_private_network)
        sock: socket.socket | None = None
        try:
            sock = socket.socket(target.family, target.socktype, target.proto)
            sock.settimeout(timeout)
            sock.connect(target.sockaddr)
            peer = sock.getpeername()
            if isinstance(peer, tuple) and peer:
                validate_ip_address(str(peer[0]), allow_private_network)
            return sock
        except RunnerError:
            if sock is not None:
                sock.close()
            raise
        except OSError as exc:
            if sock is not None:
                sock.close()
            last_err = exc
    raise RunnerError(f"connection failed: {last_err}")


def _verify_expected_endpoint(
    host: str,
    port: int | None,
    default_port: int,
    expected_host: str,
    expected_port: int,
) -> None:
    sp = urllib.parse.urlsplit(f"//{host}")
    clean_h = (sp.hostname or "").lower()
    eff_p = port if port is not None else (sp.port if sp.port is not None else default_port)
    if clean_h != expected_host.lower() or eff_p != expected_port:
        raise RunnerError(f"blocked unexpected connection target '{host}' (redirects/proxies disabled)")


class PinnedHTTPConnection(http.client.HTTPConnection):
    def __init__(self, host: str, port: int | None, timeout: float, targets: list[ResolvedTarget], allow_priv: bool) -> None:
        super().__init__(host=host, port=port, timeout=timeout)
        self._targets = targets
        self._allow_priv = allow_priv

    def connect(self) -> None:
        t = float(self.timeout) if self.timeout is not None else 10.0
        self.sock = connect_pinned_socket(self._targets, t, self._allow_priv)


class PinnedHTTPSConnection(http.client.HTTPSConnection):
    def __init__(
        self,
        host: str,
        port: int | None,
        timeout: float,
        targets: list[ResolvedTarget],
        allow_priv: bool,
        sni_hostname: str,
        ssl_context: ssl.SSLContext,
    ) -> None:
        super().__init__(host=host, port=port, timeout=timeout, context=ssl_context)
        self._targets = targets
        self._allow_priv = allow_priv
        self._sni_hostname = sni_hostname

    def connect(self) -> None:
        t = float(self.timeout) if self.timeout is not None else 10.0
        raw_sock = connect_pinned_socket(self._targets, t, self._allow_priv)
        try:
            self.sock = self._context.wrap_socket(raw_sock, server_hostname=self._sni_hostname)
        except Exception:
            raw_sock.close()
            raise


class PinnedHTTPHandler(urllib.request.HTTPHandler):
    def __init__(self, timeout: float, targets: list[ResolvedTarget], allow_priv: bool, exp_host: str, exp_port: int) -> None:
        super().__init__()
        self._cfg = (timeout, targets, allow_priv, exp_host, exp_port)

    def http_open(self, req: urllib.request.Request) -> http.client.HTTPResponse:
        timeout, targets, allow_priv, exp_host, exp_port = self._cfg

        def factory(host: str, port: int | None = None, timeout: float = timeout, **_kw: Any) -> PinnedHTTPConnection:
            _verify_expected_endpoint(host, port, 80, exp_host, exp_port)
            eff_t = self._cfg[0] if timeout is None else float(timeout)
            return PinnedHTTPConnection(host, port, eff_t, targets, allow_priv)

        return self.do_open(factory, req)


class PinnedHTTPSHandler(urllib.request.HTTPSHandler):
    def __init__(self, timeout: float, targets: list[ResolvedTarget], allow_priv: bool, exp_host: str, exp_port: int) -> None:
        ssl_ctx = ssl.create_default_context()
        super().__init__(context=ssl_ctx)
        self._ssl_ctx = ssl_ctx
        self._cfg = (timeout, targets, allow_priv, exp_host, exp_port)

    def https_open(self, req: urllib.request.Request) -> http.client.HTTPResponse:
        timeout, targets, allow_priv, exp_host, exp_port = self._cfg

        def factory(host: str, port: int | None = None, timeout: float = timeout, **_kw: Any) -> PinnedHTTPSConnection:
            _verify_expected_endpoint(host, port, 443, exp_host, exp_port)
            eff_t = self._cfg[0] if timeout is None else float(timeout)
            return PinnedHTTPSConnection(host, port, eff_t, targets, allow_priv, exp_host, self._ssl_ctx)

        return self.do_open(factory, req)


class NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req: urllib.request.Request, fp: Any, code: int, msg: str, headers: Any, newurl: str) -> None:
        return None

    def http_error_301(self, req: urllib.request.Request, fp: Any, code: int, msg: str, hdrs: Any) -> Any:
        return fp

    http_error_302 = http_error_303 = http_error_307 = http_error_308 = http_error_301


def _resolve_safe_hurl_binary() -> str | None:
    cand = shutil.which("hurl")
    if not cand:
        return None
    if os.name == "nt":
        low = cand.strip().rstrip(" .").lower()
        if low.endswith((".bat", ".cmd")) or not low.endswith(".exe"):
            return None
    return cand


def _format_http_output(
    *,
    status: int,
    elapsed_ms: int,
    content_type: str,
    location: str | None,
    raw_bytes: bytes,
    max_response_bytes: int,
    bearer_token: str | None,
) -> tuple[str, str]:
    truncated = len(raw_bytes) > max_response_bytes
    body_text = raw_bytes[:max_response_bytes].decode("utf-8", errors="replace")

    meta_lines = [f"// HTTP {status} ({elapsed_ms} ms)"]
    if location:
        meta_lines.append("// Location: " + location.replace("\r", "").replace("\n", ""))

    out_lang = "text"
    formatted_body = body_text
    stripped = body_text.strip()
    if not truncated and stripped and ("json" in content_type.lower() or stripped[:1] in ("{", "[")):
        try:
            parsed_json = json.loads(stripped)
        except ValueError:
            pass
        else:
            formatted_body = json.dumps(_scrub_json_tree(parsed_json, bearer_token), indent=2, ensure_ascii=False)
            out_lang = "json"

    if truncated:
        out_lang = "text"
        suffix = f"\n// [truncated at {max_response_bytes} bytes]"
        formatted_body = formatted_body + suffix if formatted_body else suffix.lstrip("\n")

    combined = "\n".join(meta_lines) + (f"\n{formatted_body}" if formatted_body else "")
    return out_lang, scrub_secret(combined, bearer_token)


def _escape_hurl_key(name: str) -> str:
    return "".join(
        ch if ch in HURL_BARE_KEY_CHARS else ("\\" + ch if ch in "#:\\" else f"\\u{{{ord(ch):x}}}")
        for ch in name
    )


def _build_hurl_script(parsed: ParsedHttpRequest, headers: list[tuple[str, str]]) -> bytes:
    if parsed.method not in ALLOWED_HTTP_METHODS:
        raise RunnerError(f"unsupported HTTP method '{parsed.method}'")
    wire_url = urllib.parse.urldefrag(parsed.url).url
    if any(ord(c) <= 0x20 or ord(c) == 0x7F for c in wire_url):
        raise RunnerError("HTTP request URL contains forbidden whitespace or control characters")

    hurl_lines = [f"{parsed.method} {wire_url.translate(HURL_VALUE_ESCAPES)}"]
    for k, v in headers:
        if not k or not HEADER_NAME_RE.match(k) or "\r" in k or "\n" in k:
            raise RunnerError(f"invalid HTTP header name '{k}'")
        if any((ord(c) < 0x20 and c != "\t") or ord(c) == 0x7F for c in v):
            raise RunnerError(f"HTTP header '{k}' contains forbidden control characters")
        hurl_lines.append(f"{_escape_hurl_key(k)}: {v.translate(HURL_VALUE_ESCAPES)}")

    if parsed.body != "":
        b64_body = base64.b64encode(parsed.body.encode("utf-8")).decode("ascii")
        hurl_lines.extend(["", f"base64,{b64_body};"])
    return ("\n".join(hurl_lines) + "\n").encode("utf-8")


def _parse_status_code_from_block(data: bytes | bytearray, start: int, end: int) -> int | None:
    hdr_text = bytes(data[start:end]).decode("iso-8859-1", errors="replace")
    first_line = next((ln.strip("\r") for ln in hdr_text.split("\n") if ln.strip("\r")), "")
    parts = first_line.split()
    if len(parts) < 2 or not HTTP_VERSION_RE.match(parts[0].upper()) or not parts[1].isdigit():
        return None
    code = int(parts[1])
    return code if 100 <= code <= 599 else None


def _locate_final_hurl_headers(data: bytes | bytearray) -> tuple[int, int, int] | None:
    offset = 0
    while True:
        rn, nn = data.find(b"\r\n\r\n", offset), data.find(b"\n\n", offset)
        if rn == -1 and nn == -1:
            return None
        hdr_end, next_offset = (rn, rn + 4) if (rn != -1 and (nn == -1 or rn <= nn)) else (nn, nn + 2)
        code = _parse_status_code_from_block(data, offset, hdr_end)
        if code is not None and 100 <= code < 200 and code != 101:
            offset = next_offset
            continue
        return offset, hdr_end, next_offset


def _close_quietly(pipe: Any) -> None:
    try:
        pipe.close()
    except OSError:
        pass


def _run_via_hurl(
    hurl_bin: str,
    parsed: ParsedHttpRequest,
    headers: list[tuple[str, str]],
    target: ResolvedTarget,
    opts: RunnerOptions,
) -> tuple[str, str]:
    validate_ip_address(str(target.sockaddr[0]), opts.allow_private_network)
    pinned_ip = str(target.sockaddr[0]).split("%", 1)[0]
    connect_ip = f"[{pinned_ip}]" if isinstance(ipaddress.ip_address(pinned_ip), ipaddress.IPv6Address) else pinned_ip
    connect_host = f"[{parsed.hostname}]" if ":" in parsed.hostname else parsed.hostname

    connect_to_args = ["--connect-to", f"{connect_host}:{parsed.port}:{connect_ip}:{parsed.port}"]
    stripped_host = parsed.hostname.rstrip(".")
    if stripped_host and stripped_host != parsed.hostname:
        alt_host = f"[{stripped_host}]" if ":" in stripped_host else stripped_host
        connect_to_args.extend(["--connect-to", f"{alt_host}:{parsed.port}:{connect_ip}:{parsed.port}"])

    script_bytes = _build_hurl_script(parsed, headers)
    hurl_env = {
        k: v
        for k, v in os.environ.items()
        if not k.upper().startswith("HURL_") and not k.upper().endswith("_PROXY")
    }
    cmd = [
        hurl_bin,
        "--include",
        "--no-color",
        "--no-proxy",
        "*",
        *connect_to_args,
        "--max-filesize",
        str(opts.max_response_bytes),
        "--max-time",
        str(max(1, int(math.ceil(opts.http_timeout_sec)))),
    ]
    popen_kwargs: dict[str, Any] = {"creationflags": getattr(subprocess, "CREATE_NO_WINDOW", 0)} if os.name == "nt" else {}

    started = time.monotonic()
    deadline = started + opts.http_timeout_sec + 2.0
    try:
        proc = subprocess.Popen(
            cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=hurl_env, **popen_kwargs
        )
    except OSError as exc:
        raise RunnerError(f"failed to start hurl: {exc}") from exc

    stdout_buf, stderr_buf = bytearray(), bytearray()
    flags = {"header_overflow": False, "body_capped": False}

    def _write_stdin() -> None:
        assert proc.stdin is not None
        try:
            proc.stdin.write(script_bytes)
        except OSError:
            pass
        finally:
            _close_quietly(proc.stdin)

    def _read_stdout() -> None:
        assert proc.stdout is not None
        try:
            while chunk := proc.stdout.read(16384):
                stdout_buf.extend(chunk)
                loc = _locate_final_hurl_headers(stdout_buf)
                if loc is None:
                    if len(stdout_buf) > MAX_HURL_HEADER_BYTES:
                        flags["header_overflow"] = True
                        del stdout_buf[MAX_HURL_HEADER_BYTES:]
                        proc.kill()
                        break
                else:
                    hdr_start, hdr_end, body_start = loc
                    if len(stdout_buf) - body_start > opts.max_response_bytes:
                        if _parse_status_code_from_block(stdout_buf, hdr_start, hdr_end) is not None:
                            flags["body_capped"] = True
                        del stdout_buf[body_start + opts.max_response_bytes + 1 :]
                        proc.kill()
                        break
        finally:
            _close_quietly(proc.stdout)

    def _read_stderr() -> None:
        assert proc.stderr is not None
        try:
            while chunk := proc.stderr.read(8192):
                if len(stderr_buf) < MAX_HURL_STDERR_BYTES:
                    stderr_buf.extend(chunk[: MAX_HURL_STDERR_BYTES - len(stderr_buf)])
        finally:
            _close_quietly(proc.stderr)

    threads = [
        threading.Thread(target=_write_stdin, daemon=True),
        threading.Thread(target=_read_stdout, daemon=True),
        threading.Thread(target=_read_stderr, daemon=True),
    ]
    for t in threads:
        t.start()

    timed_out = False
    try:
        proc.wait(timeout=max(0.1, deadline - time.monotonic()))
    except subprocess.TimeoutExpired:
        timed_out = True
        proc.kill()
        try:
            proc.wait(timeout=2.0)
        except subprocess.TimeoutExpired:
            pass
    for t in threads:
        t.join(timeout=1.0)

    if flags["header_overflow"]:
        raise RunnerError(f"HTTP response headers from hurl exceeded {MAX_HURL_HEADER_BYTES} bytes")
    if timed_out:
        raise RunnerError(f"HTTP request via hurl timed out after {opts.http_timeout_sec:g}s")
    if proc.returncode != 0 and not flags["body_capped"]:
        detail = scrub_secret(bytes(stderr_buf).decode("utf-8", errors="replace").strip(), opts.bearer_token)
        summary = " | ".join(ln.strip() for ln in detail.splitlines() if ln.strip()) or f"exit code {proc.returncode}"
        raise RunnerError(f"HTTP request via hurl failed: {summary}")

    elapsed_ms = int(round((time.monotonic() - started) * 1000))
    loc = _locate_final_hurl_headers(stdout_buf)
    if loc is None:
        raise RunnerError("hurl returned incomplete HTTP response headers")
    hdr_start, hdr_end, body_start = loc
    status_code = _parse_status_code_from_block(stdout_buf, hdr_start, hdr_end)
    if status_code is None:
        raise RunnerError("hurl returned malformed HTTP status line")

    hdr_lines = [
        ln.strip("\r")
        for ln in bytes(stdout_buf[hdr_start:hdr_end]).decode("iso-8859-1", errors="replace").split("\n")
        if ln.strip("\r")
    ]
    ctype, redir_loc = "", None
    for hline in hdr_lines[1:]:
        if ":" in hline:
            hk, hv = hline.split(":", 1)
            hk_low = hk.strip().lower()
            if hk_low == "content-type":
                ctype = hv.strip()
            elif hk_low == "location":
                redir_loc = hv.strip()

    return _format_http_output(
        status=status_code,
        elapsed_ms=elapsed_ms,
        content_type=ctype,
        location=redir_loc,
        raw_bytes=bytes(stdout_buf[body_start:]),
        max_response_bytes=opts.max_response_bytes,
        bearer_token=opts.bearer_token,
    )


def execute_run_http(content: str, block_id: str | None, opts: RunnerOptions) -> dict[str, Any]:
    parsed = parse_http_block(content)
    targets = resolve_and_validate_targets(parsed.hostname, parsed.port, opts.allow_private_network)

    final_headers = list(parsed.headers)
    if opts.bearer_token and not any(k.lower() == "authorization" for k, _ in final_headers):
        final_headers.append(("Authorization", f"Bearer {opts.bearer_token}"))
    if not any(k.lower() == "user-agent" for k, _ in final_headers):
        final_headers.append(("User-Agent", "mynote-query-runner/0.1"))

    hurl_bin = _resolve_safe_hurl_binary() if opts.use_hurl_if_available else None
    if hurl_bin is not None:
        out_lang, out_content = _run_via_hurl(hurl_bin, parsed, final_headers, targets[0], opts)
    else:
        opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            NoRedirectHandler(),
            PinnedHTTPHandler(opts.http_timeout_sec, targets, opts.allow_private_network, parsed.hostname, parsed.port),
            PinnedHTTPSHandler(opts.http_timeout_sec, targets, opts.allow_private_network, parsed.hostname, parsed.port),
        )
        if parsed.body != "":
            data_bytes: bytes | None = parsed.body.encode("utf-8")
        elif parsed.method in ("POST", "PUT", "PATCH"):
            data_bytes = b""
        else:
            data_bytes = None

        req = urllib.request.Request(parsed.url, data=data_bytes, method=parsed.method)
        for k, v in final_headers:
            req.add_unredirected_header(k, v)

        started = time.monotonic()
        try:
            with opener.open(req, timeout=opts.http_timeout_sec) as resp:
                elapsed_ms = int(round((time.monotonic() - started) * 1000))
                status_code = int(getattr(resp, "status", None) or resp.getcode())
                ctype = resp.headers.get("Content-Type", "")
                loc = resp.headers.get("Location")
                raw_bytes = resp.read(opts.max_response_bytes + 1)
        except urllib.error.HTTPError as http_err:
            try:
                elapsed_ms = int(round((time.monotonic() - started) * 1000))
                status_code = int(http_err.code)
                ctype = http_err.headers.get("Content-Type", "") if http_err.headers else ""
                loc = http_err.headers.get("Location") if http_err.headers else None
                raw_bytes = http_err.read(opts.max_response_bytes + 1)
            finally:
                http_err.close()
        except RunnerError:
            raise
        except urllib.error.URLError as url_err:
            if isinstance(url_err.reason, RunnerError):
                raise url_err.reason from url_err
            raise RunnerError(f"HTTP request failed: {url_err.reason}") from url_err
        except (OSError, http.client.HTTPException, ssl.SSLError) as exc:
            raise RunnerError(f"HTTP request failed: {exc}") from exc

        out_lang, out_content = _format_http_output(
            status=status_code,
            elapsed_ms=elapsed_ms,
            content_type=ctype,
            location=loc,
            raw_bytes=raw_bytes,
            max_response_bytes=opts.max_response_bytes,
            bearer_token=opts.bearer_token,
        )

    result: dict[str, Any] = {"kind": "insert_block", "lang": out_lang, "content": out_content}
    if block_id is not None:
        result["after_block_id"] = block_id
    return result


def _is_forbidden_mynote_db_name(filename: str) -> bool:
    low = filename.strip().lower()
    return low.startswith(("mynote.db", "mynote-pre-", "pre-join-"))


def _is_path_within(candidate: str, parent: str) -> bool:
    pairs = [(candidate, parent)]
    if sys.platform in ("darwin", "win32"):
        pairs.append((candidate.lower(), parent.lower()))
    for cand, par in pairs:
        try:
            if os.path.commonpath([cand, par]) == par:
                return True
        except ValueError:
            continue
    return False


def resolve_readonly_sqlite_uri(raw_path: str) -> str:
    if any(ord(c) < 0x20 or ord(c) == 0x7F for c in raw_path):
        raise RunnerError("sql_db_path contains forbidden control characters")
    trimmed = raw_path.strip()
    if not trimmed:
        raise RunnerError("sql_db_path cannot be empty")
    if trimmed.lower().startswith("file:"):
        raise RunnerError("sql_db_path must be ':memory:' or a filesystem path, not a file: URI")

    expanded = os.path.expanduser(trimmed)
    abs_path = os.path.abspath(expanded)
    real_path = os.path.realpath(expanded)

    for candidate in (abs_path, real_path):
        leaf = os.path.basename(candidate)
        if _is_forbidden_mynote_db_name(leaf):
            raise RunnerError(f"access to my-note database file '{leaf}' is strictly forbidden")

    data_dir_env = os.environ.get("MYNOTE_DATA_DIR", "").strip()
    if data_dir_env:
        data_exp = os.path.expanduser(data_dir_env)
        for cand in (abs_path, real_path):
            for base in (os.path.abspath(data_exp), os.path.realpath(data_exp)):
                if _is_path_within(cand, base):
                    raise RunnerError("access to files inside MYNOTE_DATA_DIR is strictly forbidden")

    if not os.path.isfile(real_path):
        raise RunnerError(f"external SQLite database file does not exist: '{raw_path}'")
    return f"{Path(real_path).as_uri()}?mode=ro"


def _memory_authorizer(action: int, arg1: str | None, arg2: str | None, _db: str | None, _src: str | None) -> int:
    if action in (sqlite3.SQLITE_ATTACH, sqlite3.SQLITE_DETACH):
        return sqlite3.SQLITE_DENY
    if action == sqlite3.SQLITE_FUNCTION and (arg2 or "").lower() == "load_extension":
        return sqlite3.SQLITE_DENY
    if action == sqlite3.SQLITE_PRAGMA and (arg1 or "").lower() in ("writable_schema", "temp_store_directory"):
        return sqlite3.SQLITE_DENY
    return sqlite3.SQLITE_OK


def _readonly_authorizer(action: int, arg1: str | None, arg2: str | None, _db: str | None, _src: str | None) -> int:
    if action in (sqlite3.SQLITE_SELECT, sqlite3.SQLITE_READ, SQLITE_RECURSIVE_CODE):
        return sqlite3.SQLITE_OK
    if action == sqlite3.SQLITE_FUNCTION:
        return sqlite3.SQLITE_DENY if (arg2 or "").lower() == "load_extension" else sqlite3.SQLITE_OK
    if action == sqlite3.SQLITE_PRAGMA and (arg1 or "").lower() in READONLY_ALLOWED_PRAGMAS:
        return sqlite3.SQLITE_OK
    return sqlite3.SQLITE_DENY


def split_sql_statements(script: str) -> list[str]:
    statements: list[str] = []
    stmt_tokens: list[str] = []
    for tok in SQL_TOKEN_RE.findall(script):
        stmt_tokens.append(tok)
        if tok == ";":
            candidate = "".join(stmt_tokens)
            if sqlite3.complete_statement(candidate):
                if any(not t.isspace() and not t.startswith(("--", "/*")) and t != ";" for t in stmt_tokens):
                    statements.append(candidate.strip())
                stmt_tokens.clear()
    if any(not t.isspace() and not t.startswith(("--", "/*")) and t != ";" for t in stmt_tokens):
        statements.append("".join(stmt_tokens).strip())
    return statements


def _format_sql_value(val: Any, bearer_token: str | None) -> str:
    if val is None:
        return "NULL"
    if isinstance(val, bytes):
        return "0x" + val.hex()
    return scrub_secret(str(val), bearer_token)


def _display_width(text: str) -> int:
    return sum(
        0 if unicodedata.combining(ch) else (2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1)
        for ch in text
    )


def _escape_md_cell(cell: str) -> str:
    return cell.replace("\r\n", "\n").replace("\r", "\n").replace("\n", "<br>").replace("|", r"\|")


def render_gfm_table(columns: list[str], rows: list[list[str]], truncated_at: int | None) -> str:
    esc_cols = [_escape_md_cell(col) for col in columns]
    esc_rows = [[_escape_md_cell(cell) for cell in row] for row in rows]
    widths = [
        max([3, _display_width(col)] + [_display_width(r[i]) for r in esc_rows if i < len(r)])
        for i, col in enumerate(esc_cols)
    ]

    def pad(text: str, w: int) -> str:
        return text + (" " * max(0, w - _display_width(text)))

    out_lines = [
        "| " + " | ".join(pad(c, widths[i]) for i, c in enumerate(esc_cols)) + " |",
        "| " + " | ".join("-" * widths[i] for i in range(len(esc_cols))) + " |",
    ]
    for row in esc_rows:
        out_lines.append("| " + " | ".join(pad(row[i] if i < len(row) else "", widths[i]) for i in range(len(esc_cols))) + " |")
    if truncated_at is not None:
        out_lines.extend(["", f"> Showing first {truncated_at} rows (truncated)."])
    return "\n".join(out_lines)


def execute_sql_query(content: str, opts: RunnerOptions) -> tuple[list[str], list[list[str]], bool]:
    statements = split_sql_statements(content)
    if not statements:
        raise RunnerError("SQL block contains no executable statements")

    is_memory = opts.sql_db_path == ":memory:"
    if is_memory:
        conn = sqlite3.connect(":memory:")
    else:
        ro_uri = resolve_readonly_sqlite_uri(opts.sql_db_path)
        try:
            conn = sqlite3.connect(ro_uri, uri=True, timeout=5.0)
        except sqlite3.Error as exc:
            raise RunnerError(f"failed to open read-only SQLite database: {exc}") from exc

    deadline = time.monotonic() + 12.0
    try:
        if hasattr(conn, "enable_load_extension"):
            conn.enable_load_extension(False)
        conn.set_progress_handler(lambda: 1 if time.monotonic() >= deadline else 0, 10_000)

        if is_memory:
            conn.set_authorizer(_memory_authorizer)
        else:
            conn.execute("PRAGMA query_only = ON")
            conn.execute("PRAGMA trusted_schema = OFF")
            conn.set_authorizer(_readonly_authorizer)

        cur = conn.cursor()
        last_columns: list[str] | None = None
        last_rows: list[list[str]] = []
        last_truncated = False

        for stmt in statements:
            cur.execute(stmt)
            if cur.description is not None:
                last_columns = [scrub_secret(str(col[0]), opts.bearer_token) for col in cur.description]
                fetched = cur.fetchmany(opts.max_sql_rows + 1)
                last_truncated = len(fetched) > opts.max_sql_rows
                last_rows = [
                    [_format_sql_value(cell, opts.bearer_token) for cell in row]
                    for row in fetched[: opts.max_sql_rows]
                ]

        if last_columns is None:
            return (["status", "changes"], [["ok", str(conn.total_changes)]], False)
        return (last_columns, last_rows, last_truncated)
    except sqlite3.Error as exc:
        raise RunnerError(f"SQLite execution error: {exc}") from exc
    finally:
        conn.close()


def handle_request(req: dict[str, Any]) -> dict[str, Any]:
    opts = parse_options(req.get("args"))
    action = req.get("action")
    slot = req.get("slot")
    content = req.get("content")
    if not isinstance(content, str):
        raise RunnerError("request 'content' must be a string")

    raw_block_id = req.get("block_id")
    block_id = raw_block_id if isinstance(raw_block_id, str) and raw_block_id else None

    if action == "run-http":
        if slot == "inspector":
            raise RunnerError("action 'run-http' cannot run on read-only 'inspector' slot")
        return execute_run_http(content, block_id, opts)

    if action == "run-sql":
        if slot == "inspector":
            raise RunnerError("action 'run-sql' cannot run on read-only 'inspector' slot")
        columns, rows, truncated = execute_sql_query(content, opts)
        md = render_gfm_table(columns, rows, opts.max_sql_rows if truncated else None)
        result: dict[str, Any] = {"kind": "insert_block", "lang": "markdown", "content": md}
        if block_id is not None:
            result["after_block_id"] = block_id
        return result

    if action == "inspect-sql":
        columns, rows, truncated = execute_sql_query(content, opts)
        title = (
            f"SQL Query Result (truncated at {opts.max_sql_rows} rows)"
            if truncated
            else "SQL Query Result"
        )
        return {
            "kind": "view",
            "title": title,
            "view": {"kind": "table", "columns": columns, "rows": rows},
        }

    raise RunnerError(f"unknown query-runner action '{action}'")


def _extract_raw_secret(payload: Any) -> str | None:
    if isinstance(payload, dict) and isinstance(payload.get("args"), dict):
        tok = payload["args"].get("bearer_token")
        if isinstance(tok, str) and tok:
            return tok
    return None


def main() -> int:
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        raw_secret: str | None = None
        try:
            payload = json.loads(line)
            if not isinstance(payload, dict):
                raise RunnerError("worker request line must be a JSON object")
            raw_secret = _extract_raw_secret(payload)
            result = handle_request(payload)
            sys.stdout.write(json.dumps(result, ensure_ascii=False) + "\n")
            sys.stdout.flush()
        except Exception as exc:
            err_msg = scrub_secret(str(exc) or exc.__class__.__name__, raw_secret)
            sys.stderr.write(f"query-runner error: {err_msg}\n")
            sys.stderr.flush()
            sys.stdout.write(json.dumps({"kind": "error", "error": err_msg}, ensure_ascii=False) + "\n")
            sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
