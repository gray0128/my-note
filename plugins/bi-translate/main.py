#!/usr/bin/env python3
"""my-note official Tier-1 exec plugin: Universal OpenAI-compatible LLM bidirectional
translator and Bob-style word/phrase dictionary.

Python 3.10+ stdlib only. Communicates via newline-delimited JSON on stdin/stdout.
"""

from __future__ import annotations

from dataclasses import dataclass
from enum import Enum
import ipaddress
import json
import re
import socket
import sys
import time
from typing import Any
import urllib.error
import urllib.parse
import urllib.request

DEFAULT_BASE_URL = "https://api.openai.com/v1"
DEFAULT_MODEL = "gpt-4o-mini"
DEFAULT_FIRST_LANGUAGE = "zh-Hans"
DEFAULT_SECOND_LANGUAGE = "en"
DEFAULT_TIMEOUT_SEC = 25.0
MIN_TIMEOUT_SEC = 1.0
MAX_TIMEOUT_SEC = 28.0
INVOCATION_DEADLINE_SEC = 27.0
MAX_BATCH_SIZE = 12
SEPARATOR = "<SEP>"

_TAILSCALE_NET = ipaddress.IPv4Network("100.64.0.0/10")
_FAKE_IPV4_NET = ipaddress.IPv4Network("198.18.0.0/15")
_FAKE_IPV6_NETS = (
    ipaddress.IPv6Network("fc00::/18"),
    ipaddress.IPv6Network("fdfe:dcba:9876::/48"),
)
_AWS_IMDS_V6 = ipaddress.IPv6Address("fd00:ec2::254")
_LOCAL_HOST_SUFFIXES = (".local", ".localhost", ".lan", ".home.arpa", ".internal", ".ts.net")

LESSON_SECTIONS = (
    "句式",
    "语法",
    "固定结构",
    "核心词汇",
    "典故",
    "其他表达方式",
)

# Bob standard language code registry: code -> (english_name, chinese_name, script_group)
LANGUAGES: dict[str, tuple[str, str, str]] = {
    "zh-Hans": ("Simplified Chinese", "简体中文", "cjk"),
    "zh-Hant": ("Traditional Chinese", "繁体中文", "cjk"),
    "yue": ("Cantonese", "粤语", "cjk"),
    "wyw": ("Classical Chinese", "文言文", "cjk"),
    "en": ("English", "英语", "latin"),
    "ja": ("Japanese", "日语", "ja"),
    "ko": ("Korean", "韩语", "ko"),
    "fr": ("French", "法语", "latin"),
    "de": ("German", "德语", "latin"),
    "es": ("Spanish", "西班牙语", "latin"),
    "pt": ("Portuguese", "葡萄牙语", "latin"),
    "pt-pt": ("European Portuguese", "葡萄牙语（葡萄牙）", "latin"),
    "pt-br": ("Brazilian Portuguese", "葡萄牙语（巴西）", "latin"),
    "it": ("Italian", "意大利语", "latin"),
    "ru": ("Russian", "俄语", "cyrillic"),
    "uk": ("Ukrainian", "乌克兰语", "cyrillic"),
    "ar": ("Arabic", "阿拉伯语", "arabic"),
    "th": ("Thai", "泰语", "thai"),
    "vi": ("Vietnamese", "越南语", "latin"),
    "id": ("Indonesian", "印尼语", "latin"),
    "ms": ("Malay", "马来语", "latin"),
    "tr": ("Turkish", "土耳其语", "latin"),
    "nl": ("Dutch", "荷兰语", "latin"),
    "pl": ("Polish", "波兰语", "latin"),
    "cs": ("Czech", "捷克语", "latin"),
    "sv": ("Swedish", "瑞典语", "latin"),
    "da": ("Danish", "丹麦语", "latin"),
    "fi": ("Finnish", "芬兰语", "latin"),
    "no": ("Norwegian", "挪威语", "latin"),
    "el": ("Greek", "希腊语", "greek"),
    "he": ("Hebrew", "希伯来语", "hebrew"),
    "hi": ("Hindi", "印地语", "devanagari"),
    "fa": ("Persian", "波斯语", "arabic"),
    "ur": ("Urdu", "乌尔都语", "arabic"),
    "bn": ("Bengali", "孟加拉语", "bengali"),
    "ta": ("Tamil", "泰米尔语", "tamil"),
    "te": ("Telugu", "泰卢固语", "telugu"),
    "mr": ("Marathi", "马拉地语", "devanagari"),
    "gu": ("Gujarati", "古吉拉特语", "gujarati"),
    "km": ("Khmer", "高棉语", "khmer"),
    "my": ("Burmese", "缅甸语", "myanmar"),
    "fil": ("Filipino", "菲律宾语", "latin"),
    "tl": ("Tagalog", "他加禄语", "latin"),
    "bo": ("Tibetan", "藏语", "tibetan"),
    "kk": ("Kazakh", "哈萨克语", "cyrillic"),
    "mn": ("Mongolian", "蒙古语", "cyrillic"),
    "ug": ("Uyghur", "维吾尔语", "arabic"),
}

LANGUAGE_ALIASES: dict[str, str] = {
    "zh": "zh-Hans",
    "zh-cn": "zh-Hans",
    "zh-sg": "zh-Hans",
    "zh-hans": "zh-Hans",
    "zh-tw": "zh-Hant",
    "zh-hk": "zh-Hant",
    "zh-mo": "zh-Hant",
    "zh-hant": "zh-Hant",
    "zh-tr": "zh-Hant",
    "jp": "ja",
    "kr": "ko",
}

_TRADITIONAL_MARKERS = frozenset(
    "體國學為與這個們來時會說還點對開關發業經進動機問題長實產見總寫譯軟體語詞"
    "萬專業網際網絡資檔統設瀏覽記憶測試錯誤確認"
)
_SIMPLIFIED_MARKERS = frozenset(
    "体国学为与这个们来时会说还点对开关发业经进动机问题长实产见总写译软件语词"
    "万专业网际网络资档统设浏览记忆测试错误确认"
)

_CJK_RE = re.compile(r"[\u3400-\u9fff\uf900-\ufaff]")
_KANA_RE = re.compile(r"[\u3040-\u30ff]")
_HANGUL_RE = re.compile(r"[\uac00-\ud7af\u1100-\u11ff]")
_CYRILLIC_RE = re.compile(r"[\u0400-\u04ff]")
_ARABIC_RE = re.compile(r"[\u0600-\u06ff]")
_THAI_RE = re.compile(r"[\u0e00-\u0e7f]")
_DEVANAGARI_RE = re.compile(r"[\u0900-\u097f]")
_HEBREW_RE = re.compile(r"[\u0590-\u05ff]")
_TIBETAN_RE = re.compile(r"[\u0f00-\u0fff]")
_GREEK_RE = re.compile(r"[\u0370-\u03ff]")
_LATIN_RE = re.compile(r"[A-Za-z]")
_INLINE_CODE_RE = re.compile(r"`[^`]*`")
_INLINE_URL_RE = re.compile(r"https?://\S+")
_THINK_TAG_RE = re.compile(r"<think>[\s\S]*?</think>", re.IGNORECASE)
_GLOSSARY_LINE_RE = re.compile(r"^(.+?)(?:\s*(?:=>|->|→|=)\s*|\t)(.+)$")
_FENCE_OPEN_RE = re.compile(r"^(\s*)(`{3,}|~{3,})(.*)$")
_THEMATIC_BREAK_RE = re.compile(r"^\s*(?:(?:\*\s*){3,}|(?:-\s*){3,}|(?:_\s*){3,})$")
_TABLE_SEP_RE = re.compile(r"^\s*\|?(?:\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?\s*$")
_TABLE_ROW_RE = re.compile(r"^\s*\|.*\|\s*$")
_PURE_IMAGE_RE = re.compile(r"^\s*!\[[^\]]*\]\([^)]*\)\s*$")
_PURE_URL_RE = re.compile(r"^\s*(?:<https?://\S+>|https?://\S+)\s*$")
_HEADING_RE = re.compile(r"^(\s{0,3})(#{1,6})(\s+)(.+?)\s*$")
_LIST_ITEM_RE = re.compile(r"^(\s*)([-*+]|\d+[.)])(\s+)(.*)$")
_BLOCKQUOTE_RE = re.compile(r"^(\s*)>\s?(.*)$")
_SENTENCE_END_CHARS = frozenset(".!?。！？；:：")
_CLAUSE_SEP_CHARS = frozenset("，。！？；,;?!\n")
_CODE_SYMBOLS = ("{", "}", ";", "=", "(", ")", "[", "]", "//", "\\", "`")
_MD_BULLET_PREFIX_RE = re.compile(r"^(\s*)[-*+](\s+)")


