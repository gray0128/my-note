#!/usr/bin/env python3
from __future__ import annotations

from dataclasses import dataclass
import json
import os
import re
import subprocess
import sys
import time
from typing import Any
import urllib.parse

PLUGIN_ID = "micro-handoff"
HANDOFF_SCHEMA = "mynote-handoff/v1"
MAX_EPHEMERAL_BYTES = 256 * 1024
MAX_TITLE_CHARS = 80
MAX_BODY_CHARS = 240
MAX_SENDER_CHARS = 64
CLI_SUBPROCESS_TIMEOUT_SEC = 4.5
NOTIFY_SUBPROCESS_TIMEOUT_SEC = 2.0

ALLOWED_URL_SCHEMES = frozenset({"http", "https"})

BIDI_OVERRIDE_CODEPOINTS = frozenset((*range(0x202A, 0x202F), *range(0x2066, 0x206A)))

KNOWN_NON_HTTP_URI_SCHEMES = frozenset(
    {
        "javascript",
        "data",
        "vbscript",
        "file",
        "ssh",
        "scp",
        "sftp",
        "smb",
        "ftp",
        "ftps",
        "ws",
        "wss",
        "mailto",
        "tel",
        "sms",
        "about",
        "blob",
        "jar",
        "view-source",
        "chrome",
        "chrome-extension",
        "edge",
        "moz-extension",
        "safari-extension",
        "magnet",
        "webcal",
        "itms",
        "itms-apps",
        "shortcuts",
        "irc",
        "ldap",
        "ldaps",
        "vnc",
        "rdp",
        "gopher",
        "telnet",
    }
)

AUTHORITY_URI_RE = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*://")
SCHEME_PREFIX_RE = re.compile(r"^([A-Za-z][A-Za-z0-9+.-]{0,31}):")
MARKDOWN_SINGLE_LINK_RE = re.compile(r"^\[([^\]]*)\]\(([\s\S]+)\)$")

MACOS_JXA_NOTIFY_SCRIPT = (
    "const app = Application.currentApplication(); "
    "app.includeStandardAdditions = true; "
    "const a = $.NSProcessInfo.processInfo.arguments; "
    "app.displayNotification(ObjC.unwrap(a.objectAtIndex(6)), "
    "{ withTitle: ObjC.unwrap(a.objectAtIndex(5)) });"
)


class HandoffError(Exception):
    def __init__(self, message: str, *, code: str = "PLUGIN_EXECUTION_FAILED", exit_code: int = 7) -> None:
        super().__init__(message)
        self.code = code
        self.exit_code = exit_code


@dataclass(frozen=True)
class HandoffOptions:
    desktop_notify: bool
    sender_label: str


@dataclass(frozen=True)
class OutgoingHandoff:
    kind: str
    title: str
    url: str | None
    message: str
    sender: str
    created_at_ms: int

    def to_envelope_dict(self) -> dict[str, Any]:
        return {
            "schema": HANDOFF_SCHEMA,
            "kind": self.kind,
            "title": self.title,
            "url": self.url,
            "message": self.message,
            "sender": self.sender,
            "created_at_ms": self.created_at_ms,
        }


@dataclass(frozen=True)
class SanitizedIncomingHandoff:
    kind: str
    safe_title: str
    safe_body: str
    safe_url: str | None
    safe_sender: str


def strip_unsafe_chars(raw: str) -> str:
    return "".join(
        ch
        for ch in raw
        if not (ord(ch) <= 0x1F or ord(ch) == 0x7F or ord(ch) in BIDI_OVERRIDE_CODEPOINTS)
    )


def strip_note_control_chars(raw: str) -> str:
    normalized = raw.replace("\r\n", "\n").replace("\r", "\n")
    return "".join(
        ch
        for ch in normalized
        if ch in ("\n", "\t")
        or not (ord(ch) <= 0x1F or ord(ch) == 0x7F or ord(ch) in BIDI_OVERRIDE_CODEPOINTS)
    )


