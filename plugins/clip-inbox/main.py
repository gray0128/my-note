#!/usr/bin/env python3
from __future__ import annotations

from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from typing import Any, Mapping
import urllib.parse

PLUGIN_ID = "clip-inbox"
STATE_SCHEMA_VERSION = 1
MAX_PROMOTED_CLIP_IDS = 5_000
CLIP_PREVIEW_MAX_CHARS = 240
TRUNCATED_PREVIEW_MIN_LEN = CLIP_PREVIEW_MAX_CHARS + 3
HISTORY_FETCH_LIMIT = 50
SUBPROCESS_TIMEOUT_SEC = 8.0

PURE_HTTP_URL_RE = re.compile(r"^https?://[^\s<>\"]+$", re.IGNORECASE)
MD_HEADING_RE = re.compile(r"^#{1,6}[ \t]+\S")
MD_LIST_RE = re.compile(r"^(?:[-*+]|[0-9]{1,9}[.)])[ \t]+\S")
MD_FENCE_RE = re.compile(r"(?:^|\n)[ \t]{0,3}(?:```|~~~)")
SQL_PREFIX_RE = re.compile(r"^(?:SELECT|INSERT|UPDATE|WITH)(?:\s+|\()", re.IGNORECASE)


class PluginError(Exception):
    pass


@dataclass(frozen=True)
class InboxOptions:
    auto_promote: bool
    inbox_buffer: str
    match_prefix: str
    source_device_ids: frozenset[str]


@dataclass(frozen=True)
class ClipCandidate:
    clip_id: str
    device_id: str
    created_at_ms: int | None
    text_preview: str | None
    has_blob: bool
    truncated_flag: bool
    order_index: int


@dataclass(frozen=True)
class TriagedClip:
    clip_id: str
    lang: str
    content: str


def _reject_json_constants(token: str) -> Any:
    raise ValueError(f"non-standard JSON constant '{token}'")


def _has_control_chars(value: str) -> bool:
    return any(ord(ch) < 0x20 or (0x7F <= ord(ch) <= 0x9F) for ch in value)


def parse_bool_option(name: str, raw: Any, default: bool) -> bool:
    if raw is None:
        return default
    if isinstance(raw, bool):
        return raw
    if isinstance(raw, str) and raw.strip().lower() in ("true", "false"):
        return raw.strip().lower() == "true"
    raise PluginError(f"option '{name}' must be a boolean")


def parse_inbox_buffer(raw: Any, default: str = "inbox") -> str:
    if raw is None:
        val = default
    elif isinstance(raw, str):
        val = raw.strip()
    else:
        raise PluginError("option 'inbox_buffer' must be a string")
    if not val or len(val) > 64:
        raise PluginError("option 'inbox_buffer' must be 1..=64 characters")
    if val.startswith("-"):
        raise PluginError("option 'inbox_buffer' must not start with '-'")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F or not ch.isprintable() for ch in val):
        raise PluginError("option 'inbox_buffer' contains forbidden control characters")
    return val


def parse_match_prefix(raw: Any, default: str = "@inbox") -> str:
    if raw is None:
        val = default
    elif isinstance(raw, str):
        val = raw.strip()
    else:
        raise PluginError("option 'match_prefix' must be a string")
    if _has_control_chars(val) or any(ch in ("\r", "\n", "\t") for ch in val):
        raise PluginError("option 'match_prefix' must be a single-line string without control characters")
    return val


def parse_source_device_filter(raw: Any) -> frozenset[str]:
    if raw is None:
        return frozenset()
    if not isinstance(raw, str):
        raise PluginError("option 'source_device_filter' must be a string")
    if _has_control_chars(raw):
        raise PluginError("option 'source_device_filter' contains forbidden control characters")
    return frozenset(part.strip() for part in raw.split(",") if part.strip())


def parse_options(raw_args: Any) -> InboxOptions:
    if raw_args is None:
        args: dict[str, Any] = {}
    elif isinstance(raw_args, dict):
        args = raw_args
    else:
        raise PluginError("request 'args' must be a JSON object")

    return InboxOptions(
        auto_promote=parse_bool_option("auto_promote", args.get("auto_promote"), False),
        inbox_buffer=parse_inbox_buffer(args.get("inbox_buffer"), "inbox"),
        match_prefix=parse_match_prefix(args.get("match_prefix"), "@inbox"),
        source_device_ids=parse_source_device_filter(args.get("source_device_filter")),
    )