class PluginError(Exception):
    """Error raised during plugin execution."""


class InputKind(Enum):
    WORD_OR_PHRASE = "word_or_phrase"
    PARAGRAPH = "paragraph"
    DOCUMENT = "document"


@dataclass(frozen=True)
class TranslateSettings:
    base_url: str
    endpoint: str
    api_key: str
    model: str
    source_language: str
    target_language: str
    first_language: str
    second_language: str
    dictionary_mode: bool
    stream: bool
    insert_style: str
    context: str
    glossary: str
    style: str
    custom_prompt: str
    temperature: float | None
    top_p: float | None
    max_tokens: int | None
    extra_json: dict[str, Any] | None
    http_timeout_sec: float


class _NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    """Reject 3xx redirects so Authorization headers cannot leak across hosts."""

    def redirect_request(self, req: Any, fp: Any, code: int, msg: str, headers: Any, newurl: str) -> None:
        raise PluginError(f"HTTP redirect ({code}) rejected for security reasons.")


def scrub_secret(message: str, api_key: str) -> str:
    """Redact raw, JSON-escaped, and URL-encoded forms of api_key."""
    if not api_key:
        return message
    cleaned = message
    candidates = [api_key]
    json_escaped = json.dumps(api_key, ensure_ascii=False)[1:-1]
    if json_escaped and json_escaped != api_key:
        candidates.append(json_escaped)
    url_encoded = urllib.parse.quote(api_key, safe="")
    if url_encoded and url_encoded != api_key:
        candidates.append(url_encoded)
    plus_encoded = urllib.parse.quote_plus(api_key)
    if plus_encoded and plus_encoded != api_key:
        candidates.append(plus_encoded)
    for token in sorted(set(candidates), key=len, reverse=True):
        cleaned = cleaned.replace(token, "[REDACTED]")
    return cleaned


def _scrub_json_tree(value: Any, api_key: str) -> Any:
    if not api_key:
        return value
    if isinstance(value, str):
        return scrub_secret(value, api_key)
    if isinstance(value, list):
        return [_scrub_json_tree(item, api_key) for item in value]
    if isinstance(value, dict):
        return {k: _scrub_json_tree(v, api_key) for k, v in value.items()}
    return value


def _parse_canonical_ip(raw_ip: str) -> ipaddress.IPv4Address | ipaddress.IPv6Address | None:
    try:
        addr = ipaddress.ip_address(raw_ip.split("%", 1)[0].strip("[]"))
    except ValueError:
        return None
    if isinstance(addr, ipaddress.IPv6Address) and addr.ipv4_mapped is not None:
        return addr.ipv4_mapped
    return addr


def _is_forbidden_ip(addr: ipaddress.IPv4Address | ipaddress.IPv6Address) -> bool:
    if isinstance(addr, ipaddress.IPv6Address) and addr == _AWS_IMDS_V6:
        return True
    return (
        addr.is_link_local
        or addr.is_unspecified
        or addr.is_multicast
        or (isinstance(addr, ipaddress.IPv4Address) and addr.is_reserved)
    )


def _is_fake_ipv4(addr: ipaddress.IPv4Address | ipaddress.IPv6Address) -> bool:
    return isinstance(addr, ipaddress.IPv4Address) and addr in _FAKE_IPV4_NET


def _is_fake_ipv6(addr: ipaddress.IPv4Address | ipaddress.IPv6Address) -> bool:
    return (
        isinstance(addr, ipaddress.IPv6Address)
        and addr.ipv4_mapped is None
        and any(addr in net for net in _FAKE_IPV6_NETS)
    )


def _is_private_or_tailscale_ip(addr: ipaddress.IPv4Address | ipaddress.IPv6Address) -> bool:
    if _is_forbidden_ip(addr):
        return False
    if addr.is_loopback:
        return True
    if isinstance(addr, ipaddress.IPv4Address):
        if addr in _TAILSCALE_NET:
            return True
        if addr in _FAKE_IPV4_NET:
            return False
        return addr.is_private
    if _is_fake_ipv6(addr):
        return False
    return addr.is_private


def _is_public_fqdn(hostname: str) -> bool:
    clean = hostname.strip().lower().strip("[]").rstrip(".")
    if not clean or clean == "localhost" or "." not in clean:
        return False
    if _parse_canonical_ip(clean) is not None:
        return False
    return not any(clean.endswith(sfx) for sfx in _LOCAL_HOST_SUFFIXES)


def _is_local_or_lan_hostname(hostname: str) -> bool:
    clean = hostname.strip().lower().strip("[]").rstrip(".")
    if not clean:
        return False
    if clean == "localhost":
        return True
    addr = _parse_canonical_ip(clean)
    if addr is not None:
        return _is_private_or_tailscale_ip(addr)
    return any(clean.endswith(sfx) for sfx in _LOCAL_HOST_SUFFIXES)


def is_loopback_host(hostname: str) -> bool:
    """Return True if hostname refers to local loopback."""
    host = hostname.strip().lower().strip("[]")
    if host == "localhost":
        return True
    addr = _parse_canonical_ip(host)
    return addr is not None and addr.is_loopback


def _check_resolved_ips(hostname: str, port: int, scheme: str) -> bool:
    """Validate target host/IPs; return True when proxy must be bypassed (loopback/LAN/Tailscale)."""
    clean_host = hostname.strip().lower().strip("[]").rstrip(".")
    literal_ip = _parse_canonical_ip(clean_host)
    if literal_ip is not None:
        if _is_forbidden_ip(literal_ip):
            raise PluginError(f"Blocked forbidden IP address {literal_ip} in base_url.")
        is_local = _is_private_or_tailscale_ip(literal_ip)
        if scheme == "http" and not is_local:
            raise PluginError(
                "Cleartext http:// is only allowed for localhost, LAN (RFC 1918), or Tailscale (100.64.0.0/10) endpoints; use https:// for public hosts."
            )
        return is_local

    if clean_host == "localhost":
        return True

    if scheme == "http" and _is_public_fqdn(clean_host) and not any(
        clean_host.endswith(sfx) for sfx in _LOCAL_HOST_SUFFIXES
    ):
        raise PluginError(
            "Cleartext http:// is only allowed for localhost, LAN (RFC 1918), or Tailscale (100.64.0.0/10) endpoints; use https:// for public hosts."
        )

    try:
        infos = socket.getaddrinfo(clean_host, port, type=socket.SOCK_STREAM)
    except OSError:
        # Defer transient DNS failures to the HTTP client when using https:// or local suffixes.
        return _is_local_or_lan_hostname(clean_host)

    parsed_addrs = [_parse_canonical_ip(str(info[4][0])) for info in infos]
    is_pub_fqdn = _is_public_fqdn(clean_host)
    has_fake_v4 = is_pub_fqdn and any(a is not None and _is_fake_ipv4(a) for a in parsed_addrs)
    all_local = bool(parsed_addrs)
    for addr in parsed_addrs:
        if addr is None:
            all_local = False
            continue
        if is_pub_fqdn and _is_fake_ipv4(addr):
            all_local = False
            continue
        if has_fake_v4 and _is_fake_ipv6(addr):
            all_local = False
            continue
        if _is_forbidden_ip(addr):
            raise PluginError(f"Blocked forbidden resolved IP {addr} for host {clean_host!r}.")
        if not _is_private_or_tailscale_ip(addr):
            all_local = False

    if scheme == "http" and not all_local:
        raise PluginError(
            "Cleartext http:// is only allowed for localhost, LAN (RFC 1918), or Tailscale (100.64.0.0/10) endpoints; use https:// for public hosts."
        )
    return all_local or _is_local_or_lan_hostname(clean_host)