def truncate_chars(text: str, max_chars: int) -> str:
    if len(text) <= max_chars:
        return text
    if max_chars <= 3:
        return text[:max_chars]
    return text[: max_chars - 3] + "..."


def validate_http_url(raw_url: str) -> str:
    if not isinstance(raw_url, str) or not raw_url:
        raise HandoffError("URL must be a non-empty http:// or https:// string")
    if any(
        ord(ch) <= 0x20 or ord(ch) == 0x7F or ch.isspace() or ord(ch) in BIDI_OVERRIDE_CODEPOINTS
        for ch in raw_url
    ):
        raise HandoffError("URL contains forbidden control, bidi, or whitespace characters")

    try:
        split = urllib.parse.urlsplit(raw_url)
        port = split.port
    except ValueError as exc:
        raise HandoffError(f"invalid URL syntax: {exc}") from exc

    scheme = split.scheme.lower()
    if scheme not in ALLOWED_URL_SCHEMES:
        raise HandoffError(
            f"unsupported URI scheme '{split.scheme or '<empty>'}' (only http:// and https:// are allowed)"
        )
    if not raw_url.lower().startswith(("http://", "https://")):
        raise HandoffError("URL must begin with explicit 'http://' or 'https://' authority prefix")
    if not split.netloc or not split.hostname:
        raise HandoffError("HTTP(S) URL must contain a non-empty netloc and hostname")
    if "\\" in split.netloc:
        raise HandoffError("HTTP(S) URL authority must not contain backslashes")
    if any(
        ord(ch) <= 0x20 or ord(ch) == 0x7F or ch.isspace() or ord(ch) in BIDI_OVERRIDE_CODEPOINTS
        for ch in split.netloc
    ):
        raise HandoffError("HTTP(S) URL netloc contains forbidden control or whitespace characters")
    if port is not None and not (1 <= port <= 65535):
        raise HandoffError(f"invalid TCP port {port} in URL")

    return raw_url


def looks_like_uri_payload(raw_text: str) -> bool:
    probe = "".join(
        ch
        for ch in raw_text.lstrip()
        if not (ord(ch) <= 0x1F or ord(ch) == 0x7F or ord(ch) in BIDI_OVERRIDE_CODEPOINTS)
    )
    if not probe:
        return False
    if AUTHORITY_URI_RE.match(probe):
        return True
    m = SCHEME_PREFIX_RE.match(probe)
    if not m:
        return False
    scheme = m.group(1).lower()
    if scheme in ALLOWED_URL_SCHEMES or scheme in KNOWN_NON_HTTP_URI_SCHEMES:
        return True
    if scheme.startswith(("ms-", "x-")):
        return True
    return False


def parse_bool_option(raw: Any, key: str, default: bool) -> bool:
    if raw is None:
        return default
    if isinstance(raw, bool):
        return raw
    if isinstance(raw, str) and raw.strip().lower() in ("true", "false"):
        return raw.strip().lower() == "true"
    raise HandoffError(f"option '{key}' must be a boolean")


def parse_int_ms(raw: Any, key: str, default: int) -> int:
    if raw is None:
        return default
    if isinstance(raw, bool):
        raise HandoffError(f"option '{key}' must be an integer millisecond timestamp")
    if isinstance(raw, int):
        val = raw
    elif isinstance(raw, float) and raw.is_integer():
        val = int(raw)
    elif isinstance(raw, str) and re.match(r"^\d+$", raw.strip()):
        val = int(raw.strip(), 10)
    else:
        raise HandoffError(f"option '{key}' must be an integer millisecond timestamp")
    if val < 0 or val > 9_999_999_999_999:
        raise HandoffError(f"option '{key}' out of valid timestamp range")
    return val


