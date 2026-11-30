#!/usr/bin/env python3
from __future__ import annotations

from contextlib import contextmanager
from dataclasses import dataclass
import datetime as dt
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import time
from typing import Any, Iterator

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

PLUGIN_ID = "dead-drop"
DROP_SCHEMA_V1 = "mynote-drop/v1"
STATE_SCHEMA_V1 = 1
RATE_WINDOW_MS = 60_000
MAX_PROCESSED_CLIP_IDS = 2_000
CLIP_PREVIEW_MAX_CHARS = 240
MAX_CLIP_BYTES = 10 * 1024 * 1024
SUBPROCESS_TIMEOUT_SEC = 8.0

ALLOWED_SEVERITIES = ("info", "warn", "critical")
CLIP_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$", re.ASCII)
PREFIX_SEVERITY_RE = re.compile(r"^\[(info|warn|warning|critical)\][ \t]*", re.IGNORECASE)
BIDI_CONTROL_CHARS = frozenset(
    chr(cp) for cp in (*range(0x202A, 0x202F), *range(0x2066, 0x206A))
)


class DeadDropError(Exception):
    pass


@dataclass(frozen=True)
class DeadDropOptions:
    target_buffer: str
    drop_prefix: str
    max_drops_per_min: int
    default_sender: str
    now_ms: int


@dataclass(frozen=True)
class ParsedDrop:
    schema_kind: str
    sender: str
    severity: str
    title: str
    created_at_ms: int | None
    body: str


@dataclass
class DeadDropState:
    sent_timestamps_ms: list[int]
    processed_clip_ids: list[str]


def sanitize_inline(raw: str | None, max_chars: int = 120) -> str:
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


def sanitize_multiline_body(raw: str) -> str:
    normalized = raw.replace("\r\n", "\n").replace("\r", "\n")
    return "".join(
        ch
        for ch in normalized
        if ch in ("\n", "\t") or (ord(ch) >= 0x20 and ord(ch) != 0x7F and ch not in BIDI_CONTROL_CHARS)
    )


def first_nonempty_line(text: str, max_chars: int = 80, strip_md_heading: bool = False) -> str:
    for line in text.splitlines():
        candidate = line.strip()
        if strip_md_heading:
            candidate = candidate.lstrip("#").strip()
        cleaned = sanitize_inline(candidate, max_chars=max_chars)
        if cleaned:
            return cleaned
    return ""


def format_utc_ms(epoch_ms: int) -> str:
    ts = dt.datetime.fromtimestamp(max(0, epoch_ms) / 1000.0, tz=dt.timezone.utc)
    return ts.strftime("%Y-%m-%dT%H:%M:%SZ")


def format_inline_code(value: str) -> str:
    clean = sanitize_inline(value, max_chars=160) or "none"
    longest_run = max((len(m.group(0)) for m in re.finditer(r"`+", clean)), default=0)
    if longest_run == 0:
        return f"`{clean}`"
    ticks = "`" * (longest_run + 1)
    return f"{ticks} {clean} {ticks}"


def fenced_text_block(body: str) -> str:
    longest_run = max((len(m.group(0)) for m in re.finditer(r"`+", body)), default=0)
    fence = "`" * max(3, longest_run + 1)
    return f"{fence}text\n{body}\n{fence}"


def _parse_int_range(raw: Any, key: str, default: int, lo: int, hi: int) -> int:
    if raw is None:
        return default
    if isinstance(raw, bool):
        raise DeadDropError(f"option '{key}' must be an integer in {lo}..={hi}")
    if isinstance(raw, int):
        val = raw
    elif isinstance(raw, float) and math.isfinite(raw) and raw.is_integer():
        val = int(raw)
    elif isinstance(raw, str) and re.match(r"^[+-]?\d+$", raw.strip()):
        val = int(raw.strip(), 10)
    else:
        raise DeadDropError(f"option '{key}' must be an integer in {lo}..={hi}")
    if val < lo or val > hi:
        raise DeadDropError(f"option '{key}' ({val}) out of bounds ({lo}..={hi})")
    return val


def _parse_checked_string(raw: Any, key: str, default: str, max_len: int = 64) -> str:
    if raw is None:
        val = default
    elif isinstance(raw, str):
        val = raw.strip()
    else:
        raise DeadDropError(f"option '{key}' must be a string")
    if not val or len(val) > max_len:
        raise DeadDropError(f"option '{key}' must be 1..={max_len} characters")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F or ch in BIDI_CONTROL_CHARS for ch in val):
        raise DeadDropError(f"option '{key}' contains forbidden control characters")
    return val