def validate_base_url(base_url: str) -> urllib.parse.SplitResult:
    """Validate base_url scheme, port, userinfo, and block metadata/link-local/cleartext WAN."""
    raw = (base_url or DEFAULT_BASE_URL).strip()
    if not raw:
        raw = DEFAULT_BASE_URL
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in raw):
        raise PluginError("base_url must not contain ASCII control characters.")
    parsed = urllib.parse.urlsplit(raw)
    if parsed.scheme not in ("http", "https"):
        raise PluginError(f"Unsupported base_url scheme: {parsed.scheme!r}. Only http:// and https:// are allowed.")
    if not parsed.hostname:
        raise PluginError("base_url must include a valid hostname.")
    if parsed.username is not None or parsed.password is not None:
        raise PluginError("base_url must not contain URL userinfo (username:password).")
    try:
        port = parsed.port
    except ValueError as exc:
        raise PluginError("base_url contains an invalid port.") from exc
    if port is not None and not (1 <= port <= 65535):
        raise PluginError(f"base_url port out of range: {port}.")
    if parsed.scheme == "http":
        host = parsed.hostname.strip().lower().strip("[]").rstrip(".")
        literal_ip = _parse_canonical_ip(host)
        if literal_ip is not None:
            if _is_forbidden_ip(literal_ip):
                raise PluginError(f"Blocked forbidden IP address {literal_ip} in base_url.")
            if not _is_private_or_tailscale_ip(literal_ip):
                raise PluginError(
                    "Cleartext http:// is only allowed for localhost, LAN (RFC 1918), or Tailscale (100.64.0.0/10) endpoints; use https:// for public hosts."
                )
        elif not _is_local_or_lan_hostname(host):
            raise PluginError(
                "Cleartext http:// is only allowed for localhost, LAN (RFC 1918), or Tailscale (100.64.0.0/10) endpoints; use https:// for public hosts."
            )
    else:
        literal_ip = _parse_canonical_ip(parsed.hostname)
        if literal_ip is not None and _is_forbidden_ip(literal_ip):
            raise PluginError(f"Blocked forbidden IP address {literal_ip} in base_url.")
    return parsed


def resolve_endpoint(base_url: str) -> str:
    """Normalize base_url into the full OpenAI-compatible /chat/completions endpoint URL."""
    parsed = validate_base_url(base_url)
    path = parsed.path.rstrip("/")
    if path.endswith("/chat/completions"):
        final_path = path
    elif not path:
        final_path = "/v1/chat/completions"
    else:
        final_path = f"{path}/chat/completions"
    return urllib.parse.urlunsplit((parsed.scheme, parsed.netloc, final_path, "", ""))


def canonical_language_code(lang_key: str) -> str:
    """Normalize common aliases into canonical Bob standard language codes."""
    raw = (lang_key or "").strip()
    if not raw:
        return ""
    lower = raw.lower()
    if lower == "auto":
        return "auto"
    if lower in LANGUAGE_ALIASES:
        return LANGUAGE_ALIASES[lower]
    if raw in LANGUAGES:
        return raw
    for candidate in LANGUAGES:
        if candidate.lower() == lower:
            return candidate
    return raw


def get_language_info(lang_key: str) -> tuple[str, str, str]:
    """Return (english_name, chinese_name, script_group) for a Bob language code."""
    canon = canonical_language_code(lang_key)
    if canon in LANGUAGES:
        return LANGUAGES[canon]
    return (canon, canon, "latin")


def _dominant_script(text: str) -> str:
    """Classify dominant script proportionally for mixed multilingual text."""
    cleaned = _INLINE_CODE_RE.sub(" ", text)
    cleaned = _INLINE_URL_RE.sub(" ", cleaned)
    counts = {
        "cjk": len(_CJK_RE.findall(cleaned)),
        "kana": len(_KANA_RE.findall(cleaned)),
        "hangul": len(_HANGUL_RE.findall(cleaned)),
        "cyrillic": len(_CYRILLIC_RE.findall(cleaned)),
        "arabic": len(_ARABIC_RE.findall(cleaned)),
        "thai": len(_THAI_RE.findall(cleaned)),
        "devanagari": len(_DEVANAGARI_RE.findall(cleaned)),
        "hebrew": len(_HEBREW_RE.findall(cleaned)),
        "tibetan": len(_TIBETAN_RE.findall(cleaned)),
        "greek": len(_GREEK_RE.findall(cleaned)),
        "latin": len(_LATIN_RE.findall(cleaned)),
    }
    if counts["kana"] > 0:
        return "ja"
    if counts["hangul"] > 0:
        return "ko"
    for script in ("cyrillic", "arabic", "thai", "devanagari", "hebrew", "tibetan", "greek"):
        if counts[script] > 0 and counts[script] >= counts["latin"]:
            return script
    if counts["cjk"] > 0 and counts["cjk"] >= counts["latin"]:
        return "cjk"
    if counts["latin"] > 0:
        return "latin"
    if counts["cjk"] > 0:
        return "cjk"
    return "none"


def _target_matches_script(target_key: str, script: str) -> bool:
    if script == "none":
        return False
    canon = canonical_language_code(target_key)
    if canon in ("zh-Hans", "zh-Hant", "yue", "wyw"):
        return script == "cjk"
    if canon == "ja":
        return script in ("ja", "cjk")
    if canon == "ko":
        return script == "ko"
    _, _, group = get_language_info(canon)
    return script == group


def _detect_chinese_variant(text: str) -> str | None:
    """Return 'zh-Hant' or 'zh-Hans' when distinguishing Traditional vs Simplified Chinese."""
    trad = sum(1 for ch in text if ch in _TRADITIONAL_MARKERS)
    simp = sum(1 for ch in text if ch in _SIMPLIFIED_MARKERS)
    if trad > simp:
        return "zh-Hant"
    if simp > trad:
        return "zh-Hans"
    return None


def _text_matches_language(text: str, lang_key: str, other_lang_key: str = "") -> bool:
    script = _dominant_script(text)
    canon = canonical_language_code(lang_key)
    other = canonical_language_code(other_lang_key)
    cjk_pair = canon in ("zh-Hans", "zh-Hant") and other in ("zh-Hans", "zh-Hant") and canon != other
    if cjk_pair and script == "cjk":
        variant = _detect_chinese_variant(text)
        if variant is not None:
            return variant == canon
        # Ambiguous CJK characters default to matching the first language so it translates to the second.
        return True
    return _target_matches_script(canon, script)


def resolve_target(
    preference: str,
    text: str,
    first_language: str = DEFAULT_FIRST_LANGUAGE,
    second_language: str = DEFAULT_SECOND_LANGUAGE,
) -> str:
    """Resolve target Bob language code for a paragraph or term."""
    pref = canonical_language_code(preference or "auto")
    if pref and pref.lower() != "auto":
        return pref
    first = canonical_language_code(first_language or DEFAULT_FIRST_LANGUAGE) or DEFAULT_FIRST_LANGUAGE
    second = canonical_language_code(second_language or DEFAULT_SECOND_LANGUAGE) or DEFAULT_SECOND_LANGUAGE
    if _text_matches_language(text, first, second):
        return second
    return first