def parse_options(raw_args: Any) -> tuple[HandoffOptions, dict[str, Any]]:
    if raw_args is None:
        args: dict[str, Any] = {}
    elif isinstance(raw_args, dict):
        args = raw_args
    else:
        raise HandoffError("request 'args' must be a JSON object")

    desktop_notify = parse_bool_option(args.get("desktop_notify"), "desktop_notify", False)

    raw_sender_opt = args.get("sender_label")
    if raw_sender_opt is None:
        sender_label = ""
    elif isinstance(raw_sender_opt, str):
        sender_label = truncate_chars(strip_unsafe_chars(raw_sender_opt).strip(), MAX_SENDER_CHARS)
    else:
        raise HandoffError("option 'sender_label' must be a string")

    return HandoffOptions(desktop_notify=desktop_notify, sender_label=sender_label), args


def _derive_default_title(kind: str, validated_url: str | None, message: str, sender: str) -> str:
    if kind == "url" and validated_url is not None:
        host = urllib.parse.urlsplit(validated_url).hostname or ""
        clean_host = strip_unsafe_chars(host).strip()
        if clean_host:
            return truncate_chars(f"Handoff: {clean_host}", MAX_TITLE_CHARS)
        return "Handoff URL"

    for line in message.splitlines():
        clean_line = strip_unsafe_chars(line).strip()
        if clean_line:
            return truncate_chars(clean_line, MAX_TITLE_CHARS)

    if sender:
        return truncate_chars(f"Handoff from {sender}", MAX_TITLE_CHARS)
    return "Handoff Note"