def parse_options(raw_args: Any) -> DeadDropOptions:
    if raw_args is None:
        args: dict[str, Any] = {}
    elif isinstance(raw_args, dict):
        args = raw_args
    else:
        raise DeadDropError("request 'args' must be a JSON object")

    raw_default_sender = args.get("default_sender")
    if raw_default_sender is None:
        default_sender = ""
    elif isinstance(raw_default_sender, str):
        if any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in raw_default_sender):
            raise DeadDropError("option 'default_sender' contains forbidden control characters")
        default_sender = sanitize_inline(raw_default_sender, max_chars=80)
    else:
        raise DeadDropError("option 'default_sender' must be a string")

    default_now = int(time.time() * 1000)
    now_ms = _parse_int_range(args.get("now_ms"), "now_ms", default_now, 1, 9_999_999_999_999)

    return DeadDropOptions(
        target_buffer=_parse_checked_string(args.get("target_buffer"), "target_buffer", "drops", 64),
        drop_prefix=_parse_checked_string(args.get("drop_prefix"), "drop_prefix", "[drop]", 64),
        max_drops_per_min=_parse_int_range(args.get("max_drops_per_min"), "max_drops_per_min", 10, 1, 60),
        default_sender=default_sender,
        now_ms=now_ms,
    )


def normalize_severity(raw: Any, default: str = "info") -> str:
    if raw is None or raw == "":
        return default
    if not isinstance(raw, str):
        raise DeadDropError("severity must be one of: info, warn, critical")
    cleaned = raw.strip().lower()
    if cleaned == "warning":
        cleaned = "warn"
    if cleaned not in ALLOWED_SEVERITIES:
        raise DeadDropError(f"invalid severity '{raw}' (expected info, warn, or critical)")
    return cleaned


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


def _resolve_state_paths(environ: dict[str, str]) -> tuple[str, str, str]:
    raw_data_dir = environ.get("MYNOTE_DATA_DIR", "").strip()
    if not raw_data_dir or any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in raw_data_dir):
        raise DeadDropError("MYNOTE_DATA_DIR environment variable is missing or invalid")
    base_dir = os.path.abspath(os.path.expanduser(raw_data_dir))
    state_dir = os.path.join(base_dir, "plugin_state")
    state_path = os.path.join(state_dir, "dead-drop.json")
    lock_path = os.path.join(state_dir, "dead-drop.lock")
    return state_dir, state_path, lock_path


@contextmanager
def _locked_state_dir(state_dir: str, state_path: str, lock_path: str) -> Iterator[None]:
    if os.path.lexists(state_dir) and os.path.islink(state_dir):
        raise DeadDropError(f"refusing symlink plugin_state directory: {state_dir}")
    os.makedirs(state_dir, mode=0o700, exist_ok=True)
    for p in (state_path, lock_path):
        if os.path.lexists(p) and os.path.islink(p):
            raise DeadDropError(f"refusing symlink state file: {p}")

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
                        raise DeadDropError("timed out acquiring dead-drop state lock")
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


def _dedup_bounded_clip_ids(raw_ids: list[Any]) -> list[str]:
    seen: set[str] = set()
    ordered_rev: list[str] = []
    for item in reversed(raw_ids):
        if isinstance(item, str) and item and item not in seen:
            seen.add(item)
            ordered_rev.append(item)
            if len(ordered_rev) >= MAX_PROCESSED_CLIP_IDS:
                break
    ordered_rev.reverse()
    return ordered_rev


def _read_state_unlocked(state_path: str) -> DeadDropState:
    if not os.path.exists(state_path):
        return DeadDropState(sent_timestamps_ms=[], processed_clip_ids=[])
    if os.path.islink(state_path):
        raise DeadDropError(f"refusing symlink state file: {state_path}")
    try:
        with open(state_path, "r", encoding="utf-8") as fh:
            raw = json.load(fh)
    except (OSError, json.JSONDecodeError) as exc:
        raise DeadDropError(f"failed reading state file '{state_path}': {exc}") from exc

    if not isinstance(raw, dict):
        raise DeadDropError(f"corrupted state file '{state_path}': expected JSON object")

    raw_ts = raw.get("sent_timestamps_ms", [])
    if not isinstance(raw_ts, list):
        raise DeadDropError(f"corrupted state file '{state_path}': 'sent_timestamps_ms' must be a list")
    timestamps = [
        int(x)
        for x in raw_ts
        if isinstance(x, int) and not isinstance(x, bool) and x > 0
    ]

    raw_clips = raw.get("processed_clip_ids", [])
    if not isinstance(raw_clips, list):
        raise DeadDropError(f"corrupted state file '{state_path}': 'processed_clip_ids' must be a list")
    clip_ids = _dedup_bounded_clip_ids(raw_clips)
    return DeadDropState(sent_timestamps_ms=timestamps, processed_clip_ids=clip_ids)