def _parse_bool(value: Any, default: bool) -> bool:
    if value is None:
        return default
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)) and value in (0, 1):
        return bool(value)
    if isinstance(value, str):
        norm = value.strip().lower()
        if norm in ("true", "1", "yes", "on"):
            return True
        if norm in ("false", "0", "no", "off", ""):
            return False if norm else default
    raise PluginError(f"Expected boolean option value, got {value!r}.")


def _clamp_timeout(raw_timeout: Any) -> float:
    if raw_timeout is None or str(raw_timeout).strip() == "":
        return DEFAULT_TIMEOUT_SEC
    try:
        value = float(raw_timeout)
    except ValueError:
        return DEFAULT_TIMEOUT_SEC
    return max(MIN_TIMEOUT_SEC, min(MAX_TIMEOUT_SEC, value))


def _parse_optional_float(raw: Any, name: str, *, min_val: float, max_val: float | None = None) -> float | None:
    if raw is None or str(raw).strip() == "":
        return None
    try:
        value = float(str(raw).strip())
    except ValueError as exc:
        raise PluginError(f"Invalid {name} value: {raw!r}") from exc
    if value < min_val or (max_val is not None and value > max_val):
        bound = f"{min_val}..={max_val}" if max_val is not None else f">= {min_val}"
        raise PluginError(f"{name} must be {bound}.")
    return value


def _parse_optional_int(raw: Any, name: str, *, min_val: int) -> int | None:
    if raw is None or str(raw).strip() == "":
        return None
    try:
        as_float = float(str(raw).strip())
        value = int(as_float)
    except ValueError as exc:
        raise PluginError(f"Invalid {name} value: {raw!r}") from exc
    if as_float != value or value < min_val:
        raise PluginError(f"{name} must be an integer >= {min_val}.")
    return value


def _parse_extra_json(raw: Any) -> dict[str, Any] | None:
    if raw is None or str(raw).strip() == "":
        return None
    if isinstance(raw, dict):
        return dict(raw)
    try:
        parsed = json.loads(str(raw))
    except json.JSONDecodeError as exc:
        raise PluginError(f"Invalid extra_json: {exc.msg}") from exc
    if not isinstance(parsed, dict):
        raise PluginError("extra_json must be a JSON object.")
    return parsed


def parse_settings(raw_options: dict[str, Any]) -> TranslateSettings:
    """Validate and parse raw plugin options once at the request boundary."""
    base_url = str(raw_options.get("base_url") or DEFAULT_BASE_URL).strip() or DEFAULT_BASE_URL
    endpoint = resolve_endpoint(base_url)
    api_key = str(raw_options.get("api_key") or "").strip()
    model = str(raw_options.get("model") or DEFAULT_MODEL).strip() or DEFAULT_MODEL
    source_language = canonical_language_code(str(raw_options.get("source_language") or "auto")) or "auto"
    target_language = canonical_language_code(str(raw_options.get("target_language") or "auto")) or "auto"
    first_language = canonical_language_code(str(raw_options.get("first_language") or DEFAULT_FIRST_LANGUAGE)) or DEFAULT_FIRST_LANGUAGE
    second_language = canonical_language_code(str(raw_options.get("second_language") or DEFAULT_SECOND_LANGUAGE)) or DEFAULT_SECOND_LANGUAGE
    dictionary_mode = _parse_bool(raw_options.get("dictionary_mode"), True)
    stream = _parse_bool(raw_options.get("stream"), False)
    insert_style = str(raw_options.get("insert_style") or "paragraph").strip().lower() or "paragraph"
    if insert_style not in ("paragraph", "blockquote"):
        insert_style = "paragraph"
    return TranslateSettings(
        base_url=base_url,
        endpoint=endpoint,
        api_key=api_key,
        model=model,
        source_language=source_language,
        target_language=target_language,
        first_language=first_language,
        second_language=second_language,
        dictionary_mode=dictionary_mode,
        stream=stream,
        insert_style=insert_style,
        context=str(raw_options.get("context") or ""),
        glossary=str(raw_options.get("glossary") or ""),
        style=str(raw_options.get("style") or ""),
        custom_prompt=str(raw_options.get("custom_prompt") or ""),
        temperature=_parse_optional_float(raw_options.get("temperature"), "temperature", min_val=0.0),
        top_p=_parse_optional_float(raw_options.get("top_p"), "top_p", min_val=0.0, max_val=1.0),
        max_tokens=_parse_optional_int(raw_options.get("max_tokens"), "max_tokens", min_val=1),
        extra_json=_parse_extra_json(raw_options.get("extra_json")),
        http_timeout_sec=_clamp_timeout(raw_options.get("http_timeout_sec")),
    )


def _require_api_key_if_public(settings: TranslateSettings) -> str:
    if settings.api_key:
        return settings.api_key
    parsed = validate_base_url(settings.endpoint)
    host = parsed.hostname or ""
    if not _is_local_or_lan_hostname(host):
        raise PluginError(
            "Missing api_key for public HTTPS endpoint. "
            "Configure API Key in plugin options, or use a local/LAN/Tailscale endpoint."
        )
    return ""


def parse_glossary(glossary_text: str) -> str:
    """Parse inline glossary lines into '{source} -> {target}' format."""
    if not glossary_text:
        return ""
    entries: list[str] = []
    for raw_line in glossary_text.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        match = _GLOSSARY_LINE_RE.match(line)
        if not match:
            continue
        src = match.group(1).strip()
        dst = match.group(2).strip()
        if src and dst:
            entries.append(f"{src} -> {dst}")
    return "\n".join(entries)


def build_translate_messages(
    source_text: str,
    target_lang_key: str,
    *,
    source_lang_key: str = "auto",
    context: str = "",
    glossary: str = "",
    style: str = "",
    custom_prompt: str = "",
    is_batch: bool = False,
) -> list[dict[str, str]]:
    """Build OpenAI-compatible system+user messages for faithful translation."""
    target_en, target_zh, _ = get_language_info(target_lang_key)
    source_canon = canonical_language_code(source_lang_key or "auto")
    if not source_canon or source_canon.lower() == "auto":
        source_name = "自动检测"
        source_label = "auto-detected source language"
    else:
        source_en, source_zh, _ = get_language_info(source_canon)
        source_name = source_zh
        source_label = f"{source_en} ({source_zh})"

    ctx = (context or "").strip()
    glossary_text = parse_glossary(glossary)
    sty = (style or "").strip()
    tmpl = (custom_prompt or "").strip()

    sys_rules = [
        "You are a professional translator.",
        "Output ONLY the translated text without explanations, commentary, or extra quotes.",
        "Preserve inline Markdown syntax (`code`, [text](url), **bold**, *italic*), variable names, and numbers verbatim.",
    ]
    if is_batch:
        sys_rules.append(
            f"The input contains multiple segments separated by {SEPARATOR}. "
            f"Preserve the exact same number and order of {SEPARATOR} delimiters; never translate, drop, or escape {SEPARATOR}."
        )
    system_prompt = " ".join(sys_rules)

    if tmpl:
        user_prompt = (
            tmpl.replace("{target_lang}", target_zh)
            .replace("{source_lang}", source_name)
            .replace("{source_text}", source_text)
            .replace("{context}", ctx)
            .replace("{glossary}", glossary_text)
            .replace("{style}", sty)
        )
        return [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": user_prompt},
        ]

    parts: list[str] = []
    if glossary_text:
        parts.append(f"Glossary (use these exact translations):\n{glossary_text}")
    if ctx:
        parts.append(f"Context:\n{ctx}")
    if sty:
        parts.append(f"Style requirement: {sty}")

    header = f"Translate the following text from {source_label} into {target_en} ({target_zh})."
    if is_batch:
        header += f" Keep every {SEPARATOR} delimiter unchanged."
    parts.append(f"{header}\n\n{source_text}")

    return [
        {"role": "system", "content": system_prompt},
        {"role": "user", "content": "\n\n".join(parts)},
    ]