def build_outgoing_handoff(content: str, opts: HandoffOptions, args: dict[str, Any]) -> tuple[OutgoingHandoff, bytes]:
    raw_kind_arg = args.get("kind")
    if raw_kind_arg is not None:
        if not isinstance(raw_kind_arg, str) or raw_kind_arg.strip() not in ("url", "note"):
            raise HandoffError("argument 'kind' must be 'url' or 'note'")
        explicit_kind: str | None = raw_kind_arg.strip()
    else:
        explicit_kind = None

    raw_url_arg = args.get("url")
    raw_msg_arg = args.get("message")
    raw_title_arg = args.get("title")
    raw_sender_arg = args.get("sender")

    if raw_msg_arg is not None and not isinstance(raw_msg_arg, str):
        raise HandoffError("argument 'message' must be a string")
    if raw_title_arg is not None and not isinstance(raw_title_arg, str):
        raise HandoffError("argument 'title' must be a string")
    if raw_sender_arg is not None and not isinstance(raw_sender_arg, str):
        raise HandoffError("argument 'sender' must be a string")

    sender = (
        truncate_chars(strip_unsafe_chars(raw_sender_arg).strip(), MAX_SENDER_CHARS)
        if raw_sender_arg is not None
        else opts.sender_label
    )
    default_now = int(time.time() * 1000)
    raw_ts = args.get("created_at_ms") if "created_at_ms" in args else args.get("now_ms")
    created_at_ms = parse_int_ms(raw_ts, "created_at_ms", default_now)

    kind: str
    validated_url: str | None
    title_candidate: str | None = raw_title_arg
    message_candidate: str | None = raw_msg_arg

    if raw_url_arg is not None:
        if not isinstance(raw_url_arg, str):
            raise HandoffError("argument 'url' must be an http:// or https:// string")
        if explicit_kind == "note":
            raise HandoffError("conflicting arguments: kind='note' cannot be combined with 'url'")
        validated_url = validate_http_url(raw_url_arg)
        kind = "url"
        if message_candidate is None:
            body_trimmed = content.strip()
            message_candidate = "" if body_trimmed == validated_url else body_trimmed
    else:
        trimmed_for_json = content.strip()
        parsed_env: dict[str, Any] | None = None
        if trimmed_for_json.startswith("{"):
            try:
                maybe_obj = json.loads(trimmed_for_json)
                if isinstance(maybe_obj, dict) and maybe_obj.get("schema") == HANDOFF_SCHEMA:
                    parsed_env = maybe_obj
            except json.JSONDecodeError:
                parsed_env = None

        if parsed_env is not None:
            env_kind = parsed_env.get("kind")
            env_url = parsed_env.get("url")
            if env_kind not in ("url", "note", None):
                raise HandoffError(f"invalid handoff kind '{env_kind}' in {HANDOFF_SCHEMA} JSON")
            if env_url is not None and not isinstance(env_url, str):
                raise HandoffError("handoff 'url' field must be a string or null")

            effective_kind = explicit_kind or (env_kind if isinstance(env_kind, str) else None)
            if effective_kind == "url" or (isinstance(env_url, str) and env_url != ""):
                if not isinstance(env_url, str) or not env_url:
                    raise HandoffError("handoff with kind='url' requires a valid http(s):// 'url'")
                validated_url = validate_http_url(env_url)
                kind = "url"
            else:
                validated_url = None
                kind = "note"

            if title_candidate is None and isinstance(parsed_env.get("title"), str):
                title_candidate = parsed_env["title"]
            if message_candidate is None and isinstance(parsed_env.get("message"), str):
                message_candidate = parsed_env["message"]
            if raw_sender_arg is None and isinstance(parsed_env.get("sender"), str) and parsed_env["sender"].strip():
                sender = truncate_chars(strip_unsafe_chars(parsed_env["sender"]).strip(), MAX_SENDER_CHARS)
            if raw_ts is None and isinstance(parsed_env.get("created_at_ms"), int) and not isinstance(
                parsed_env.get("created_at_ms"), bool
            ):
                created_at_ms = parse_int_ms(parsed_env["created_at_ms"], "created_at_ms", default_now)
        else:
            line_stripped = content.strip(" \r\n")
            md_match = (
                MARKDOWN_SINGLE_LINK_RE.match(line_stripped)
                if "\n" not in line_stripped and "\r" not in line_stripped and explicit_kind != "note"
                else None
            )
            if md_match is not None:
                md_label, md_target = md_match.group(1), md_match.group(2)
                validated_url = validate_http_url(md_target)
                kind = "url"
                if title_candidate is None and md_label.strip():
                    title_candidate = md_label.strip()
                if message_candidate is None:
                    message_candidate = ""
            elif explicit_kind == "url":
                candidate_url = line_stripped if line_stripped else (message_candidate or "")
                validated_url = validate_http_url(candidate_url)
                kind = "url"
                if message_candidate is None or message_candidate == validated_url:
                    message_candidate = ""
            elif explicit_kind != "note" and line_stripped and looks_like_uri_payload(line_stripped):
                validated_url = validate_http_url(line_stripped)
                kind = "url"
                if message_candidate is None:
                    message_candidate = ""
            elif (
                explicit_kind != "note"
                and not line_stripped
                and message_candidate is not None
                and looks_like_uri_payload(message_candidate.rstrip("\r\n"))
            ):
                validated_url = validate_http_url(message_candidate.rstrip("\r\n"))
                kind = "url"
                message_candidate = ""
            else:
                kind = "note"
                validated_url = None
                if message_candidate is None:
                    message_candidate = content

    if kind == "url":
        clean_message = strip_unsafe_chars(message_candidate or "").strip()
    else:
        clean_message = strip_note_control_chars(message_candidate or "").strip()
        if not clean_message:
            raise HandoffError("handoff payload is empty; provide non-empty content, args.url, or args.message")

    clean_title = strip_unsafe_chars(title_candidate or "").strip()
    if clean_title:
        final_title = truncate_chars(clean_title, MAX_TITLE_CHARS)
    else:
        final_title = _derive_default_title(kind, validated_url, clean_message, sender)

    handoff = OutgoingHandoff(
        kind=kind,
        title=final_title,
        url=validated_url,
        message=clean_message,
        sender=sender,
        created_at_ms=created_at_ms,
    )
    encoded = json.dumps(handoff.to_envelope_dict(), ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if len(encoded) > MAX_EPHEMERAL_BYTES:
        raise HandoffError(
            f"handoff envelope ({len(encoded)} bytes) exceeds 256 KiB ephemeral limit ({MAX_EPHEMERAL_BYTES} bytes)"
        )
    return handoff, encoded


def validate_mynote_bin(raw_bin: str) -> str:
    trimmed = raw_bin.strip()
    if not trimmed:
        raise HandoffError("MYNOTE_BIN environment variable is missing or empty")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in trimmed):
        raise HandoffError("MYNOTE_BIN contains forbidden control characters")
    leaf = os.path.basename(trimmed.replace("\\", "/")).strip().rstrip(" .").lower()
    stem, ext = os.path.splitext(leaf)
    if not stem or ext in (".bat", ".cmd") or stem == "cmd":
        raise HandoffError(f"MYNOTE_BIN forbids batch scripts and command interpreters: '{trimmed}'")
    return trimmed