def normalize_clip_id(raw_id: Any) -> str | None:
    if not isinstance(raw_id, str):
        return None
    cid = raw_id.strip()
    if not cid or len(cid) > 128 or cid.startswith("-"):
        return None
    if any(ord(ch) <= 0x20 or ord(ch) == 0x7F or not ch.isprintable() for ch in cid):
        return None
    return cid


def preview_may_be_truncated(
    preview: str | None,
    has_blob: bool,
    truncated_flag: bool = False,
) -> bool:
    if has_blob or truncated_flag or preview is None:
        return True
    return len(preview) == TRUNCATED_PREVIEW_MIN_LEN and preview.endswith("...")


def _prefix_requires_boundary(prefix: str) -> bool:
    return bool(prefix) and (prefix[-1].isalnum() or prefix[-1] == "_")


def _matches_prefix_head(trimmed_start: str, match_prefix: str) -> bool:
    plen = len(match_prefix)
    if len(trimmed_start) < plen:
        return False
    if trimmed_start[:plen].casefold() != match_prefix.casefold():
        return False
    rest = trimmed_start[plen:]
    if _prefix_requires_boundary(match_prefix) and rest and (rest[0].isalnum() or rest[0] == "_"):
        return False
    return True


def can_definitively_reject_prefix(
    preview: str | None,
    match_prefix: str,
    possibly_truncated: bool,
) -> bool:
    if not match_prefix:
        if not possibly_truncated:
            return preview is None or not preview.strip()
        return False
    if preview is None or preview == "":
        return not possibly_truncated

    norm = preview.replace("\r\n", "\n").replace("\r", "\n")
    if not possibly_truncated:
        return extract_matching_body(norm, match_prefix) is None

    visible = norm[:-3] if norm.endswith("...") else norm
    trimmed = visible.lstrip("\ufeff \t\n")
    min_needed = len(match_prefix) + (1 if _prefix_requires_boundary(match_prefix) else 0)
    if len(trimmed) < min_needed:
        return False
    return not _matches_prefix_head(trimmed, match_prefix)


def extract_matching_body(full_text: str, match_prefix: str) -> str | None:
    normalized = full_text.replace("\r\n", "\n").replace("\r", "\n")
    if not match_prefix:
        cleaned = normalized.lstrip("\ufeff")
        if not cleaned.strip():
            return None
        return cleaned

    trimmed_start = normalized.lstrip("\ufeff \t\n")
    if not _matches_prefix_head(trimmed_start, match_prefix):
        return None

    rest = trimmed_start[len(match_prefix) :]
    body = rest.lstrip(" \t\n")
    if not body.strip():
        return None
    return body


def _is_pure_http_url(stripped: str) -> bool:
    if not PURE_HTTP_URL_RE.match(stripped):
        return False
    try:
        parsed = urllib.parse.urlsplit(stripped)
    except ValueError:
        return False
    return parsed.scheme.lower() in ("http", "https") and bool(parsed.netloc)


def sniff_language(content: str) -> str:
    stripped = content.strip()
    if not stripped:
        return "text"

    if (stripped.startswith("{") and stripped.endswith("}")) or (
        stripped.startswith("[") and stripped.endswith("]")
    ):
        try:
            parsed_json = json.loads(stripped, parse_constant=_reject_json_constants)
        except ValueError:
            pass
        else:
            if isinstance(parsed_json, (dict, list)):
                return "json"

    if (
        _is_pure_http_url(stripped)
        or MD_HEADING_RE.match(stripped)
        or MD_LIST_RE.match(stripped)
        or MD_FENCE_RE.search(stripped)
    ):
        return "markdown"

    if SQL_PREFIX_RE.match(stripped):
        return "sql"

    return "text"