def build_dictionary_messages(
    term: str,
    target_lang_key: str,
    *,
    source_lang_key: str = "auto",
    context: str = "",
    glossary: str = "",
    for_interleave: bool = False,
) -> list[dict[str, str]]:
    """Build Bob toDict-inspired structured Markdown dictionary lookup messages."""
    target_en, target_zh, _ = get_language_info(target_lang_key)
    source_canon = canonical_language_code(source_lang_key or "auto")
    src_desc = "auto-detect" if not source_canon or source_canon.lower() == "auto" else get_language_info(source_canon)[0]
    ctx = (context or "").strip()
    glossary_text = parse_glossary(glossary)

    if for_interleave:
        format_rules = (
            "Format as a compact contiguous Markdown entry with NO blank lines and NO headings (#/##):\n"
            "Line 1: **{term}** `/phonetic/` (UK/US IPA if applicable, or target-language reading/equivalent)\n"
            "Line 2+: `- **pos.** concise meanings` (group by part of speech, or core equivalents & nuance when translating from Chinese)\n"
            "Optional line: `- **词形/搭配**：inflections or common collocations`\n"
            "Final 2 lines: `- **例句**：source sentence — translation` (concise bilingual examples)"
        )
    else:
        format_rules = (
            "Format cleanly in Markdown inspired by a dictionary card (word, phonetics, parts, exchanges, examples):\n"
            "1. **Word / Phrase** with UK/US IPA phonetics (or target pronunciation/pinyin/kana when helpful).\n"
            "2. **词性与释义** (parts of speech and accurate meanings; for Chinese source terms, list core target-language equivalents with nuance).\n"
            "3. **词形变化 / 常用搭配** (plural, tense, comparative, or idiomatic collocations when applicable).\n"
            "4. **双语例句** (2 concise, natural example sentences with translations)."
        )

    system_prompt = (
        "You are a concise, accurate bilingual dictionary assistant. "
        f"Explain meanings in {target_en} ({target_zh}). "
        "Do not add conversational preamble or closing remarks.\n"
        + format_rules
    )

    user_parts = [f"Look up the following word or phrase (source language: {src_desc}, target language: {target_en}):\n{term}"]
    if glossary_text:
        user_parts.append(f"Glossary hints:\n{glossary_text}")
    if ctx:
        user_parts.append(f"Context:\n{ctx}")

    return [
        {"role": "system", "content": system_prompt},
        {"role": "user", "content": "\n\n".join(user_parts)},
    ]


def build_lesson_messages(text: str) -> list[dict[str, str]]:
    """Build the 6-section grammar & expression explanation messages."""
    sections = "、".join(LESSON_SECTIONS)
    user_prompt = (
        "你是一位经验丰富的外语教师。请对下面的文本进行深度解析，"
        f"使用清晰易懂的简体中文，并严格按以下 6 个 Markdown 二级标题分节输出（{sections}）：\n\n"
        "## 句式\n剖析主要句型结构与行文节奏。\n\n"
        "## 语法\n解释关键时态、从句、非谓语或特殊语法现象。\n\n"
        "## 固定结构\n列出值得复用的搭配、短语与衔接结构。\n\n"
        "## 核心词汇\n解释重点词汇的语境含义、词性及近义替换。\n\n"
        "## 典故\n若涉及文化背景、习语来源或典故请说明；若无则注明“本段无明显典故”。\n\n"
        "## 其他表达方式\n给出 2–3 种不同语气或正式程度的地道替代表达。\n\n"
        f"待解析文本：\n{text}"
    )
    return [
        {"role": "system", "content": "你是一位严谨、清晰的外语精讲老师，只输出结构化 Markdown 讲解。"},
        {"role": "user", "content": user_prompt},
    ]


def _apply_optional_params(
    payload: dict[str, Any],
    settings: TranslateSettings,
    *,
    default_max_tokens: int | None = None,
) -> None:
    if settings.temperature is not None:
        payload["temperature"] = settings.temperature
    if settings.top_p is not None:
        payload["top_p"] = settings.top_p
    if settings.max_tokens is not None:
        payload["max_tokens"] = settings.max_tokens
    elif default_max_tokens is not None:
        payload["max_tokens"] = default_max_tokens
    if settings.extra_json:
        payload.update(settings.extra_json)


def clean_model_output(raw: str) -> str:
    """Strip <think>...</think> reasoning blocks and surrounding whitespace."""
    if not raw:
        return ""
    return _THINK_TAG_RE.sub("", raw).strip()


def _check_finish_reason(finish_reason: Any) -> None:
    if finish_reason in ("content_filter", "sensitive"):
        raise PluginError(f"Model blocked output due to content filter (finish_reason={finish_reason}).")


def _raise_api_error(err: Any) -> None:
    if isinstance(err, dict):
        code = err.get("code", "")
        msg = err.get("message") or str(err)
        raise PluginError(f"API error ({code}): {msg}" if code else f"API error: {msg}")
    raise PluginError(f"API error: {err}")


def extract_translation(data: Any) -> str:
    """Extract and clean text from an OpenAI-compatible chat/completions JSON response."""
    if not isinstance(data, dict):
        raise PluginError("API returned a non-object JSON response.")

    err = data.get("error")
    if err:
        _raise_api_error(err)

    choices = data.get("choices")
    if isinstance(choices, list) and choices:
        first = choices[0]
        if isinstance(first, dict):
            _check_finish_reason(first.get("finish_reason"))
            message = first.get("message")
            if isinstance(message, dict) and isinstance(message.get("content"), str):
                content = clean_model_output(message["content"])
                if content:
                    return content
            if isinstance(first.get("text"), str):
                content = clean_model_output(first["text"])
                if content:
                    return content

    raise PluginError("API response did not contain output text in choices[0].message.content.")


def _parse_sse_stream(resp: Any) -> str:
    """Reassemble text chunks from an OpenAI-compatible SSE stream (ignoring reasoning_content)."""
    chunks: list[str] = []
    for raw_line in resp:
        line = raw_line.decode("utf-8", errors="replace").strip()
        if not line or line.startswith(":"):
            continue
        if not line.startswith("data:"):
            continue
        data_str = line[5:].strip()
        if not data_str:
            continue
        if data_str == "[DONE]":
            break
        try:
            event = json.loads(data_str)
        except json.JSONDecodeError as exc:
            raise PluginError(f"Invalid SSE JSON chunk: {exc.msg}") from exc
        if not isinstance(event, dict):
            continue
        if event.get("error"):
            _raise_api_error(event["error"])
        choices = event.get("choices")
        if not isinstance(choices, list) or not choices:
            continue
        first = choices[0]
        if not isinstance(first, dict):
            continue
        _check_finish_reason(first.get("finish_reason"))
        delta = first.get("delta")
        if isinstance(delta, dict) and isinstance(delta.get("content"), str):
            chunks.append(delta["content"])
            continue
        message = first.get("message")
        if isinstance(message, dict) and isinstance(message.get("content"), str):
            chunks.append(message["content"])

    content = clean_model_output("".join(chunks))
    if not content:
        raise PluginError("SSE stream completed without emitting any content.")
    return content