def push_ephemeral_via_cli(encoded_envelope: bytes, environ: dict[str, str] | None = None) -> dict[str, Any]:
    env_map = dict(os.environ if environ is None else environ)
    mynote_bin = validate_mynote_bin(env_map.get("MYNOTE_BIN", ""))

    run_kwargs: dict[str, Any] = {}
    if os.name == "nt":
        run_kwargs["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)

    try:
        completed = subprocess.run(
            [mynote_bin, "clip", "push", "--ephemeral", "--stdin", "--json"],
            input=encoded_envelope,
            capture_output=True,
            env=env_map,
            shell=False,
            timeout=CLI_SUBPROCESS_TIMEOUT_SEC,
            **run_kwargs,
        )
    except subprocess.TimeoutExpired as exc:
        raise HandoffError(
            f"MYNOTE_BIN clip push --ephemeral timed out after {CLI_SUBPROCESS_TIMEOUT_SEC}s",
            code="PLUGIN_RESOURCE_EXCEEDED",
        ) from exc
    except OSError as exc:
        raise HandoffError(f"failed to invoke MYNOTE_BIN clip push --ephemeral: {exc}") from exc

    stdout_text = completed.stdout.decode("utf-8", errors="replace").strip()
    stderr_text = completed.stderr.decode("utf-8", errors="replace").strip()

    parsed: dict[str, Any] | None = None
    if stdout_text:
        try:
            maybe_json = json.loads(stdout_text)
            if isinstance(maybe_json, dict):
                parsed = maybe_json
        except json.JSONDecodeError:
            parsed = None

    if completed.returncode == 0 and parsed is not None and parsed.get("ok") is True:
        data = parsed.get("data")
        return data if isinstance(data, dict) else {}

    err_obj = parsed.get("error") if isinstance(parsed, dict) and isinstance(parsed.get("error"), dict) else {}
    err_code = str(err_obj.get("code") or "CLIP_PUSH_FAILED")
    err_msg = str(err_obj.get("message") or stderr_text or stdout_text or "ephemeral clip push failed")
    exit_code = completed.returncode if completed.returncode != 0 else 7
    raise HandoffError(f"{err_code}: {err_msg}", code=err_code, exit_code=exit_code)


def extract_ephemeral_event_text(req: dict[str, Any]) -> str | None:
    ev = req.get("event")
    if ev is not None:
        if not isinstance(ev, dict):
            return None
        ev_name = ev.get("event")
        if ev_name is not None and ev_name != "clip.ephemeral":
            return None
        payload = ev.get("payload")
        if isinstance(payload, dict) and "text" in payload:
            raw_text = payload.get("text")
            return raw_text if isinstance(raw_text, str) else None

    content = req.get("content")
    return content if isinstance(content, str) else None


def parse_and_sanitize_incoming_handoff(raw_text: str | None) -> SanitizedIncomingHandoff | None:
    if not raw_text or len(raw_text.encode("utf-8", errors="replace")) > MAX_EPHEMERAL_BYTES:
        return None
    if HANDOFF_SCHEMA not in raw_text:
        return None

    try:
        obj = json.loads(raw_text)
    except json.JSONDecodeError:
        return None

    if not isinstance(obj, dict) or obj.get("schema") != HANDOFF_SCHEMA:
        return None

    raw_kind = obj.get("kind")
    if raw_kind not in ("url", "note", None):
        return None

    raw_url = obj.get("url")
    if raw_url is not None and not isinstance(raw_url, str):
        return None

    for str_field in ("title", "message", "sender"):
        val = obj.get(str_field)
        if val is not None and not isinstance(val, str):
            return None

    if raw_kind == "url" or (isinstance(raw_url, str) and raw_url != ""):
        if not isinstance(raw_url, str) or not raw_url:
            return None
        try:
            validated_url = validate_http_url(raw_url)
        except HandoffError:
            return None
        safe_url: str | None = strip_unsafe_chars(validated_url)
        effective_kind = "url"
    else:
        safe_url = None
        effective_kind = "note"

    safe_sender = truncate_chars(strip_unsafe_chars(obj.get("sender") or "").strip(), MAX_SENDER_CHARS)
    clean_title = strip_unsafe_chars(obj.get("title") or "").strip()
    clean_message = strip_unsafe_chars(obj.get("message") or "").strip()

    if effective_kind == "note" and not clean_title and not clean_message:
        return None

    if clean_title:
        safe_title = truncate_chars(clean_title, MAX_TITLE_CHARS)
    elif safe_sender:
        safe_title = truncate_chars(f"Handoff from {safe_sender}", MAX_TITLE_CHARS)
    else:
        safe_title = "Handoff URL" if effective_kind == "url" else "Handoff Note"

    body_parts: list[str] = []
    if safe_sender:
        body_parts.append(f"[{safe_sender}]")
    if clean_message:
        body_parts.append(clean_message)
    if safe_url and safe_url != clean_message:
        body_parts.append(safe_url)

    raw_body = " ".join(body_parts) if body_parts else safe_title
    safe_body = truncate_chars(strip_unsafe_chars(raw_body), MAX_BODY_CHARS)

    return SanitizedIncomingHandoff(
        kind=effective_kind,
        safe_title=safe_title,
        safe_body=safe_body,
        safe_url=safe_url,
        safe_sender=safe_sender,
    )


def _escape_osascript_leading_dash(title: str) -> str:
    return truncate_chars(f" {title}", MAX_TITLE_CHARS) if title.startswith("-") else title


def build_passive_notify_argv(
    safe_title: str,
    safe_body: str,
    platform_name: str | None = None,
) -> list[str] | None:
    plat = (sys.platform if platform_name is None else platform_name).lower()
    if plat.startswith("win"):
        return None
    if plat == "darwin":
        return [
            "/usr/bin/osascript",
            "-l",
            "JavaScript",
            "-e",
            MACOS_JXA_NOTIFY_SCRIPT,
            _escape_osascript_leading_dash(safe_title),
            safe_body,
        ]
    if plat.startswith("linux"):
        return [
            "notify-send",
            "--app-name=mynote",
            "--",
            safe_title,
            safe_body,
        ]
    return None


def send_passive_desktop_notification(
    safe_title: str,
    safe_body: str,
    platform_name: str | None = None,
    environ: dict[str, str] | None = None,
) -> bool:
    argv = build_passive_notify_argv(safe_title, safe_body, platform_name=platform_name)
    if argv is None:
        return False

    src_env = os.environ if environ is None else environ
    clean_env = {k: v for k, v in src_env.items() if not k.startswith("MYNOTE_")}

    try:
        completed = subprocess.run(
            argv,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            env=clean_env,
            shell=False,
            timeout=NOTIFY_SUBPROCESS_TIMEOUT_SEC,
            check=False,
        )
        return completed.returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


def handle_send_handoff(req: dict[str, Any], opts: HandoffOptions, args: dict[str, Any]) -> dict[str, Any]:
    slot = str(req.get("slot") or "command").strip().lower()
    if slot != "command":
        raise HandoffError(f"action 'send-handoff' requires slot 'command', got '{slot}'")

    content = req.get("content")
    if not isinstance(content, str):
        raise HandoffError("request 'content' must be a string")

    handoff, encoded_envelope = build_outgoing_handoff(content, opts, args)
    push_data = push_ephemeral_via_cli(encoded_envelope)
    delivered_to = push_data.get("delivered_to", 0)
    if not isinstance(delivered_to, int) or isinstance(delivered_to, bool):
        delivered_to = 0

    target_desc = handoff.url if handoff.kind == "url" and handoff.url else handoff.title
    if delivered_to == 0:
        toast_msg = truncate_chars(
            strip_unsafe_chars(
                f"Ephemeral {handoff.kind} handoff was not delivered (0 online desktop(s); not stored): {target_desc}"
            ),
            MAX_BODY_CHARS,
        )
        return {
            "kind": "toast",
            "level": "warning",
            "message": toast_msg,
        }

    toast_msg = truncate_chars(
        strip_unsafe_chars(f"Sent ephemeral {handoff.kind} handoff to {delivered_to} online desktop(s): {target_desc}"),
        MAX_BODY_CHARS,
    )
    return {
        "kind": "toast",
        "level": "success",
        "message": toast_msg,
    }


def handle_on_ephemeral_handoff(req: dict[str, Any], opts: HandoffOptions) -> dict[str, Any]:
    slot = str(req.get("slot") or "reactor").strip().lower()
    if slot != "reactor":
        raise HandoffError(f"action 'on-ephemeral-handoff' requires slot 'reactor', got '{slot}'")

    raw_text = extract_ephemeral_event_text(req)
    sanitized = parse_and_sanitize_incoming_handoff(raw_text)
    if sanitized is None:
        return {"kind": "noop"}

    if opts.desktop_notify:
        send_passive_desktop_notification(sanitized.safe_title, sanitized.safe_body)

    if sanitized.safe_body and sanitized.safe_body != sanitized.safe_title:
        toast_message = truncate_chars(
            strip_unsafe_chars(f"{sanitized.safe_title}: {sanitized.safe_body}"),
            MAX_BODY_CHARS,
        )
    else:
        toast_message = sanitized.safe_title

    return {
        "kind": "toast",
        "level": "info",
        "message": toast_message,
    }


def handle_request(req: dict[str, Any]) -> dict[str, Any]:
    opts, args = parse_options(req.get("args"))
    action = str(req.get("action") or "").strip()

    if action == "send-handoff":
        return handle_send_handoff(req, opts, args)
    if action == "on-ephemeral-handoff":
        return handle_on_ephemeral_handoff(req, opts)

    raise HandoffError(f"unknown {PLUGIN_ID} action '{action}'")


def main() -> int:
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        try:
            payload = json.loads(line)
            if not isinstance(payload, dict):
                raise HandoffError("worker request line must be a JSON object")
            result = handle_request(payload)
            sys.stdout.write(json.dumps(result, ensure_ascii=False) + "\n")
            sys.stdout.flush()
        except HandoffError as err:
            sys.stderr.write(f"{PLUGIN_ID} error [{err.code}]: {err}\n")
            sys.stderr.flush()
            sys.stdout.write(
                json.dumps(
                    {
                        "kind": "error",
                        "code": err.code,
                        "exit_code": err.exit_code,
                        "error": str(err),
                    },
                    ensure_ascii=False,
                )
                + "\n"
            )
            sys.stdout.flush()
        except Exception as exc:
            err_msg = str(exc) or exc.__class__.__name__
            sys.stderr.write(f"{PLUGIN_ID} error: {err_msg}\n")
            sys.stderr.flush()
            sys.stdout.write(json.dumps({"kind": "error", "error": err_msg}, ensure_ascii=False) + "\n")
            sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