def resolve_state_file_path(environ: Mapping[str, str]) -> Path:
    raw_dir = environ.get("MYNOTE_DATA_DIR", "").strip()
    if not raw_dir:
        raise PluginError("MYNOTE_DATA_DIR environment variable is missing or empty")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in raw_dir):
        raise PluginError("MYNOTE_DATA_DIR contains forbidden control characters")
    return Path(raw_dir) / "plugin_state" / f"{PLUGIN_ID}.json"


class ClipInboxStateStore:
    def __init__(self, state_path: Path, max_ids: int = MAX_PROMOTED_CLIP_IDS) -> None:
        self.state_path = state_path
        self.max_ids = max(1, max_ids)

    def load_promoted_ids(self) -> tuple[list[str], set[str]]:
        if not self.state_path.is_file():
            return [], set()
        try:
            raw_text = self.state_path.read_text(encoding="utf-8")
            parsed = json.loads(raw_text)
        except (OSError, ValueError) as exc:
            sys.stderr.write(f"{PLUGIN_ID} warning: resetting unreadable state file: {exc}\n")
            sys.stderr.flush()
            return [], set()

        if not isinstance(parsed, dict):
            return [], set()
        raw_list = parsed.get("promoted_clip_ids")
        if not isinstance(raw_list, list):
            return [], set()

        deduped: list[str] = []
        seen: set[str] = set()
        for entry in raw_list:
            cid = normalize_clip_id(entry)
            if cid is None:
                continue
            if cid in seen:
                deduped.remove(cid)
            else:
                seen.add(cid)
            deduped.append(cid)

        if len(deduped) > self.max_ids:
            deduped = deduped[-self.max_ids :]
            seen = set(deduped)
        return deduped, seen

    def record_promoted_id(self, clip_id: str) -> None:
        cid = normalize_clip_id(clip_id)
        if cid is None:
            raise PluginError("refusing to persist invalid clip_id")

        current_ids, seen = self.load_promoted_ids()
        if cid in seen:
            current_ids.remove(cid)
        current_ids.append(cid)
        bounded_ids = current_ids[-self.max_ids :]

        parent = self.state_path.parent
        try:
            parent.mkdir(parents=True, exist_ok=True)
            if os.name != "nt":
                try:
                    os.chmod(parent, 0o700)
                except OSError:
                    pass
        except OSError as exc:
            raise PluginError(f"cannot create plugin_state directory '{parent}': {exc}") from exc

        payload_bytes = (
            json.dumps(
                {
                    "schema_version": STATE_SCHEMA_VERSION,
                    "promoted_clip_ids": bounded_ids,
                },
                ensure_ascii=False,
                indent=2,
            )
            + "\n"
        ).encode("utf-8")

        tmp_name = f".{self.state_path.name}.{os.getpid()}.{time.time_ns()}.tmp"
        tmp_path = parent / tmp_name
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0)
        fd: int | None = None
        try:
            fd = os.open(tmp_path, flags, 0o600)
            view = memoryview(payload_bytes)
            written = 0
            while written < len(view):
                written += os.write(fd, view[written:])
            os.fsync(fd)
            os.close(fd)
            fd = None
            if os.name != "nt":
                os.chmod(tmp_path, 0o600)
            for attempt in range(10):
                try:
                    os.replace(tmp_path, self.state_path)
                    break
                except PermissionError:
                    if os.name != "nt" or attempt == 9:
                        raise
                    time.sleep(0.01 * (attempt + 1))
        except OSError as exc:
            if fd is not None:
                try:
                    os.close(fd)
                except OSError:
                    pass
            try:
                tmp_path.unlink(missing_ok=True)
            except OSError:
                pass
            raise PluginError(f"failed atomic state write to '{self.state_path}': {exc}") from exc


def validate_mynote_bin(raw_bin: str) -> str:
    trimmed = raw_bin.strip()
    if not trimmed:
        raise PluginError("MYNOTE_BIN environment variable is missing or empty")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in trimmed):
        raise PluginError("MYNOTE_BIN contains forbidden control characters")
    leaf = os.path.basename(trimmed.replace("\\", "/")).strip().rstrip(" .").lower()
    if not leaf or leaf.endswith((".bat", ".cmd")) or leaf in ("cmd", "cmd.exe"):
        raise PluginError(f"MYNOTE_BIN forbids batch scripts and cmd.exe: '{trimmed}'")
    return trimmed