def post_chat_completions(
    url: str,
    payload: dict[str, Any],
    api_key: str,
    timeout_sec: float,
    *,
    stream: bool = False,
) -> str:
    """POST to an OpenAI-compatible /chat/completions endpoint with SSRF & redirect guards."""
    parsed = validate_base_url(url)
    host = parsed.hostname or ""
    port = parsed.port or (443 if parsed.scheme == "https" else 80)
    bypass_proxy = _check_resolved_ips(host, port, parsed.scheme)

    handlers: list[Any] = [_NoRedirectHandler()]
    if bypass_proxy:
        handlers.insert(0, urllib.request.ProxyHandler({}))
    opener = urllib.request.build_opener(*handlers)

    req_payload = dict(payload)
    if stream:
        req_payload["stream"] = True

    headers = {
        "Content-Type": "application/json",
        "Accept": "text/event-stream, application/json" if stream else "application/json",
    }
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"

    body = json.dumps(req_payload, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(url, data=body, headers=headers, method="POST")

    try:
        with opener.open(req, timeout=timeout_sec) as resp:
            if not stream:
                raw = resp.read().decode("utf-8", errors="replace")
            else:
                ctype = (resp.headers.get("Content-Type") or "").lower()
                if "text/event-stream" in ctype:
                    return _parse_sse_stream(resp)
                raw_bytes = resp.read()
                raw_text = raw_bytes.decode("utf-8", errors="replace")
                stripped = raw_text.lstrip()
                if "application/json" in ctype or (stripped.startswith("{") and not stripped.startswith("data:")):
                    raw = raw_text
                else:
                    return _parse_sse_stream(raw_bytes.splitlines())
    except urllib.error.HTTPError as exc:
        err_body = ""
        try:
            err_body = exc.read().decode("utf-8", errors="replace")[:500]
        except Exception:
            pass
        finally:
            exc.close()
        msg = f"HTTP {exc.code} {exc.reason}"
        if err_body:
            msg = f"{msg}: {err_body}"
        raise PluginError(scrub_secret(msg, api_key)) from exc
    except urllib.error.URLError as exc:
        raise PluginError(scrub_secret(f"Network error: {exc.reason}", api_key)) from exc
    except TimeoutError as exc:
        raise PluginError(scrub_secret(f"Request timed out after {timeout_sec}s", api_key)) from exc
    except PluginError as exc:
        raise PluginError(scrub_secret(str(exc), api_key)) from exc

    try:
        parsed_body = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise PluginError(scrub_secret(f"Invalid JSON from API: {exc.msg}", api_key)) from exc

    try:
        return extract_translation(parsed_body)
    except PluginError as exc:
        raise PluginError(scrub_secret(str(exc), api_key)) from exc


def _effective_timeout(settings: TranslateSettings, deadline: float | None) -> float:
    base = settings.http_timeout_sec
    if deadline is None:
        return base
    remaining = deadline - time.monotonic()
    if remaining <= 0.2:
        raise PluginError("Translation invocation timed out before finishing all paragraphs.")
    return max(0.5, min(base, remaining))


def _ensure_settings(options: dict[str, Any] | TranslateSettings) -> TranslateSettings:
    if isinstance(options, TranslateSettings):
        return options
    return parse_settings(options)


def call_translate_text(
    text: str,
    target_lang_key: str,
    options: dict[str, Any] | TranslateSettings,
    *,
    is_batch: bool = False,
    deadline: float | None = None,
) -> str:
    """Call OpenAI-compatible /chat/completions endpoint for translation."""
    settings = _ensure_settings(options)
    api_key = _require_api_key_if_public(settings)
    timeout_sec = _effective_timeout(settings, deadline)
    messages = build_translate_messages(
        text,
        target_lang_key,
        source_lang_key=settings.source_language,
        context=settings.context,
        glossary=settings.glossary,
        style=settings.style,
        custom_prompt=settings.custom_prompt,
        is_batch=is_batch,
    )
    payload: dict[str, Any] = {
        "model": settings.model,
        "messages": messages,
    }
    _apply_optional_params(payload, settings)
    return post_chat_completions(
        settings.endpoint,
        payload,
        api_key,
        timeout_sec,
        stream=settings.stream,
    )


def call_dictionary_lookup(
    term: str,
    target_lang_key: str,
    options: dict[str, Any] | TranslateSettings,
    *,
    for_interleave: bool = False,
    deadline: float | None = None,
) -> str:
    """Call OpenAI-compatible /chat/completions endpoint for Bob-style dictionary lookup."""
    if not term or not term.strip():
        raise PluginError("Input is empty; provide a word or phrase before running dict-lookup.")
    settings = _ensure_settings(options)
    api_key = _require_api_key_if_public(settings)
    timeout_sec = _effective_timeout(settings, deadline)
    messages = build_dictionary_messages(
        term.strip(),
        target_lang_key,
        source_lang_key=settings.source_language,
        context=settings.context,
        glossary=settings.glossary,
        for_interleave=for_interleave,
    )
    payload: dict[str, Any] = {
        "model": settings.model,
        "messages": messages,
    }
    _apply_optional_params(payload, settings, default_max_tokens=1024)
    return post_chat_completions(
        settings.endpoint,
        payload,
        api_key,
        timeout_sec,
        stream=settings.stream,
    )


def call_explain_english(text: str, options: dict[str, Any] | TranslateSettings) -> str:
    """Call OpenAI-compatible /chat/completions endpoint for 6-section study lesson."""
    if not text or not text.strip():
        raise PluginError("Block is empty; provide text before running explain-english.")
    settings = _ensure_settings(options)
    api_key = _require_api_key_if_public(settings)
    messages = build_lesson_messages(text)
    payload: dict[str, Any] = {
        "model": settings.model,
        "messages": messages,
    }
    _apply_optional_params(payload, settings, default_max_tokens=2048)
    return post_chat_completions(
        settings.endpoint,
        payload,
        api_key,
        settings.http_timeout_sec,
        stream=settings.stream,
    )


@dataclass
class MdBlock:
    kind: str  # "passthrough" | "blank" | "heading" | "list_item" | "prose" | "blockquote"
    lines: list[str]
    text: str = ""
    indent: str = ""
    child_indent: str = ""


def _is_translatable_text(text: str) -> bool:
    cleaned = _INLINE_CODE_RE.sub(" ", text)
    cleaned = _INLINE_URL_RE.sub(" ", cleaned)
    return any(ch.isalpha() for ch in cleaned) or _dominant_script(cleaned) != "none"


def _is_non_prose_line(line: str) -> bool:
    if not line.strip():
        return True
    if _FENCE_OPEN_RE.match(line):
        return True
    if line.lstrip().startswith("$$") or line.lstrip().startswith("<!--"):
        return True
    if _THEMATIC_BREAK_RE.match(line) or _TABLE_SEP_RE.match(line) or _TABLE_ROW_RE.match(line):
        return True
    if _PURE_IMAGE_RE.match(line) or _PURE_URL_RE.match(line):
        return True
    if _HEADING_RE.match(line) or _LIST_ITEM_RE.match(line) or _BLOCKQUOTE_RE.match(line):
        return True
    return False


def is_word_or_phrase(text: str) -> bool:
    """Return True if text is a standalone word or short phrase suited for dictionary lookup."""
    stripped = (text or "").strip()
    if not stripped or "\n" in stripped:
        return False
    if _is_non_prose_line(stripped):
        return False
    if any(sym in stripped for sym in _CODE_SYMBOLS):
        return False
    if stripped[-1] in _SENTENCE_END_CHARS:
        return False
    if any(ch in _CLAUSE_SEP_CHARS for ch in stripped):
        return False
    if not _is_translatable_text(stripped):
        return False

    script = _dominant_script(stripped)
    if script in ("cjk", "ja", "ko"):
        return 1 <= len(stripped) <= 12 and len(stripped.split()) <= 2
    return 1 <= len(stripped.split()) <= 4 and len(stripped) <= 48


def classify_input(blocks: list[MdBlock]) -> InputKind:
    non_blank = [b for b in blocks if b.kind != "blank"]
    if len(non_blank) == 1 and non_blank[0].kind == "prose":
        if is_word_or_phrase(non_blank[0].text):
            return InputKind.WORD_OR_PHRASE
        return InputKind.PARAGRAPH
    return InputKind.DOCUMENT


def parse_markdown_blocks(markdown: str) -> list[MdBlock]:
    """Split Markdown into lossless blocks keeping code/math/front-matter/comments intact."""
    if not markdown:
        return []

    lines = markdown.splitlines(keepends=False)
    n = len(lines)
    i = 0
    blocks: list[MdBlock] = []

    # YAML front matter at very top of document
    if lines and lines[0].strip() == "---":
        j = 1
        while j < n and lines[j].strip() not in ("---", "..."):
            j += 1
        if j < n:
            blocks.append(MdBlock("passthrough", lines[0 : j + 1]))
            i = j + 1

    while i < n:
        line = lines[i]

        # Blank line
        if not line.strip():
            j = i + 1
            while j < n and not lines[j].strip():
                j += 1
            blocks.append(MdBlock("blank", lines[i:j]))
            i = j
            continue

        # Fenced code block (``` or ~~~)
        fence_match = _FENCE_OPEN_RE.match(line)
        if fence_match:
            fence = fence_match.group(2)
            fence_char = fence[0]
            fence_len = len(fence)
            close_re = re.compile(rf"^\s*{re.escape(fence_char)}{{{fence_len},}}\s*$")
            j = i + 1
            while j < n and not close_re.match(lines[j]):
                j += 1
            if j < n:
                j += 1
            blocks.append(MdBlock("passthrough", lines[i:j]))
            i = j
            continue

        # Display math block $$...$$
        if line.lstrip().startswith("$$"):
            stripped = line.strip()
            if stripped != "$$" and stripped.endswith("$$") and len(stripped) >= 4:
                blocks.append(MdBlock("passthrough", [line]))
                i += 1
                continue
            j = i + 1
            while j < n and "$$" not in lines[j]:
                j += 1
            if j < n:
                j += 1
            blocks.append(MdBlock("passthrough", lines[i:j]))
            i = j
            continue

        # HTML comment <!-- ... -->
        if line.lstrip().startswith("<!--"):
            if "-->" in line:
                blocks.append(MdBlock("passthrough", [line]))
                i += 1
                continue
            j = i + 1
            while j < n and "-->" not in lines[j]:
                j += 1
            if j < n:
                j += 1
            blocks.append(MdBlock("passthrough", lines[i:j]))
            i = j
            continue

        # Pipe-less GFM table: header line containing '|' immediately followed by separator row
        if (
            "|" in line
            and i + 1 < n
            and _TABLE_SEP_RE.match(lines[i + 1])
        ):
            j = i + 2
            while j < n and lines[j].strip() and "|" in lines[j]:
                j += 1
            blocks.append(MdBlock("passthrough", lines[i:j]))
            i = j
            continue

        # Thematic break, table row/separator, pure image, pure URL
        if (
            _THEMATIC_BREAK_RE.match(line)
            or _TABLE_SEP_RE.match(line)
            or _TABLE_ROW_RE.match(line)
            or _PURE_IMAGE_RE.match(line)
            or _PURE_URL_RE.match(line)
        ):
            blocks.append(MdBlock("passthrough", [line]))
            i += 1
            continue

        # Heading
        heading_match = _HEADING_RE.match(line)
        if heading_match:
            indent = heading_match.group(1)
            text = heading_match.group(4).strip()
            blocks.append(
                MdBlock("heading", [line], text=text, indent=indent, child_indent=indent)
            )
            i += 1
            continue

        # Blockquote (kept as passthrough; also inspected by idempotency guard)
        bq_match = _BLOCKQUOTE_RE.match(line)
        if bq_match:
            indent = bq_match.group(1)
            bq_lines = [line]
            bq_text_parts = [bq_match.group(2)]
            j = i + 1
            while j < n:
                nxt = _BLOCKQUOTE_RE.match(lines[j])
                if not nxt:
                    break
                bq_lines.append(lines[j])
                bq_text_parts.append(nxt.group(2))
                j += 1
            blocks.append(
                MdBlock(
                    "blockquote",
                    bq_lines,
                    text="\n".join(bq_text_parts).strip(),
                    indent=indent,
                    child_indent=indent,
                )
            )
            i = j
            continue

        # List item
        list_match = _LIST_ITEM_RE.match(line)
        if list_match:
            indent = list_match.group(1)
            marker = list_match.group(2)
            spacing = list_match.group(3)
            child_indent = indent + " " * (len(marker) + len(spacing))
            item_lines = [line]
            text_parts = [list_match.group(4)]
            j = i + 1
            while j < n and lines[j].strip():
                if _is_non_prose_line(lines[j]):
                    break
                item_lines.append(lines[j])
                text_parts.append(lines[j].strip())
                j += 1
            blocks.append(
                MdBlock(
                    "list_item",
                    item_lines,
                    text=" ".join(p.strip() for p in text_parts if p.strip()),
                    indent=indent,
                    child_indent=child_indent,
                )
            )
            i = j
            continue

        # Prose paragraph
        prose_lines = [line]
        indent = line[: len(line) - len(line.lstrip())]
        j = i + 1
        while j < n and lines[j].strip():
            if _is_non_prose_line(lines[j]):
                break
            prose_lines.append(lines[j])
            j += 1
        text = "\n".join(pl.strip() for pl in prose_lines).strip()
        blocks.append(
            MdBlock("prose", prose_lines, text=text, indent=indent, child_indent=indent)
        )
        i = j

    return blocks


def _next_non_blank_index(blocks: list[MdBlock], idx: int) -> int | None:
    j = idx + 1
    while j < len(blocks) and blocks[j].kind == "blank":
        j += 1
    return j if j < len(blocks) else None


def _is_already_translated(
    blocks: list[MdBlock],
    idx: int,
    target_key: str,
    insert_style: str,
) -> bool:
    """Idempotency guard to avoid double-translating already interleaved blocks."""
    next_idx = _next_non_blank_index(blocks, idx)
    if next_idx is None:
        return False
    nxt = blocks[next_idx]
    if nxt.kind == "blockquote":
        if _target_matches_script(target_key, _dominant_script(nxt.text)):
            return True
    if insert_style == "paragraph" and nxt.kind == "prose":
        cur = blocks[idx]
        if cur.kind in ("prose", "heading") and nxt.indent == cur.indent:
            if _target_matches_script(target_key, _dominant_script(nxt.text)):
                return True
        if cur.kind == "list_item" and nxt.indent == cur.child_indent:
            if _target_matches_script(target_key, _dominant_script(nxt.text)):
                return True
    return False


def _format_translation(translation: str, block: MdBlock, insert_style: str) -> list[str]:
    indent = block.child_indent if block.kind == "list_item" else block.indent
    out_lines: list[str] = []
    for raw_line in translation.splitlines():
        if insert_style == "blockquote":
            out_lines.append(f"{indent}> {raw_line}" if raw_line else f"{indent}>")
        else:
            out_lines.append(f"{indent}{raw_line}" if raw_line else "")
    return out_lines


def _format_dictionary_interleave(dict_md: str, indent: str, insert_style: str) -> list[str]:
    """Collapse blank lines and keep dictionary output as one tight Markdown block."""
    compact_lines = [ln.rstrip() for ln in dict_md.splitlines() if ln.strip()]
    out_lines: list[str] = []
    for line in compact_lines:
        if insert_style == "blockquote":
            out_lines.append(f"{indent}> {line}")
        else:
            normalized = _MD_BULLET_PREFIX_RE.sub(r"\1• ", line)
            out_lines.append(f"{indent}{normalized}")
    return out_lines


def _is_dictionary_already_interleaved(
    non_blank: list[tuple[int, MdBlock]],
    settings: TranslateSettings,
) -> bool:
    if len(non_blank) != 2:
        return False
    b0 = non_blank[0][1]
    b1 = non_blank[1][1]
    if b0.kind != "prose" or not is_word_or_phrase(b0.text):
        return False
    if b1.kind not in ("blockquote", "prose", "list_item"):
        return False
    target_key = resolve_target(
        settings.target_language,
        b0.text,
        settings.first_language,
        settings.second_language,
    )
    return _target_matches_script(target_key, _dominant_script(b1.text)) or "**" in b1.text


def interleave_translate_markdown(content: str, options: dict[str, Any]) -> str:
    """Translate Markdown paragraphs bidirectionally and interleave translations losslessly."""
    if not content or not content.strip():
        return content

    settings = parse_settings(options)
    trailing_newline = content.endswith("\n")
    blocks = parse_markdown_blocks(content)
    deadline = time.monotonic() + INVOCATION_DEADLINE_SEC

    if settings.dictionary_mode:
        non_blank = [(idx, blk) for idx, blk in enumerate(blocks) if blk.kind != "blank"]
        if _is_dictionary_already_interleaved(non_blank, settings):
            return content
        if classify_input(blocks) == InputKind.WORD_OR_PHRASE:
            idx, blk = non_blank[0]
            target_key = resolve_target(
                settings.target_language,
                blk.text,
                settings.first_language,
                settings.second_language,
            )
            dict_md = call_dictionary_lookup(
                blk.text,
                target_key,
                settings,
                for_interleave=True,
                deadline=deadline,
            )
            formatted = _format_dictionary_interleave(dict_md, blk.indent, settings.insert_style)
            output_lines: list[str] = []
            for cur_idx, cur_blk in enumerate(blocks):
                output_lines.extend(cur_blk.lines)
                if cur_idx == idx:
                    output_lines.append("")
                    output_lines.extend(formatted)
            result = "\n".join(output_lines)
            if trailing_newline:
                result += "\n"
            return result or content

    # Identify blocks needing translation, skipping both halves of existing interleaved pairs.
    pending: list[tuple[int, str]] = []  # (block_index, target_lang_key)
    skip_indices: set[int] = set()
    for idx, block in enumerate(blocks):
        if idx in skip_indices:
            continue
        if block.kind not in ("prose", "heading", "list_item"):
            continue
        if not _is_translatable_text(block.text):
            continue
        target_key = resolve_target(
            settings.target_language,
            block.text,
            settings.first_language,
            settings.second_language,
        )
        if _is_already_translated(blocks, idx, target_key, settings.insert_style):
            next_idx = _next_non_blank_index(blocks, idx)
            if next_idx is not None:
                skip_indices.add(next_idx)
            continue
        pending.append((idx, target_key))

    if not pending:
        return content

    translations: dict[int, str] = {}
    # Group by target language for bounded <SEP> batching (skip texts containing literal <SEP>)
    batches: dict[str, list[tuple[int, str]]] = {}
    singles: list[tuple[int, str, str]] = []
    for idx, target_key in pending:
        text = blocks[idx].text
        if SEPARATOR in text:
            singles.append((idx, target_key, text))
        else:
            batches.setdefault(target_key, []).append((idx, text))

    for target_key, items in batches.items():
        for start in range(0, len(items), MAX_BATCH_SIZE):
            chunk = items[start : start + MAX_BATCH_SIZE]
            if len(chunk) == 1:
                idx, text = chunk[0]
                translations[idx] = call_translate_text(
                    text, target_key, settings, is_batch=False, deadline=deadline
                )
                continue

            joined = f"\n{SEPARATOR}\n".join(text for _, text in chunk)
            batch_result = call_translate_text(
                joined, target_key, settings, is_batch=True, deadline=deadline
            )
            parts = [p.strip() for p in batch_result.split(SEPARATOR)]
            if len(parts) == len(chunk) and all(parts):
                for (idx, _), part in zip(chunk, parts):
                    translations[idx] = part
            else:
                # Automatic per-paragraph fallback so alignment never corrupts
                for idx, text in chunk:
                    translations[idx] = call_translate_text(
                        text, target_key, settings, is_batch=False, deadline=deadline
                    )

    for idx, target_key, text in singles:
        translations[idx] = call_translate_text(
            text, target_key, settings, is_batch=False, deadline=deadline
        )

    # Reconstruct Markdown losslessly
    output_lines = []
    for idx, block in enumerate(blocks):
        output_lines.extend(block.lines)
        if idx in translations:
            translated_lines = _format_translation(translations[idx], block, settings.insert_style)
            output_lines.append("")
            output_lines.extend(translated_lines)

    result = "\n".join(output_lines)
    if trailing_newline:
        result += "\n"
    return result or content


def _extract_options(req: dict[str, Any]) -> dict[str, Any]:
    options: dict[str, Any] = {}
    top_opts = req.get("options")
    if isinstance(top_opts, dict):
        options.update(top_opts)
    args = req.get("args")
    if isinstance(args, dict):
        nested = args.get("options")
        if isinstance(nested, dict):
            options.update(nested)
        for k, v in args.items():
            if k != "options" and not str(k).startswith("_"):
                options[k] = v
    return options


def _extract_focus_text(req: dict[str, Any]) -> str:
    selection = req.get("selection")
    if isinstance(selection, str) and selection.strip():
        return selection.strip()
    args = req.get("args")
    if isinstance(args, dict):
        arg_sel = args.get("_selection")
        if isinstance(arg_sel, str) and arg_sel.strip():
            return arg_sel.strip()
    content = req.get("content")
    if isinstance(content, str):
        return content
    return ""


def handle_request(req: dict[str, Any]) -> dict[str, Any]:
    """Handle one worker NDJSON request object and return a response dict."""
    slot = str(req.get("slot") or "")
    action = str(req.get("action") or "")
    content = str(req.get("content") or "")
    options = _extract_options(req)

    if action == "interleave-translate" or (not action and slot == "transform"):
        new_text = interleave_translate_markdown(content, options)
        if content and not new_text:
            new_text = content
        return {"kind": "replace_content", "content": new_text}

    if action == "preview-bi-diff":
        new_text = interleave_translate_markdown(content, options)
        if content and not new_text:
            new_text = content
        return {
            "kind": "view",
            "title": "Bilingual Translation Preview",
            "view": {
                "kind": "diff",
                "before": content,
                "after": new_text,
                "before_label": "Original",
                "after_label": "Bilingual",
            },
        }

    if action == "dict-lookup":
        focus_text = _extract_focus_text(req)
        if not focus_text.strip():
            raise PluginError("Input is empty; provide a word or phrase before running dict-lookup.")
        settings = parse_settings(options)
        target_key = resolve_target(
            settings.target_language,
            focus_text,
            settings.first_language,
            settings.second_language,
        )
        dict_md = call_dictionary_lookup(focus_text, target_key, settings, for_interleave=False)
        first_line = focus_text.strip().splitlines()[0].strip()
        preview = (first_line[:24].rstrip() + "...") if len(first_line) > 24 else first_line
        return {
            "kind": "view",
            "title": f"Dictionary · {preview}",
            "view": {
                "kind": "markdown",
                "markdown": dict_md,
            },
        }

    if action == "explain-english":
        focus_text = _extract_focus_text(req)
        lesson_md = call_explain_english(focus_text, options)
        return {
            "kind": "view",
            "title": "语法与表达精讲",
            "view": {
                "kind": "markdown",
                "markdown": lesson_md,
            },
        }

    raise PluginError(f"Unknown action {action!r} for slot {slot!r}.")


def main() -> int:
    for line in sys.stdin:
        stripped = line.strip()
        if not stripped:
            continue
        api_key = ""
        try:
            req = json.loads(stripped)
            if not isinstance(req, dict):
                raise PluginError("Request must be a JSON object.")
            opts = _extract_options(req)
            api_key = str(opts.get("api_key") or "").strip()
            resp = _scrub_json_tree(handle_request(req), api_key)
        except Exception as exc:
            err_msg = scrub_secret(str(exc), api_key)
            sys.stderr.write(err_msg + "\n")
            sys.stderr.flush()
            resp = {"kind": "error", "error": err_msg}
        sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
        sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