def _write_state_atomic_unlocked(state_dir: str, state_path: str, state: DeadDropState) -> None:
    if os.path.lexists(state_path) and os.path.islink(state_path):
        raise DeadDropError(f"refusing to overwrite symlink state file: {state_path}")

    payload_bytes = (
        json.dumps(
            {
                "schema_version": STATE_SCHEMA_V1,
                "sent_timestamps_ms": state.sent_timestamps_ms,
                "processed_clip_ids": _dedup_bounded_clip_ids(state.processed_clip_ids),
            },
            indent=2,
            ensure_ascii=False,
        )
        + "\n"
    ).encode("utf-8")

    fd, tmp_path = tempfile.mkstemp(prefix=".dead-drop-", suffix=".tmp", dir=state_dir)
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
        for attempt in range(10):
            try:
                os.replace(tmp_path, state_path)
                break
            except PermissionError:
                if os.name != "nt" or attempt == 9:
                    raise
                time.sleep(0.01 * (attempt + 1))
        if os.name == "nt":
            _apply_windows_user_only_dacl(state_path)
        else:
            os.chmod(state_path, 0o600)
            if hasattr(os, "O_RDONLY"):
                try:
                    dir_fd = os.open(state_dir, os.O_RDONLY)
                    try:
                        os.fsync(dir_fd)
                    finally:
                        os.close(dir_fd)
                except OSError:
                    pass
    except Exception:
        try:
            if os.path.exists(tmp_path):
                os.unlink(tmp_path)
        except OSError:
            pass
        raise


def validate_mynote_bin(raw_bin: str) -> str:
    trimmed = raw_bin.strip()
    if not trimmed:
        raise DeadDropError("MYNOTE_BIN environment variable is missing or empty")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in trimmed):
        raise DeadDropError("MYNOTE_BIN contains forbidden control characters")
    leaf = os.path.basename(trimmed.replace("\\", "/")).strip().rstrip(" .").lower()
    if not leaf or leaf.endswith((".bat", ".cmd")) or leaf in ("cmd", "cmd.exe"):
        raise DeadDropError(f"MYNOTE_BIN forbids batch scripts and cmd.exe: '{trimmed}'")
    return trimmed


def _subprocess_creationflags() -> int:
    return getattr(subprocess, "CREATE_NO_WINDOW", 0) if os.name == "nt" else 0