class MynoteCliClient:
    def __init__(self, bin_path: str, environ: Mapping[str, str]) -> None:
        self.bin_path = validate_mynote_bin(bin_path)
        self.env = dict(environ)

    def _popen_extra_kwargs(self) -> dict[str, Any]:
        if os.name == "nt":
            return {"creationflags": getattr(subprocess, "CREATE_NO_WINDOW", 0)}
        return {}

    def pull_clip_raw(self, clip_id: str) -> str:
        sub_args = ["clip", "pull", clip_id, "--raw"]
        try:
            completed = subprocess.run(
                [self.bin_path, *sub_args],
                stdin=subprocess.DEVNULL,
                capture_output=True,
                env=self.env,
                shell=False,
                timeout=SUBPROCESS_TIMEOUT_SEC,
                **self._popen_extra_kwargs(),
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            raise PluginError(f"MYNOTE_BIN clip pull failed for '{clip_id}': {exc}") from exc

        if completed.returncode != 0:
            stderr_msg = (completed.stderr or b"").decode("utf-8", errors="replace").strip()
            stdout_msg = (completed.stdout or b"").decode("utf-8", errors="replace").strip()
            detail = stderr_msg or stdout_msg or f"exit code {completed.returncode}"
            raise PluginError(f"MYNOTE_BIN clip pull '{clip_id}' failed: {detail}")

        try:
            return (completed.stdout or b"").decode("utf-8")
        except UnicodeDecodeError as exc:
            raise PluginError(f"clip '{clip_id}' raw payload is not valid UTF-8: {exc}") from exc

    def _run_json_command(self, sub_args: list[str], stdin_text: str | None = None) -> Any:
        stdin_bytes = stdin_text.encode("utf-8") if stdin_text is not None else None
        try:
            completed = subprocess.run(
                [self.bin_path, *sub_args],
                input=stdin_bytes,
                stdin=None if stdin_bytes is not None else subprocess.DEVNULL,
                capture_output=True,
                env=self.env,
                shell=False,
                timeout=SUBPROCESS_TIMEOUT_SEC,
                **self._popen_extra_kwargs(),
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            raise PluginError(f"MYNOTE_BIN {' '.join(sub_args[:2])} failed: {exc}") from exc

        stdout_text = (completed.stdout or b"").decode("utf-8", errors="replace").strip()
        stderr_text = (completed.stderr or b"").decode("utf-8", errors="replace").strip()
        if not stdout_text:
            raise PluginError(
                f"MYNOTE_BIN {' '.join(sub_args[:2])} returned empty stdout "
                f"(exit={completed.returncode}, stderr={stderr_text})"
            )

        try:
            envelope = json.loads(stdout_text)
        except ValueError as exc:
            raise PluginError(f"MYNOTE_BIN {' '.join(sub_args[:2])} emitted invalid JSON: {exc}") from exc

        if not isinstance(envelope, dict):
            raise PluginError(f"MYNOTE_BIN {' '.join(sub_args[:2])} JSON output must be an object")

        if completed.returncode == 0 and envelope.get("ok") is True:
            return envelope.get("data")

        err_obj = envelope.get("error") if isinstance(envelope.get("error"), dict) else {}
        err_code = str(err_obj.get("code") or f"EXIT_{completed.returncode}")
        err_msg = str(err_obj.get("message") or stderr_text or "CLI command failed")
        raise PluginError(f"MYNOTE_BIN {' '.join(sub_args[:2])} failed [{err_code}]: {err_msg}")

    def list_text_clips(self, limit: int = HISTORY_FETCH_LIMIT) -> list[dict[str, Any]]:
        data = self._run_json_command(
            ["clip", "history", "--kind", "text", "--limit", str(limit), "--json"]
        )
        if data is None:
            return []
        if not isinstance(data, list):
            raise PluginError("MYNOTE_BIN clip history data must be a JSON array")
        return [item for item in data if isinstance(item, dict)]

    def add_inbox_block(
        self,
        inbox_buffer: str,
        lang: str,
        clip_id: str,
        content: str,
    ) -> dict[str, Any]:
        data = self._run_json_command(
            [
                "add",
                "--buf",
                inbox_buffer,
                "--lang",
                lang,
                "--idempotency-key",
                f"{PLUGIN_ID}:{clip_id}",
                "--json",
            ],
            stdin_text=content,
        )
        return data if isinstance(data, dict) else {}


def _extract_clip_received_payload(envelope: dict[str, Any]) -> dict[str, Any] | None:
    raw_event = envelope.get("event")
    if not isinstance(raw_event, dict):
        return None
    actor = raw_event.get("actor")
    if isinstance(actor, str) and actor.strip().startswith("plugin:"):
        return None
    event_name = raw_event.get("event")
    if event_name is not None and event_name != "clip.received":
        return None
    payload = raw_event.get("payload")
    if isinstance(payload, dict):
        return payload
    if "clip_id" in raw_event and "kind" in raw_event:
        return raw_event
    return None


def _resolve_candidate_text(
    cand: ClipCandidate,
    match_prefix: str,
    cli: MynoteCliClient | None,
    environ: Mapping[str, str],
) -> tuple[str | None, MynoteCliClient | None]:
    need_pull = preview_may_be_truncated(cand.text_preview, cand.has_blob, cand.truncated_flag)
    if can_definitively_reject_prefix(cand.text_preview, match_prefix, need_pull):
        return None, cli

    if need_pull:
        if cli is None:
            cli = MynoteCliClient(environ.get("MYNOTE_BIN", ""), environ)
        full_text = cli.pull_clip_raw(cand.clip_id)
    else:
        full_text = cand.text_preview or ""

    return extract_matching_body(full_text, match_prefix), cli


def handle_on_clip_received(
    envelope: dict[str, Any],
    opts: InboxOptions,
    environ: Mapping[str, str],
) -> dict[str, Any]:
    if not opts.auto_promote:
        return {"kind": "noop"}

    payload = _extract_clip_received_payload(envelope)
    if payload is None:
        return {"kind": "noop"}

    kind = payload.get("kind")
    if not isinstance(kind, str) or kind.strip().lower() != "text":
        return {"kind": "noop"}

    raw_dev = payload.get("device_id")
    device_id = raw_dev.strip() if isinstance(raw_dev, str) else ""
    if opts.source_device_ids and device_id not in opts.source_device_ids:
        return {"kind": "noop"}

    clip_id = normalize_clip_id(payload.get("clip_id"))
    if clip_id is None:
        return {"kind": "noop"}

    state_store = ClipInboxStateStore(resolve_state_file_path(environ))
    _, promoted_set = state_store.load_promoted_ids()
    if clip_id in promoted_set:
        return {"kind": "noop"}

    has_blob = bool(payload.get("has_blob", False))
    truncated_flag = bool(payload.get("truncated", False))
    raw_preview = payload.get("text_preview")
    if isinstance(raw_preview, str):
        text_preview: str | None = raw_preview
    elif not has_blob and isinstance(envelope.get("content"), str) and envelope["content"]:
        text_preview = envelope["content"]
    else:
        text_preview = None

    cand = ClipCandidate(
        clip_id=clip_id,
        device_id=device_id,
        created_at_ms=None,
        text_preview=text_preview,
        has_blob=has_blob,
        truncated_flag=truncated_flag,
        order_index=0,
    )
    body, _ = _resolve_candidate_text(cand, opts.match_prefix, None, environ)
    if body is None:
        return {"kind": "noop"}

    lang = sniff_language(body)
    state_store.record_promoted_id(clip_id)
    return {
        "kind": "insert_block",
        "buffer": opts.inbox_buffer,
        "lang": lang,
        "content": body,
    }


def handle_triage_latest(
    opts: InboxOptions,
    environ: Mapping[str, str],
) -> dict[str, Any]:
    state_store = ClipInboxStateStore(resolve_state_file_path(environ))
    _, promoted_set = state_store.load_promoted_ids()

    cli = MynoteCliClient(environ.get("MYNOTE_BIN", ""), environ)
    history_items = cli.list_text_clips(limit=HISTORY_FETCH_LIMIT)

    candidates: list[ClipCandidate] = []
    seen_batch_ids: set[str] = set()
    for idx, item in enumerate(history_items):
        raw_kind = item.get("kind")
        if isinstance(raw_kind, str) and raw_kind.strip().lower() != "text":
            continue

        clip_id = normalize_clip_id(item.get("clip_id"))
        if clip_id is None or clip_id in promoted_set or clip_id in seen_batch_ids:
            continue

        raw_dev = item.get("device_id")
        device_id = raw_dev.strip() if isinstance(raw_dev, str) else ""
        if opts.source_device_ids and device_id not in opts.source_device_ids:
            continue

        raw_ts = item.get("created_at_ms")
        created_at_ms = (
            int(raw_ts)
            if isinstance(raw_ts, (int, float)) and not isinstance(raw_ts, bool)
            else None
        )
        raw_preview = item.get("text_preview")
        text_preview = raw_preview if isinstance(raw_preview, str) else None
        has_blob = bool(item.get("has_blob", False))
        truncated_flag = bool(item.get("truncated", False))

        need_pull = preview_may_be_truncated(text_preview, has_blob, truncated_flag)
        if can_definitively_reject_prefix(text_preview, opts.match_prefix, need_pull):
            continue

        seen_batch_ids.add(clip_id)
        candidates.append(
            ClipCandidate(
                clip_id=clip_id,
                device_id=device_id,
                created_at_ms=created_at_ms,
                text_preview=text_preview,
                has_blob=has_blob,
                truncated_flag=truncated_flag,
                order_index=idx,
            )
        )

    candidates.sort(
        key=lambda c: (
            (1, c.created_at_ms, c.clip_id)
            if c.created_at_ms is not None
            else (0, c.order_index, c.clip_id)
        )
    )

    triaged: list[TriagedClip] = []
    for cand in candidates:
        body, cli = _resolve_candidate_text(cand, opts.match_prefix, cli, environ)
        if body is None:
            continue
        triaged.append(
            TriagedClip(
                clip_id=cand.clip_id,
                lang=sniff_language(body),
                content=body,
            )
        )

    if not triaged:
        return {
            "kind": "toast",
            "level": "info",
            "message": f"No unpromoted matching clips found for '{opts.inbox_buffer}'.",
        }

    if len(triaged) == 1:
        only = triaged[0]
        state_store.record_promoted_id(only.clip_id)
        return {
            "kind": "insert_block",
            "buffer": opts.inbox_buffer,
            "lang": only.lang,
            "content": only.content,
        }

    for item in triaged:
        cli.add_inbox_block(opts.inbox_buffer, item.lang, item.clip_id, item.content)
        state_store.record_promoted_id(item.clip_id)

    return {
        "kind": "toast",
        "level": "success",
        "message": f"Promoted {len(triaged)} clips into '{opts.inbox_buffer}'.",
    }


def handle_request(envelope: dict[str, Any], environ: Mapping[str, str]) -> dict[str, Any]:
    slot = str(envelope.get("slot") or "command").strip().lower()
    if slot not in ("command", "reactor"):
        raise PluginError(f"unsupported slot '{slot}' for {PLUGIN_ID}")

    action = str(envelope.get("action") or "").strip()
    opts = parse_options(envelope.get("args"))

    if action == "on-clip-received":
        if slot != "reactor":
            raise PluginError("action 'on-clip-received' requires slot 'reactor'")
        return handle_on_clip_received(envelope, opts, environ)

    if action == "triage-latest":
        if slot != "command":
            raise PluginError("action 'triage-latest' requires slot 'command'")
        return handle_triage_latest(opts, environ)

    raise PluginError(f"unknown {PLUGIN_ID} action '{action}'")


def main() -> int:
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        try:
            payload = json.loads(line)
            if not isinstance(payload, dict):
                raise PluginError("worker request line must be a JSON object")
            result = handle_request(payload, os.environ)
            sys.stdout.write(json.dumps(result, ensure_ascii=False) + "\n")
            sys.stdout.flush()
        except Exception as exc:
            err_msg = str(exc) or exc.__class__.__name__
            sys.stderr.write(f"{PLUGIN_ID} error: {err_msg}\n")
            sys.stderr.flush()
            sys.stdout.write(
                json.dumps({"kind": "error", "error": err_msg}, ensure_ascii=False) + "\n"
            )
            sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