def run_mynote_clip_push(environ: dict[str, str], text_payload: str) -> dict[str, Any]:
    bin_path = validate_mynote_bin(environ.get("MYNOTE_BIN", ""))
    try:
        completed = subprocess.run(
            [bin_path, "clip", "push", "--stdin", "--json"],
            input=text_payload.encode("utf-8"),
            capture_output=True,
            env=environ,
            shell=False,
            timeout=SUBPROCESS_TIMEOUT_SEC,
            creationflags=_subprocess_creationflags(),
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise DeadDropError(f"MYNOTE_BIN clip push failed: {exc}") from exc

    stdout_text = completed.stdout.decode("utf-8", errors="replace").strip()
    stderr_text = completed.stderr.decode("utf-8", errors="replace").strip()
    if not stdout_text:
        raise DeadDropError(
            f"MYNOTE_BIN clip push returned empty stdout (exit={completed.returncode}, stderr={stderr_text})"
        )

    try:
        envelope = json.loads(stdout_text)
    except json.JSONDecodeError as exc:
        raise DeadDropError(f"MYNOTE_BIN clip push emitted invalid JSON: {exc}") from exc

    if not isinstance(envelope, dict):
        raise DeadDropError("MYNOTE_BIN clip push JSON response is not an object")
    if completed.returncode == 0 and envelope.get("ok") is True:
        data = envelope.get("data")
        return data if isinstance(data, dict) else {}

    err_obj = envelope.get("error") if isinstance(envelope.get("error"), dict) else {}
    err_code = str(err_obj.get("code") or f"EXIT_{completed.returncode}")
    err_msg = str(err_obj.get("message") or stderr_text or "clip push failed")
    raise DeadDropError(f"MYNOTE_BIN clip push failed [{err_code}]: {err_msg}")


def run_mynote_clip_pull_raw(environ: dict[str, str], clip_id: str) -> str:
    if not CLIP_ID_RE.match(clip_id) or clip_id.startswith("-"):
        raise DeadDropError(f"invalid clip_id '{clip_id}'")
    bin_path = validate_mynote_bin(environ.get("MYNOTE_BIN", ""))
    try:
        completed = subprocess.run(
            [bin_path, "clip", "pull", clip_id, "--raw"],
            stdin=subprocess.DEVNULL,
            capture_output=True,
            env=environ,
            shell=False,
            timeout=SUBPROCESS_TIMEOUT_SEC,
            creationflags=_subprocess_creationflags(),
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise DeadDropError(f"MYNOTE_BIN clip pull {clip_id} --raw failed: {exc}") from exc

    if completed.returncode != 0:
        stderr_text = completed.stderr.decode("utf-8", errors="replace").strip()
        stdout_err = completed.stdout.decode("utf-8", errors="replace").strip()
        detail = stderr_text or stdout_err or f"exit code {completed.returncode}"
        raise DeadDropError(f"MYNOTE_BIN clip pull {clip_id} --raw failed: {detail}")

    try:
        return completed.stdout.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise DeadDropError(f"pulled clip '{clip_id}' is not valid UTF-8: {exc}") from exc


def parse_drop_payload(
    raw_text: str,
    drop_prefix: str,
    fallback_created_at_ms: int | None = None,
    fallback_sender: str = "unknown",
) -> ParsedDrop | None:
    stripped = raw_text.strip()
    if stripped.startswith("{"):
        try:
            obj = json.loads(stripped)
        except json.JSONDecodeError:
            obj = None
        if isinstance(obj, dict) and obj.get("schema") == DROP_SCHEMA_V1:
            raw_sender = obj.get("sender")
            if raw_sender is not None and not isinstance(raw_sender, str):
                raise DeadDropError("'sender' in mynote-drop/v1 must be a string")
            sender = sanitize_inline(raw_sender, max_chars=80) or fallback_sender

            severity = normalize_severity(obj.get("severity"), default="info")

            raw_body = obj.get("body", "")
            if not isinstance(raw_body, str):
                raise DeadDropError("'body' in mynote-drop/v1 must be a string")
            body = sanitize_multiline_body(raw_body)

            raw_title = obj.get("title")
            if raw_title is not None and not isinstance(raw_title, str):
                raise DeadDropError("'title' in mynote-drop/v1 must be a string")
            title = (
                sanitize_inline(raw_title, max_chars=120)
                or first_nonempty_line(body, max_chars=80, strip_md_heading=True)
                or "(untitled drop)"
            )

            raw_ts = obj.get("created_at_ms")
            if raw_ts is None:
                created_at_ms = fallback_created_at_ms
            elif isinstance(raw_ts, bool):
                raise DeadDropError("'created_at_ms' in mynote-drop/v1 must be a non-negative integer")
            elif isinstance(raw_ts, int) and raw_ts >= 0:
                created_at_ms = raw_ts
            elif isinstance(raw_ts, float) and math.isfinite(raw_ts) and raw_ts.is_integer() and raw_ts >= 0:
                created_at_ms = int(raw_ts)
            else:
                raise DeadDropError("'created_at_ms' in mynote-drop/v1 must be a non-negative integer")

            return ParsedDrop(
                schema_kind=DROP_SCHEMA_V1,
                sender=sender,
                severity=severity,
                title=title,
                created_at_ms=created_at_ms,
                body=body,
            )

    lstripped = raw_text.lstrip()
    if lstripped.startswith(drop_prefix):
        rest = sanitize_multiline_body(lstripped[len(drop_prefix) :]).lstrip(" \t")
        if rest.startswith("\n"):
            rest = rest[1:]
        sev_match = PREFIX_SEVERITY_RE.match(rest)
        if sev_match:
            severity = normalize_severity(sev_match.group(1), default="info")
            rest = rest[sev_match.end() :]
        else:
            severity = "info"
        if not rest.strip():
            raise DeadDropError(f"drop payload after prefix '{drop_prefix}' cannot be empty")
        title = first_nonempty_line(rest, max_chars=80, strip_md_heading=True) or "(untitled drop)"
        return ParsedDrop(
            schema_kind="text/prefix",
            sender=fallback_sender,
            severity=severity,
            title=title,
            created_at_ms=fallback_created_at_ms,
            body=rest,
        )

    return None


def build_outgoing_envelope(
    content: str,
    raw_args: dict[str, Any],
    opts: DeadDropOptions,
    environ: dict[str, str],
) -> tuple[dict[str, Any], str]:
    existing: dict[str, Any] | None = None
    stripped = content.strip()
    if stripped.startswith("{"):
        try:
            candidate = json.loads(stripped)
        except json.JSONDecodeError:
            candidate = None
        if isinstance(candidate, dict) and candidate.get("schema") == DROP_SCHEMA_V1:
            existing = candidate

    arg_body = raw_args.get("body")
    if arg_body is not None and not isinstance(arg_body, str):
        raise DeadDropError("argument 'body' must be a string")

    if arg_body is not None:
        raw_body = arg_body
    elif existing is not None:
        eb = existing.get("body", "")
        if not isinstance(eb, str):
            raise DeadDropError("'body' in mynote-drop/v1 must be a string")
        raw_body = eb
    else:
        lstripped = content.lstrip()
        if lstripped.startswith(opts.drop_prefix):
            raw_body = lstripped[len(opts.drop_prefix) :].lstrip(" \t")
            if raw_body.startswith(("\r\n", "\n")):
                raw_body = raw_body.lstrip("\r\n")
        else:
            raw_body = content

    body = sanitize_multiline_body(raw_body)

    arg_title = raw_args.get("title")
    if arg_title is not None and not isinstance(arg_title, str):
        raise DeadDropError("argument 'title' must be a string")
    raw_existing_title = existing.get("title") if existing is not None else None
    if raw_existing_title is not None and not isinstance(raw_existing_title, str):
        raise DeadDropError("'title' in mynote-drop/v1 must be a string")

    title = (
        sanitize_inline(arg_title, max_chars=120)
        or sanitize_inline(raw_existing_title, max_chars=120)
        or first_nonempty_line(body, max_chars=80, strip_md_heading=True)
    )
    if not body.strip() and not title:
        raise DeadDropError("refusing to send empty dead-drop envelope; provide content or --arg body=...")
    if not title:
        title = "(untitled drop)"

    raw_severity = (
        raw_args["severity"]
        if "severity" in raw_args and raw_args["severity"] is not None
        else (existing.get("severity") if existing is not None else "info")
    )
    severity = normalize_severity(raw_severity, default="info")

    arg_sender = raw_args.get("sender")
    if arg_sender is not None and not isinstance(arg_sender, str):
        raise DeadDropError("argument 'sender' must be a string")
    raw_existing_sender = existing.get("sender") if existing is not None else None
    if raw_existing_sender is not None and not isinstance(raw_existing_sender, str):
        raise DeadDropError("'sender' in mynote-drop/v1 must be a string")

    env_dev = sanitize_inline(environ.get("MYNOTE_DEVICE_ID", ""), max_chars=64)
    sender = (
        sanitize_inline(arg_sender, max_chars=80)
        or sanitize_inline(raw_existing_sender, max_chars=80)
        or opts.default_sender
        or env_dev
        or "local"
    )

    envelope = {
        "schema": DROP_SCHEMA_V1,
        "sender": sender,
        "severity": severity,
        "title": title,
        "created_at_ms": opts.now_ms,
        "body": body,
    }
    serialized = json.dumps(envelope, ensure_ascii=False)
    if len(serialized.encode("utf-8")) > MAX_CLIP_BYTES:
        raise DeadDropError(f"dead-drop envelope exceeds {MAX_CLIP_BYTES} byte limit")
    return envelope, serialized


def execute_send_drop(
    content: str,
    raw_args: dict[str, Any],
    opts: DeadDropOptions,
    environ: dict[str, str],
) -> dict[str, Any]:
    envelope, serialized = build_outgoing_envelope(content, raw_args, opts, environ)
    state_dir, state_path, lock_path = _resolve_state_paths(environ)
    cutoff_ms = opts.now_ms - RATE_WINDOW_MS

    with _locked_state_dir(state_dir, state_path, lock_path):
        state = _read_state_unlocked(state_path)
        recent = [ts for ts in state.sent_timestamps_ms if ts > cutoff_ms]
        if len(recent) >= opts.max_drops_per_min:
            raise DeadDropError(
                f"rate limit exceeded: {len(recent)}/{opts.max_drops_per_min} drops sent within {RATE_WINDOW_MS} ms window"
            )

    push_data = run_mynote_clip_push(environ, serialized)
    clip_id = sanitize_inline(str(push_data.get("clip_id") or ""), max_chars=64)

    with _locked_state_dir(state_dir, state_path, lock_path):
        latest_state = _read_state_unlocked(state_path)
        pruned_ts = [ts for ts in latest_state.sent_timestamps_ms if ts > cutoff_ms]
        pruned_ts.append(opts.now_ms)
        latest_state.sent_timestamps_ms = pruned_ts
        _write_state_atomic_unlocked(state_dir, state_path, latest_state)

    clip_suffix = f" (clip_id={clip_id})" if clip_id else ""
    return {
        "kind": "toast",
        "level": "success",
        "message": f"Sent dead-drop '{envelope['title']}' [{envelope['severity']}]{clip_suffix}",
    }


def render_standalone_client_code(opts: DeadDropOptions) -> str:
    sender_default = opts.default_sender or "vps-drop"
    sender_literal = json.dumps(sender_default, ensure_ascii=False)
    return f'''#!/usr/bin/env python3
"""Standalone E2EE blind dead-drop sender for my-note (`clip-write` scope).

Provision a write-only token (zero SMK, 403 on all GET and note routes) on an admin desktop:
    mynote device add --name vps-drop --scope clip-write

Claim the one-time pairing ticket (`POST /v1/devices/pair-claim`) to obtain your isolated
`device_token`, `device_id`, `clip_kid`, and 32-byte `ClipKey`, then configure them via
0600 environment file or replace the placeholders below on the remote sender host.
"""
from __future__ import annotations

import argparse
import base64
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import urllib.request

from nacl.bindings import crypto_aead_xchacha20poly1305_ietf_encrypt

RELAY_URL = os.environ.get("MYNOTE_RELAY_URL", "https://<your-worker>.workers.dev")
CLIP_WRITE_TOKEN = os.environ.get("MYNOTE_CLIP_WRITE_TOKEN", "<CLIP_WRITE_TOKEN>")
CLIP_KEY_B64 = os.environ.get("MYNOTE_CLIP_KEY_B64", "<CLIP_KEY_B64>")
CLIP_KID = os.environ.get("MYNOTE_CLIP_KID", "<CLIP_KID_ULID>")
DEVICE_ID = os.environ.get("MYNOTE_DEVICE_ID", "dev_vpsdrop0000000000")

DEFAULT_SENDER = {sender_literal}
MAX_DROPS_PER_MIN = {opts.max_drops_per_min}
RATE_WINDOW_MS = 60_000
CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"


class NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def ulid_encode(raw16: bytes) -> str:
    val = int.from_bytes(raw16, "big")
    return "".join(CROCKFORD[(val >> ((25 - i) * 5)) & 0x1F] for i in range(26))


def ulid_decode(text: str) -> bytes:
    rev = {{ch: idx for idx, ch in enumerate(CROCKFORD)}}
    if len(text) != 26 or any(ch not in rev for ch in text) or rev[text[0]] > 7:
        raise ValueError(f"invalid 26-char ULID: {{text!r}}")
    val = 0
    for ch in text:
        val = (val << 5) | rev[ch]
    return val.to_bytes(16, "big")


def pad256(raw: bytes) -> bytes:
    pad_zeros = (256 - ((len(raw) + 1) % 256)) % 256
    return raw + (b"\\x00" * pad_zeros) + bytes([pad_zeros])


def check_and_record_rate_limit(state_file: Path, now_ms: int) -> None:
    state_file.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    recent: list[int] = []
    if state_file.is_file():
        data = json.loads(state_file.read_text(encoding="utf-8"))
        recent = [int(t) for t in data.get("sent_timestamps_ms", []) if int(t) > now_ms - RATE_WINDOW_MS]
    if len(recent) >= MAX_DROPS_PER_MIN:
        raise RuntimeError(f"local rate guard: {{len(recent)}}/{{MAX_DROPS_PER_MIN}} drops in 60s")
    recent.append(now_ms)
    fd, tmp = tempfile.mkstemp(prefix=".rate-", suffix=".tmp", dir=str(state_file.parent))
    try:
        if hasattr(os, "fchmod"):
            os.fchmod(fd, 0o600)
        os.write(fd, json.dumps({{"sent_timestamps_ms": recent}}).encode("utf-8"))
        os.fsync(fd)
    finally:
        os.close(fd)
    os.replace(tmp, state_file)


def send_dead_drop(title: str, body: str, severity: str = "info", sender: str = DEFAULT_SENDER) -> str:
    if "<CLIP_WRITE_TOKEN>" in CLIP_WRITE_TOKEN or "<CLIP_KEY_B64>" in CLIP_KEY_B64:
        raise RuntimeError("replace <CLIP_WRITE_TOKEN>, <CLIP_KEY_B64>, and <CLIP_KID_ULID> before sending")
    clip_key = base64.b64decode(CLIP_KEY_B64)
    if len(clip_key) != 32:
        raise ValueError("CLIP_KEY_B64 must decode to 32 bytes")

    now_ms = int(time.time() * 1000)
    state_path = Path.home() / ".cache" / "mynote-dead-drop" / "rate_limit.json"
    check_and_record_rate_limit(state_path, now_ms)

    drop_json = json.dumps(
        {{
            "schema": "mynote-drop/v1",
            "sender": sender,
            "severity": severity,
            "title": title,
            "created_at_ms": now_ms,
            "body": body,
        }},
        ensure_ascii=False,
    )
    meta_json = json.dumps(
        {{
            "v": 1,
            "kind": "text",
            "mime": "text/plain",
            "source_mode": "explicit",
            "created_at_ms": now_ms,
            "text": drop_json,
        }},
        ensure_ascii=False,
    ).encode("utf-8")
    if len(meta_json) > 64 * 1024:
        raise ValueError("inline clip payload exceeds 64 KiB; use PUT /v1/clip/blob for large payloads")

    clip_id_bytes = ((now_ms & 0xFFFFFFFFFFFF).to_bytes(6, "big")) + os.urandom(10)
    clip_id = ulid_encode(clip_id_bytes)
    clip_kid_bytes = ulid_decode(CLIP_KID)
    nonce = os.urandom(24)
    aad = b"MNC1\\x01" + clip_kid_bytes + clip_id_bytes + DEVICE_ID.encode("ascii") + b"\\x00"
    ct_and_tag = crypto_aead_xchacha20poly1305_ietf_encrypt(pad256(meta_json), aad, nonce, clip_key)
    envelope = b"MNC1\\x01" + clip_kid_bytes + nonce + ct_and_tag

    req_body = json.dumps(
        {{
            "clip_id": clip_id,
            "clip_kid": CLIP_KID,
            "kind": "text",
            "ephemeral": False,
            "meta_envelope_b64": base64.b64encode(envelope).decode("ascii"),
        }}
    ).encode("utf-8")
    req = urllib.request.Request(
        RELAY_URL.rstrip("/") + "/v1/clip",
        data=req_body,
        method="POST",
        headers={{
            "Authorization": f"Bearer {{CLIP_WRITE_TOKEN}}",
            "Content-Type": "application/json",
        }},
    )
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({{}}), NoRedirectHandler())
    with opener.open(req, timeout=10.0) as resp:
        ctype = resp.headers.get("Content-Type", "")
        parsed = json.loads(resp.read().decode("utf-8"))
        if resp.status != 200 or "application/json" not in ctype.lower() or parsed.get("ok") is not True:
            raise RuntimeError(f"unexpected relay response: status={{resp.status}} body={{parsed}}")
    return clip_id


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Send an E2EE mynote-drop/v1 alert via clip-write")
    parser.add_argument("--title", required=True)
    parser.add_argument("--severity", choices=["info", "warn", "critical"], default="info")
    parser.add_argument("--sender", default=DEFAULT_SENDER)
    parser.add_argument("--body", help="Message body (reads stdin when omitted)")
    ns = parser.parse_args()
    msg_body = ns.body if ns.body is not None else sys.stdin.read()
    pushed_id = send_dead_drop(title=ns.title, body=msg_body, severity=ns.severity, sender=ns.sender)
    print(json.dumps({{"ok": True, "clip_id": pushed_id}}))
'''


def execute_inspect_drop(content: str, opts: DeadDropOptions) -> dict[str, Any]:
    parsed = parse_drop_payload(
        content,
        opts.drop_prefix,
        fallback_created_at_ms=None,
        fallback_sender="unknown",
    )
    if parsed is None:
        raise DeadDropError(
            f"input is neither a '{DROP_SCHEMA_V1}' JSON object nor prefixed with '{opts.drop_prefix}'"
        )

    created_str = format_utc_ms(parsed.created_at_ms) if parsed.created_at_ms is not None else "unknown"
    body_bytes = len(parsed.body.encode("utf-8"))
    return {
        "kind": "view",
        "title": "Dead-Drop Envelope",
        "view": {
            "kind": "kv",
            "items": [
                {"key": "schema", "value": parsed.schema_kind},
                {"key": "sender", "value": parsed.sender},
                {"key": "severity", "value": parsed.severity},
                {"key": "title", "value": parsed.title},
                {"key": "created_at", "value": created_str},
                {"key": "body_bytes", "value": str(body_bytes)},
            ],
        },
    }


def _is_complete_json_object(raw: str) -> bool:
    try:
        val = json.loads(raw.strip())
    except json.JSONDecodeError:
        return False
    return isinstance(val, dict)


def _needs_full_clip_pull(payload: dict[str, Any], text_preview: str) -> bool:
    if bool(payload.get("has_blob")) or bool(payload.get("truncated")):
        return True
    if not text_preview:
        return True
    blob_bytes = payload.get("blob_bytes")
    if (
        isinstance(blob_bytes, int)
        and not isinstance(blob_bytes, bool)
        and blob_bytes > len(text_preview.encode("utf-8"))
    ):
        return True
    if len(text_preview) >= CLIP_PREVIEW_MAX_CHARS and text_preview.endswith(("...", "\u2026")):
        return True
    if (
        DROP_SCHEMA_V1 in text_preview
        and text_preview.lstrip().startswith("{")
        and not _is_complete_json_object(text_preview)
    ):
        return True
    return False


def format_drop_markdown_card(drop: ParsedDrop, clip_id: str, source_device_id: str) -> str:
    badge = drop.severity.upper()
    safe_title = sanitize_inline(drop.title, max_chars=120).replace("[", "(").replace("]", ")")
    created_str = format_utc_ms(drop.created_at_ms) if drop.created_at_ms is not None else "unknown"

    lines = [
        f"### [{badge}] {safe_title}",
        "",
        f"- **Sender**: {format_inline_code(drop.sender)}",
        f"- **Severity**: {format_inline_code(drop.severity)}",
        f"- **Created**: {format_inline_code(created_str)}",
        f"- **Clip ID**: {format_inline_code(clip_id)}",
    ]
    if source_device_id:
        lines.append(f"- **Device**: {format_inline_code(source_device_id)}")
    if drop.body:
        lines.extend(["", fenced_text_block(drop.body)])
    return "\n".join(lines)


def execute_on_drop_received(
    raw_event: Any,
    fallback_content: str,
    opts: DeadDropOptions,
    environ: dict[str, str],
) -> dict[str, Any]:
    if not isinstance(raw_event, dict):
        return {"kind": "noop"}

    if "event" in raw_event:
        if raw_event.get("event") != "clip.received":
            return {"kind": "noop"}
        payload = raw_event.get("payload")
    else:
        payload = raw_event

    if not isinstance(payload, dict):
        return {"kind": "noop"}
    if payload.get("kind") != "text":
        return {"kind": "noop"}

    raw_preview = payload.get("text_preview")
    if isinstance(raw_preview, str):
        text_preview = raw_preview
    elif raw_preview is None:
        text_preview = fallback_content
    else:
        return {"kind": "noop"}

    preview_lstrip = text_preview.lstrip()
    if DROP_SCHEMA_V1 not in text_preview and not preview_lstrip.startswith(opts.drop_prefix):
        return {"kind": "noop"}

    raw_clip_id = payload.get("clip_id")
    if not isinstance(raw_clip_id, str):
        return {"kind": "noop"}
    clip_id = raw_clip_id.strip()
    if not clip_id or not CLIP_ID_RE.match(clip_id) or clip_id.startswith("-"):
        raise DeadDropError(f"invalid clip_id in clip.received event: {raw_clip_id!r}")

    state_dir, state_path, lock_path = _resolve_state_paths(environ)
    with _locked_state_dir(state_dir, state_path, lock_path):
        initial_state = _read_state_unlocked(state_path)
        if clip_id in initial_state.processed_clip_ids:
            return {"kind": "noop"}

    full_text = (
        run_mynote_clip_pull_raw(environ, clip_id)
        if _needs_full_clip_pull(payload, text_preview)
        else text_preview
    )

    raw_created = payload.get("created_at_ms")
    fallback_ts = (
        int(raw_created)
        if isinstance(raw_created, int) and not isinstance(raw_created, bool) and raw_created >= 0
        else None
    )
    source_dev = sanitize_inline(
        payload.get("device_id") if isinstance(payload.get("device_id"), str) else "",
        max_chars=64,
    )

    try:
        parsed = parse_drop_payload(
            full_text,
            opts.drop_prefix,
            fallback_created_at_ms=fallback_ts,
            fallback_sender=source_dev or "unknown",
        )
    except DeadDropError:
        return {"kind": "noop"}

    if parsed is None:
        return {"kind": "noop"}

    markdown_card = format_drop_markdown_card(parsed, clip_id, source_dev)

    with _locked_state_dir(state_dir, state_path, lock_path):
        state = _read_state_unlocked(state_path)
        if clip_id in state.processed_clip_ids:
            return {"kind": "noop"}
        state.processed_clip_ids.append(clip_id)
        state.processed_clip_ids = _dedup_bounded_clip_ids(state.processed_clip_ids)
        _write_state_atomic_unlocked(state_dir, state_path, state)

    return {
        "kind": "insert_block",
        "buffer": opts.target_buffer,
        "lang": "markdown",
        "content": markdown_card,
    }


def handle_request(req: dict[str, Any], environ: dict[str, str]) -> dict[str, Any]:
    if req.get("v", 1) != 1:
        raise DeadDropError(f"unsupported request envelope version v={req.get('v')!r} (expected 1)")

    slot = req.get("slot", "command")
    if slot not in ("command", "inspector", "reactor"):
        raise DeadDropError(f"unsupported slot '{slot}' for {PLUGIN_ID}")

    action = req.get("action")
    if not isinstance(action, str) or not action:
        raise DeadDropError("request 'action' must be a non-empty string")

    content = req.get("content", "")
    if not isinstance(content, str):
        raise DeadDropError("request 'content' must be a string")

    raw_args = req.get("args")
    opts = parse_options(raw_args)
    args_dict = raw_args if isinstance(raw_args, dict) else {}

    if slot == "inspector" and action != "inspect-drop":
        raise DeadDropError(f"read-only 'inspector' slot cannot execute '{action}'")

    if action == "send-drop":
        if slot != "command":
            raise DeadDropError(f"action 'send-drop' requires 'command' slot, got '{slot}'")
        return execute_send_drop(content, args_dict, opts, environ)

    if action == "render-drop-client":
        if slot != "command":
            raise DeadDropError(f"action 'render-drop-client' requires 'command' slot, got '{slot}'")
        return {
            "kind": "view",
            "title": "Standalone clip-write Dead-Drop Client",
            "view": {
                "kind": "code",
                "lang": "python",
                "code": render_standalone_client_code(opts),
            },
        }

    if action == "inspect-drop":
        return execute_inspect_drop(content, opts)

    if action == "on-drop-received":
        return execute_on_drop_received(req.get("event"), content, opts, environ)

    raise DeadDropError(f"unknown {PLUGIN_ID} action '{action}'")


def main() -> int:
    environ = dict(os.environ)
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        try:
            payload = json.loads(line)
            if not isinstance(payload, dict):
                raise DeadDropError("worker request line must be a JSON object")
            result = handle_request(payload, environ)
            sys.stdout.write(json.dumps(result, ensure_ascii=False) + "\n")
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
