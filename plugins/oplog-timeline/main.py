#!/usr/bin/env python3
from __future__ import annotations

import datetime as dt
import json
import math
import os
import subprocess
import sys
import time
from dataclasses import dataclass
from typing import Any, Iterator

PLUGIN_ID = "oplog-timeline"
SESSION_WINDOW_MS = 300_000
HISTORY_FETCH_LIMIT = 50
CLIP_FETCH_LIMIT = 10
SUBPROCESS_TIMEOUT_SEC = 8.0
PREVIEW_MAX_CHARS = 120

BIDI_CONTROL_CHARS = frozenset(
    chr(cp) for cp in (*range(0x202A, 0x202F), *range(0x2066, 0x206A))
)


class PluginError(Exception):
    pass


@dataclass(frozen=True)
class TimelineConfig:
    slot: str
    action: str
    since_hours: float
    other_device_only: bool
    target_buffer: str
    max_blocks: int
    local_device_id: str
    now_ms: int
    cutoff_ms: int
    include_clip: bool
    focused_block_id: str | None
    single_block_only: bool


@dataclass(frozen=True)
class BlockContext:
    block_id: str
    buffer_id: str
    buffer_name: str
    state: str
    lang: str
    is_locked: bool
    public_hint: str | None
    has_conflict: bool
    head_op_ids: tuple[str, ...]
    leaf_devices: tuple[str, ...]
    updated_at_ms: int
    fallback_preview: str | None
    leaf_contents: tuple[tuple[str, str], ...]
    shred_state: str | None


@dataclass(frozen=True)
class NormalizedOp:
    block_id: str
    op_id: str
    op_type: str
    hlc: str
    device_id: str
    actor: str
    created_at_ms: int
    visibility: str
    public_hint: str | None
    inline_preview: str | None


@dataclass(frozen=True)
class SessionNode:
    block_id: str
    buffer_name: str
    block_state: str
    device_id: str
    actor: str
    start_ms: int
    end_ms: int
    op_count: int
    op_types: tuple[str, ...]
    latest_op_id: str
    visibility: str
    summary: str
    has_conflict: bool


@dataclass(frozen=True)
class ClipEntry:
    clip_id: str
    device_id: str
    kind: str
    mime: str
    source_mode: str
    created_at_ms: int
    summary: str


@dataclass(frozen=True)
class WorkspaceSnapshot:
    config: TimelineConfig
    scanned_block_count: int
    blocks: dict[str, BlockContext]
    sessions: tuple[SessionNode, ...]
    conflicts: tuple[BlockContext, ...]
    clips: tuple[ClipEntry, ...]


def sanitize_inline_text(raw: str | None, max_chars: int = PREVIEW_MAX_CHARS) -> str:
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


def first_readable_line(raw: str | None) -> str:
    if raw is None:
        return ""
    for line in raw.splitlines():
        clean = sanitize_inline_text(line)
        if clean:
            return clean
    return ""


def format_locked_placeholder(public_hint: str | None) -> str:
    clean_hint = sanitize_inline_text(public_hint, max_chars=80).replace("[", "(").replace("]", ")")
    return f"[LOCKED BLOCK: {clean_hint or 'none'}]"


def format_utc_ms(epoch_ms: int) -> str:
    ts = dt.datetime.fromtimestamp(max(0, epoch_ms) / 1000.0, tz=dt.timezone.utc)
    return ts.strftime("%Y-%m-%dT%H:%M:%SZ")


def format_session_span_utc(start_ms: int, end_ms: int) -> str:
    start_s = format_utc_ms(start_ms)
    end_s = format_utc_ms(end_ms)
    return start_s if start_s == end_s else f"{start_s} .. {end_s}"


def escape_md_cell(text: str) -> str:
    return text.replace("|", "\\|")


def pluralize(count: int, singular: str) -> str:
    return f"`{count}` {singular}" if count == 1 else f"`{count}` {singular}s"


def is_num(val: Any) -> bool:
    return isinstance(val, (int, float)) and not isinstance(val, bool)


def first_str(sources: tuple[dict[str, Any] | None, ...], key: str) -> str | None:
    for src in sources:
        if isinstance(src, dict) and isinstance(src.get(key), str):
            return src[key]
    return None


def parse_scopes_set(raw_scopes: str) -> frozenset[str]:
    return frozenset(
        part.strip().lower().replace(":", "_")
        for part in raw_scopes.split(",")
        if part.strip()
    )


def parse_bool_option(name: str, raw: Any, default: bool) -> bool:
    if raw is None:
        return default
    if isinstance(raw, bool):
        return raw
    if isinstance(raw, str) and raw.strip().lower() in ("true", "false"):
        return raw.strip().lower() == "true"
    raise PluginError(f"invalid boolean option '{name}': expected true or false")


def parse_float_option(name: str, raw: Any, default: float, min_v: float, max_v: float) -> float:
    if raw is None:
        return default
    if isinstance(raw, bool) or not isinstance(raw, (int, float, str)):
        raise PluginError(f"invalid numeric option '{name}': {raw!r}")
    try:
        val = float(raw)
    except ValueError as exc:
        raise PluginError(f"invalid numeric option '{name}': {raw!r}") from exc
    if not math.isfinite(val) or val < min_v or val > max_v:
        raise PluginError(f"option '{name}' ({val}) must be within {min_v}..={max_v}")
    return val


def parse_int_option(name: str, raw: Any, default: int, min_v: int, max_v: int) -> int:
    if raw is None:
        return default
    if isinstance(raw, bool):
        raise PluginError(f"invalid integer option '{name}': boolean is not an integer")
    if isinstance(raw, int):
        val = raw
    elif isinstance(raw, float) and math.isfinite(raw) and raw.is_integer():
        val = int(raw)
    elif isinstance(raw, str) and raw.strip():
        try:
            val = int(raw.strip(), 10)
        except ValueError as exc:
            raise PluginError(f"invalid integer option '{name}': {raw!r}") from exc
    else:
        raise PluginError(f"invalid integer option '{name}': {raw!r}")
    if val < min_v or val > max_v:
        raise PluginError(f"option '{name}' ({val}) must be within {min_v}..={max_v}")
    return val


def parse_buffer_selector(name: str, raw: Any, default: str) -> str:
    if raw is None:
        val = default
    elif isinstance(raw, str):
        val = raw.strip()
    else:
        raise PluginError(f"invalid string option '{name}': expected string")
    if not val or len(val) > 64:
        raise PluginError(f"option '{name}' must be 1..=64 characters")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in val):
        raise PluginError(f"option '{name}' contains forbidden control characters")
    return val


def parse_hlc_wall_ms(hlc: str) -> int:
    head = hlc.split("-", 1)[0]
    return int(head, 10) if len(head) == 15 and head.isdigit() else 0


def parse_request_and_config(
    envelope: dict[str, Any],
    environ: dict[str, str],
    default_now_ms: int | None = None,
) -> TimelineConfig:
    if not isinstance(envelope, dict):
        raise PluginError("request envelope must be a JSON object")
    slot = str(envelope.get("slot") or "command").strip().lower()
    if slot not in ("command", "inspector"):
        raise PluginError(f"unsupported slot '{slot}' for {PLUGIN_ID}")

    action = str(envelope.get("action") or "").strip()
    if action not in ("context-handoff", "preview-timeline", "export-postmortem"):
        raise PluginError(f"unknown action '{action}' for {PLUGIN_ID}")
    if slot == "inspector" and action == "export-postmortem":
        raise PluginError("export-postmortem is not permitted on read-only inspector slot")

    args = envelope.get("args") or {}
    if not isinstance(args, dict):
        raise PluginError("request 'args' must be a JSON object")

    since_hours = parse_float_option("since_hours", args.get("since_hours"), 2.0, 0.1, 720.0)
    other_device_only = parse_bool_option("other_device_only", args.get("other_device_only"), False)
    target_buffer = parse_buffer_selector("target_buffer", args.get("target_buffer"), "postmortem")
    max_blocks = parse_int_option("max_blocks", args.get("max_blocks"), 30, 1, 200)

    raw_local_dev = args.get("local_device_id")
    raw_dev_str = (
        raw_local_dev.strip()
        if isinstance(raw_local_dev, str) and raw_local_dev.strip()
        else environ.get("MYNOTE_DEVICE_ID", "").strip()
    )
    local_device_id = sanitize_inline_text(raw_dev_str, max_chars=64)

    fallback_now = default_now_ms if default_now_ms is not None else int(time.time() * 1000)
    now_ms = parse_int_option("now_ms", args.get("now_ms"), fallback_now, 1, 9_999_999_999_999)
    cutoff_ms = max(0, now_ms - int(round(since_hours * 3_600_000.0)))
    include_clip = "clip_read" in parse_scopes_set(environ.get("MYNOTE_EXEC_SCOPES", ""))

    raw_block_id = envelope.get("block_id")
    focused_block_id = (
        raw_block_id.strip() if isinstance(raw_block_id, str) and raw_block_id.strip() else None
    )

    return TimelineConfig(
        slot, action, since_hours, other_device_only, target_buffer, max_blocks,
        local_device_id, now_ms, cutoff_ms, include_clip, focused_block_id,
        slot == "inspector" and focused_block_id is not None,
    )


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
    def __init__(self, bin_path: str, env: dict[str, str]) -> None:
        self.bin_path = validate_mynote_bin(bin_path)
        self.env = dict(env)

    def run_json(
        self,
        sub_args: list[str],
        allowed_error_codes: frozenset[str] = frozenset(),
    ) -> Any:
        try:
            completed = subprocess.run(
                [self.bin_path, *sub_args],
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                env=self.env,
                shell=False,
                timeout=SUBPROCESS_TIMEOUT_SEC,
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            raise PluginError(f"MYNOTE_BIN invocation failed ({sub_args[:2]}): {exc}") from exc

        stdout_text = (completed.stdout or "").strip()
        if not stdout_text:
            stderr_tail = (completed.stderr or "").strip()
            raise PluginError(
                f"MYNOTE_BIN {' '.join(sub_args[:2])} returned empty stdout "
                f"(exit={completed.returncode}, stderr={stderr_tail})"
            )

        try:
            payload = json.loads(stdout_text)
        except json.JSONDecodeError as exc:
            raise PluginError(f"MYNOTE_BIN {' '.join(sub_args[:2])} emitted invalid JSON: {exc}") from exc

        if not isinstance(payload, dict):
            raise PluginError(f"MYNOTE_BIN {' '.join(sub_args[:2])} envelope is not an object")
        if payload.get("ok") is True:
            return payload.get("data")

        err_obj = payload.get("error") if isinstance(payload.get("error"), dict) else {}
        err_code = str(err_obj.get("code") or "UNKNOWN_ERROR")
        if err_code in allowed_error_codes:
            return None
        err_msg = str(err_obj.get("message") or (completed.stderr or "").strip() or "CLI error")
        raise PluginError(f"MYNOTE_BIN {' '.join(sub_args[:2])} failed [{err_code}]: {err_msg}")


def build_block_context(
    block_id: str,
    buffer_names: dict[str, str],
    ls_item: dict[str, Any] | None,
    trash_item: dict[str, Any] | None,
    detail: dict[str, Any] | None,
) -> BlockContext:
    sources = (detail, ls_item, trash_item)
    shred_state = first_str((trash_item,), "shred_state")
    if shred_state == "executed":
        state = "SHREDDED"
    elif trash_item is not None and detail is None:
        state = "TRASHED"
    else:
        state = "ACTIVE"

    buf_id = first_str(sources, "buffer_id") or ""
    raw_buf_name = first_str(sources, "buffer_name") or buffer_names.get(buf_id, buf_id or "unknown")
    buf_name = sanitize_inline_text(raw_buf_name, max_chars=64) or "unknown"
    raw_lang = first_str((detail, ls_item), "lang")
    lang = sanitize_inline_text(raw_lang, max_chars=32) if raw_lang and raw_lang.strip() else "text"

    is_locked = any(bool(src.get("is_locked")) for src in sources if isinstance(src, dict))
    public_hint = first_str(sources, "public_hint")

    head_op_ids: list[str] = []
    for src in (detail, ls_item):
        if isinstance(src, dict) and isinstance(src.get("head_op_ids"), list):
            head_op_ids = [str(x) for x in src["head_op_ids"] if isinstance(x, str) and x]
            break

    has_conflict = bool(
        (isinstance(detail, dict) and detail.get("has_conflict"))
        or (isinstance(ls_item, dict) and ls_item.get("has_conflict"))
        or len(head_op_ids) > 1
    )

    leaf_contents: list[tuple[str, str]] = []
    leaf_devices: list[str] = []
    if isinstance(detail, dict) and isinstance(detail.get("versions"), list):
        for ver in detail["versions"]:
            if not isinstance(ver, dict):
                continue
            dev = ver.get("device_id")
            if isinstance(dev, str) and dev.strip() and dev.strip() not in leaf_devices:
                leaf_devices.append(dev.strip())
            if not is_locked and not bool(ver.get("is_locked")):
                op_id, ver_content = ver.get("op_id"), ver.get("content")
                if isinstance(op_id, str) and isinstance(ver_content, str):
                    leaf_contents.append((op_id, ver_content))

    fallback_preview: str | None = None
    if not is_locked:
        fallback_preview = (
            first_str((detail,), "content")
            if first_str((detail,), "content") is not None
            else first_str((ls_item, trash_item), "preview")
        )

    updated_at_ms = max(
        (
            int(src[key])
            for src, key in ((detail, "updated_at_ms"), (ls_item, "updated_at_ms"), (trash_item, "deleted_at_ms"))
            if isinstance(src, dict) and is_num(src.get(key))
        ),
        default=0,
    )

    return BlockContext(
        block_id, buf_id, buf_name, state, lang, is_locked, public_hint,
        has_conflict, tuple(head_op_ids), tuple(leaf_devices), updated_at_ms,
        fallback_preview, tuple(leaf_contents), shred_state,
    )


def classify_history_entry(block: BlockContext, entry: dict[str, Any]) -> NormalizedOp:
    op_id = sanitize_inline_text(str(entry.get("op_id") or ""), max_chars=64)
    op_type = sanitize_inline_text(str(entry.get("op_type") or "UPDATE").upper(), max_chars=24)
    hlc = str(entry.get("hlc") or "")
    device_id = sanitize_inline_text(str(entry.get("device_id") or "unknown"), max_chars=64) or "unknown"
    actor = sanitize_inline_text(str(entry.get("actor") or "human"), max_chars=64) or "human"
    raw_ts = entry.get("created_at_ms")
    created_at_ms = int(raw_ts) if is_num(raw_ts) else parse_hlc_wall_ms(hlc)

    shredded = bool(entry.get("shredded", False))
    entry_locked = bool(entry.get("is_locked", False))
    has_content = bool(entry.get("has_content", op_type not in ("SET_META", "DELETE")))
    content_available = bool(entry.get("content_available", True))

    if shredded:
        visibility = "shredded"
    elif block.is_locked or entry_locked:
        visibility = "locked"
    elif (has_content and not content_available) or (not has_content and block.state == "SHREDDED"):
        visibility = "shredded"
    elif not has_content:
        visibility = "meta"
    else:
        visibility = "readable"

    raw_entry_hint = entry.get("public_hint")
    effective_hint = (
        block.public_hint
        if block.public_hint and block.public_hint.strip()
        else (raw_entry_hint if isinstance(raw_entry_hint, str) else None)
    )
    inline_preview = (
        first_str((entry,), "content")
        if first_str((entry,), "content") is not None
        else first_str((entry,), "preview")
    ) if visibility == "readable" else None

    return NormalizedOp(
        block.block_id, op_id, op_type, hlc, device_id, actor,
        created_at_ms, visibility, effective_hint, inline_preview,
    )


def resolve_node_summary(
    block: BlockContext,
    visibility: str,
    latest_op_id: str,
    op_types: tuple[str, ...],
    public_hint: str | None,
    inline_preview: str | None,
) -> str:
    if visibility == "shredded":
        return "[shredded version]"
    if visibility == "locked" or block.is_locked:
        return format_locked_placeholder(public_hint if public_hint is not None else block.public_hint)

    leaf_map = dict(block.leaf_contents)
    if latest_op_id in leaf_map:
        return first_readable_line(leaf_map[latest_op_id]) or "(empty block)"
    if inline_preview is not None:
        return first_readable_line(inline_preview) or "(empty block)"
    if block.fallback_preview is not None:
        line = first_readable_line(block.fallback_preview)
        if line:
            return line
        if visibility == "readable":
            return "(empty block)"

    if visibility == "meta":
        last_type = op_types[-1] if op_types else "SET_META"
        return "(moved to recycle bin)" if last_type == "DELETE" else f"({last_type.lower()} metadata)"
    if block.state == "TRASHED":
        return "(in recycle bin)"
    return "(no preview)"


def resolve_block_display_summary(block: BlockContext, block_sessions: list[SessionNode]) -> str:
    if block.is_locked:
        return format_locked_placeholder(block.public_hint)
    if block.state == "SHREDDED":
        return "[shredded version]"
    for sess in block_sessions:
        if sess.visibility == "readable":
            return sess.summary
    if block.fallback_preview is not None:
        line = first_readable_line(block.fallback_preview)
        if line:
            return line
    if block_sessions:
        return block_sessions[0].summary
    return "(empty block)" if block.fallback_preview == "" else "(no preview)"


def fold_block_sessions(
    block: BlockContext,
    raw_entries: list[dict[str, Any]],
    config: TimelineConfig,
) -> list[SessionNode]:
    by_stream: dict[tuple[str, str, str], list[NormalizedOp]] = {}
    for raw in raw_entries:
        if not isinstance(raw, dict):
            continue
        op = classify_history_entry(block, raw)
        if op.created_at_ms < config.cutoff_ms:
            continue
        if config.other_device_only and config.local_device_id and op.device_id == config.local_device_id:
            continue
        by_stream.setdefault((op.block_id, op.device_id, op.actor), []).append(op)

    sessions: list[SessionNode] = []
    for (_blk_id, device_id, actor), stream_ops in by_stream.items():
        stream_ops.sort(key=lambda item: (item.created_at_ms, item.hlc, item.op_id))
        cur_start = cur_end = cur_count = 0
        cur_types: list[str] = []
        cur_latest_op_id = cur_vis = ""
        cur_hint: str | None = None
        cur_inline_preview: str | None = None
        cur_foldable = False

        def flush_current() -> None:
            if cur_count == 0:
                return
            dedup_types = tuple(dict.fromkeys(cur_types))
            sessions.append(
                SessionNode(
                    block_id=block.block_id,
                    buffer_name=block.buffer_name,
                    block_state=block.state,
                    device_id=device_id,
                    actor=actor,
                    start_ms=cur_start,
                    end_ms=cur_end,
                    op_count=cur_count,
                    op_types=dedup_types,
                    latest_op_id=cur_latest_op_id,
                    visibility=cur_vis,
                    summary=resolve_node_summary(
                        block, cur_vis, cur_latest_op_id, dedup_types, cur_hint, cur_inline_preview
                    ),
                    has_conflict=block.has_conflict,
                )
            )

        for op in stream_ops:
            is_edit_op = op.op_type in ("CREATE", "UPDATE")
            if (
                cur_count > 0
                and cur_foldable
                and is_edit_op
                and op.visibility == cur_vis
                and (op.created_at_ms - cur_end) <= SESSION_WINDOW_MS
            ):
                cur_end = op.created_at_ms
                cur_count += 1
                cur_types.append(op.op_type)
                cur_latest_op_id = op.op_id
                if op.public_hint is not None:
                    cur_hint = op.public_hint
                if op.inline_preview is not None:
                    cur_inline_preview = op.inline_preview
            else:
                flush_current()
                cur_start = cur_end = op.created_at_ms
                cur_count = 1
                cur_types = [op.op_type]
                cur_latest_op_id = op.op_id
                cur_vis = op.visibility
                cur_hint = op.public_hint
                cur_inline_preview = op.inline_preview
                cur_foldable = is_edit_op
        flush_current()

    sessions.sort(key=lambda s: (-s.end_ms, -s.start_ms, s.block_id, s.device_id, s.actor))
    return sessions


def normalize_clips(raw_clips: list[dict[str, Any]], config: TimelineConfig) -> list[ClipEntry]:
    out: list[ClipEntry] = []
    for item in raw_clips:
        if not isinstance(item, dict):
            continue
        raw_ts = item.get("created_at_ms")
        created_at_ms = int(raw_ts) if is_num(raw_ts) else 0
        if created_at_ms < config.cutoff_ms:
            continue
        device_id = sanitize_inline_text(str(item.get("device_id") or "unknown"), max_chars=64) or "unknown"
        if config.other_device_only and config.local_device_id and device_id == config.local_device_id:
            continue
        clip_id = sanitize_inline_text(str(item.get("clip_id") or ""), max_chars=64)
        kind = sanitize_inline_text(str(item.get("kind") or "text"), max_chars=16)
        mime = sanitize_inline_text(str(item.get("mime") or "text/plain"), max_chars=48)
        source_mode = sanitize_inline_text(str(item.get("source_mode") or "manual"), max_chars=24)
        if kind == "image":
            summary = f"[image: {mime} {item.get('width') or 0}x{item.get('height') or 0}]"
        else:
            summary = sanitize_inline_text(str(item.get("text_preview") or "")) or "(empty clip)"
        out.append(ClipEntry(clip_id, device_id, kind, mime, source_mode, created_at_ms, summary))
    out.sort(key=lambda c: (-c.created_at_ms, c.clip_id))
    return out


def collect_workspace_snapshot(client: MynoteCliClient, config: TimelineConfig) -> WorkspaceSnapshot:
    raw_buffers = client.run_json(["buf", "ls", "--json"]) or []
    buffer_names = {
        buf["id"]: buf["name"]
        for buf in (raw_buffers if isinstance(raw_buffers, list) else [])
        if isinstance(buf, dict) and isinstance(buf.get("id"), str) and isinstance(buf.get("name"), str)
    }

    ls_by_id: dict[str, dict[str, Any]] = {}
    trash_by_id: dict[str, dict[str, Any]] = {}

    if config.single_block_only and config.focused_block_id:
        candidate_ids = [config.focused_block_id]
    else:
        raw_ls = client.run_json(["ls", "--limit", str(config.max_blocks), "--json"]) or []
        if isinstance(raw_ls, list):
            ls_by_id = {
                row["id"]: row
                for row in raw_ls
                if isinstance(row, dict) and isinstance(row.get("id"), str) and row["id"]
            }
        raw_trash = client.run_json(["trash", "ls", "--json"]) or []
        if isinstance(raw_trash, list):
            trash_by_id = {
                row["id"]: row
                for row in raw_trash
                if isinstance(row, dict) and isinstance(row.get("id"), str) and row["id"]
            }

        all_ids = set(ls_by_id) | set(trash_by_id)
        if config.focused_block_id:
            all_ids.add(config.focused_block_id)

        def candidate_sort_key(bid: str) -> tuple[int, int, str]:
            ts = max(
                int(ls_by_id[bid]["updated_at_ms"])
                if bid in ls_by_id and is_num(ls_by_id[bid].get("updated_at_ms"))
                else 0,
                int(trash_by_id[bid]["deleted_at_ms"])
                if bid in trash_by_id and is_num(trash_by_id[bid].get("deleted_at_ms"))
                else 0,
            )
            return (-(1 if bid == config.focused_block_id else 0), -ts, bid)

        candidate_ids = sorted(all_ids, key=candidate_sort_key)[: config.max_blocks]

    blocks: dict[str, BlockContext] = {}
    all_sessions: list[SessionNode] = []

    for block_id in candidate_ids:
        ls_item, trash_item = ls_by_id.get(block_id), trash_by_id.get(block_id)
        detail: dict[str, Any] | None = None
        if trash_item is None:
            raw_detail = client.run_json(
                ["block", "get", block_id, "--json"],
                allowed_error_codes=frozenset({"IN_TRASH", "KEY_SHREDDED", "NOT_FOUND"}),
            )
            if isinstance(raw_detail, dict):
                detail = raw_detail

        raw_history = client.run_json(
            ["block", "history", block_id, "--limit", str(HISTORY_FETCH_LIMIT), "--json"],
            allowed_error_codes=frozenset() if config.single_block_only else frozenset({"NOT_FOUND"}),
        )
        if raw_history is None:
            continue
        ctx = build_block_context(block_id, buffer_names, ls_item, trash_item, detail)
        blocks[block_id] = ctx
        all_sessions.extend(
            fold_block_sessions(ctx, raw_history if isinstance(raw_history, list) else [], config)
        )

    all_sessions.sort(key=lambda s: (-s.end_ms, -s.start_ms, s.block_id, s.device_id, s.actor))
    sessions_by_block: dict[str, list[SessionNode]] = {}
    for s in all_sessions:
        sessions_by_block.setdefault(s.block_id, []).append(s)

    conflicts = [
        ctx
        for ctx in blocks.values()
        if ctx.has_conflict
        and (
            not (config.other_device_only and config.local_device_id)
            or any(dev != config.local_device_id for dev in ctx.leaf_devices)
            or bool(sessions_by_block.get(ctx.block_id))
        )
    ]
    conflicts.sort(key=lambda c: (-c.updated_at_ms, c.block_id))

    clips: list[ClipEntry] = []
    if config.include_clip:
        raw_clips = client.run_json(["clip", "history", "--limit", str(CLIP_FETCH_LIMIT), "--json"]) or []
        if isinstance(raw_clips, list):
            clips = normalize_clips(raw_clips, config)

    return WorkspaceSnapshot(
        config=config,
        scanned_block_count=len(blocks),
        blocks=blocks,
        sessions=tuple(all_sessions),
        conflicts=tuple(conflicts),
        clips=tuple(clips),
    )


def format_device_tag(device_id: str, local_device_id: str) -> str:
    if not local_device_id:
        return f"`{device_id}`"
    return f"`{device_id}` (local)" if device_id == local_device_id else f"`{device_id}` (peer)"


def render_clip_section(clips: tuple[ClipEntry, ...], local_device_id: str) -> list[str]:
    lines = ["", "## Recent Clipboard Activity"]
    if not clips:
        lines.append("- No matching clipboard items in window.")
        return lines
    for clip in clips:
        lines.append(
            f"- `{format_utc_ms(clip.created_at_ms)}` | `{clip.clip_id}` | "
            f"{format_device_tag(clip.device_id, local_device_id)} | `{clip.kind}` ({clip.source_mode}) | {clip.summary}"
        )
    return lines


def render_conflict_section(
    heading: str,
    conflicts: tuple[BlockContext, ...],
    sessions: tuple[SessionNode, ...],
    include_op_ids: bool = False,
) -> list[str]:
    if not conflicts:
        return []
    by_blk: dict[str, list[SessionNode]] = {}
    for s in sessions:
        by_blk.setdefault(s.block_id, []).append(s)
    out = ["", f"## {heading}"]
    for blk in conflicts:
        preview = resolve_block_display_summary(blk, by_blk.get(blk.block_id, []))
        if include_op_ids:
            leaves = ", ".join(f"`{op}`" for op in blk.head_op_ids) if blk.head_op_ids else "multiple leaves"
            out.append(f"- **[{blk.buffer_name}]** `{blk.block_id}` ({len(blk.head_op_ids) or 2} leaves: {leaves}): {preview}")
        else:
            out.append(f"- **[{blk.buffer_name}]** `{blk.block_id}` (`{len(blk.head_op_ids)}` leaves): {preview}")
    return out


def render_context_handoff(snap: WorkspaceSnapshot) -> str:
    cfg = snap.config
    local_label = f"`{cfg.local_device_id}`" if cfg.local_device_id else "`unset`"
    scope_label = "peer devices only" if cfg.other_device_only else "all devices"
    lines = [
        "# Context Handoff Digest",
        "",
        f"- Window: `{format_utc_ms(cfg.cutoff_ms)}` .. `{format_utc_ms(cfg.now_ms)}` (`{cfg.since_hours:g}h`)",
        f"- Local device: {local_label} | Filter: `{scope_label}`",
        f"- Scanned blocks: `{snap.scanned_block_count}` | Active sessions: `{len(snap.sessions)}` | Conflicts: `{len(snap.conflicts)}`",
        *render_conflict_section("Multi-Leaf Conflict Alerts", snap.conflicts, snap.sessions, include_op_ids=True),
        "",
        "## Recent Active Blocks",
    ]
    if not snap.sessions:
        lines.append("- No matching OpLog sessions in the selected lookback window.")
    else:
        by_block: dict[str, list[SessionNode]] = {}
        for s in snap.sessions:
            by_block.setdefault(s.block_id, []).append(s)
        ranked = sorted(
            by_block.items(),
            key=lambda item: (
                -(1 if cfg.local_device_id and any(s.device_id != cfg.local_device_id for s in item[1]) else 0),
                -max(s.end_ms for s in item[1]),
                item[0],
            ),
        )
        for bid, sess_list in ranked[:15]:
            blk = snap.blocks[bid]
            total_ops = sum(s.op_count for s in sess_list)
            badges = (f" [{blk.state}]" if blk.state != "ACTIVE" else "") + (" [CONFLICT]" if blk.has_conflict else "")
            lines.append(
                f"- **[{blk.buffer_name}]** `{bid}`{badges} ({pluralize(len(sess_list), 'session')}, "
                f"{pluralize(total_ops, 'op')}): {resolve_block_display_summary(blk, sess_list)}"
            )
            for s in sess_list[:5]:
                lines.append(
                    f"  - `{format_session_span_utc(s.start_ms, s.end_ms)}` | `{'+'.join(s.op_types)}` "
                    f"(`op_count={s.op_count}`) | {format_device_tag(s.device_id, cfg.local_device_id)} "
                    f"| `{s.actor}` | {s.summary}"
                )
    if cfg.include_clip:
        lines.extend(render_clip_section(snap.clips, cfg.local_device_id))
    return "\n".join(lines) + "\n"


def render_preview_timeline(snap: WorkspaceSnapshot) -> str:
    cfg = snap.config
    heading = (
        f"# Block Session Timeline (`{cfg.focused_block_id}`)"
        if cfg.single_block_only and cfg.focused_block_id
        else "# OpLog Session Timeline"
    )
    local_label = f"`{cfg.local_device_id}`" if cfg.local_device_id else "`unset`"
    scope_label = "peer devices only" if cfg.other_device_only else "all devices"
    lines = [
        heading,
        "",
        f"- Window: `{format_utc_ms(cfg.cutoff_ms)}` .. `{format_utc_ms(cfg.now_ms)}` (`{cfg.since_hours:g}h`)",
        f"- Local device: {local_label} | Filter: `{scope_label}` | Session window: `5m (300000 ms)`",
        f"- Sessions: `{len(snap.sessions)}` across {pluralize(snap.scanned_block_count, 'scanned block')}",
        *render_conflict_section("Active Multi-Leaf Conflicts", snap.conflicts, snap.sessions),
        "",
        "## Chronological Sessions (UTC)",
    ]
    if not snap.sessions:
        lines.append("- No OpLog sessions matched the active window and device filter.")
    else:
        lines.extend(["", "| UTC Window | Buffer | Block | Device | Actor | Ops | Summary |", "| --- | --- | --- | --- | --- | --- | --- |"])
        for s in snap.sessions:
            state_suffix = f" ({s.block_state})" if s.block_state != "ACTIVE" else ""
            dev_cell = f"{s.device_id} (peer)" if cfg.local_device_id and s.device_id != cfg.local_device_id else s.device_id
            lines.append(
                f"| `{escape_md_cell(format_session_span_utc(s.start_ms, s.end_ms))}` "
                f"| {escape_md_cell(s.buffer_name)} | `{escape_md_cell(s.block_id)}`{escape_md_cell(state_suffix)} "
                f"| `{escape_md_cell(dev_cell)}` | `{escape_md_cell(s.actor)}` "
                f"| `{'+'.join(s.op_types)}` (`{s.op_count}`) | {escape_md_cell(s.summary)} |"
            )
    if cfg.include_clip:
        lines.extend(render_clip_section(snap.clips, cfg.local_device_id))
    return "\n".join(lines) + "\n"


def render_postmortem_draft(snap: WorkspaceSnapshot) -> str:
    cfg = snap.config
    affected_buffers = sorted({s.buffer_name for s in snap.sessions} | {c.buffer_name for c in snap.conflicts})
    buffers_str = ", ".join(f"`{b}`" for b in affected_buffers) if affected_buffers else "`none`"
    local_label = f"`{cfg.local_device_id}`" if cfg.local_device_id else "`unset`"
    lines = [
        "# Incident Postmortem Draft",
        "",
        "## Summary & Impact",
        f"- Generated at: `{format_utc_ms(cfg.now_ms)}`",
        f"- Lookback window: `{format_utc_ms(cfg.cutoff_ms)}` .. `{format_utc_ms(cfg.now_ms)}` (`{cfg.since_hours:g}h`)",
        f"- Local device: {local_label} | Cross-device only: `{str(cfg.other_device_only).lower()}`",
        f"- Affected buffers: {buffers_str}",
        f"- Reconstructed sessions: `{len(snap.sessions)}` | Active conflicts: `{len(snap.conflicts)}`",
        "",
        "## OpLog Reconstructed Timeline (UTC)",
    ]
    if not snap.sessions:
        lines.append("- No OpLog sessions recorded in this window.")
    else:
        for s in sorted(snap.sessions, key=lambda item: (item.start_ms, item.end_ms, item.block_id, item.device_id, item.actor)):
            state_tag = f" [{s.block_state}]" if s.block_state != "ACTIVE" else ""
            lines.append(
                f"- `{format_session_span_utc(s.start_ms, s.end_ms)}` | **[{s.buffer_name}]** "
                f"`{s.block_id}`{state_tag} | `{s.device_id}` (`{s.actor}`) | "
                f"`{'+'.join(s.op_types)}` (`op_count={s.op_count}`): {s.summary}"
            )
    lines.extend(render_conflict_section("Multi-Leaf Conflicts", snap.conflicts, snap.sessions))
    if cfg.include_clip:
        lines.extend(render_clip_section(snap.clips, cfg.local_device_id))
    lines.extend([
        "",
        "## Root Cause",
        "- Describe the primary trigger and contributing state transitions observed above.",
        "",
        "## Action Items",
        "- [ ] Verify affected blocks and resolve any multi-leaf conflicts.",
        "- [ ] Add a deterministic regression check for the failure mode.",
    ])
    return "\n".join(lines) + "\n"


def execute_request(
    envelope: dict[str, Any],
    environ: dict[str, str] | None = None,
    client: MynoteCliClient | None = None,
) -> dict[str, Any]:
    env = dict(os.environ) if environ is None else dict(environ)
    config = parse_request_and_config(envelope, env)
    cli_client = client if client is not None else MynoteCliClient(env.get("MYNOTE_BIN", ""), env)
    snapshot = collect_workspace_snapshot(cli_client, config)

    if config.action == "context-handoff":
        return {
            "kind": "view",
            "title": "Context Handoff Digest",
            "view": {"kind": "markdown", "markdown": render_context_handoff(snapshot)},
        }
    if config.action == "preview-timeline":
        title = "Block Session Timeline" if config.single_block_only else "OpLog Session Timeline"
        return {
            "kind": "view",
            "title": title,
            "view": {"kind": "markdown", "markdown": render_preview_timeline(snapshot)},
        }
    return {
        "kind": "insert_block",
        "buffer": config.target_buffer,
        "after_block_id": None,
        "lang": "markdown",
        "content": render_postmortem_draft(snapshot),
    }


def iter_stdin_requests() -> Iterator[Any]:
    first_line = sys.stdin.readline()
    if not first_line:
        raise PluginError("empty stdin request")
    try:
        first_obj = json.loads(first_line)
    except json.JSONDecodeError:
        full_raw = first_line + sys.stdin.read()
        if not full_raw.strip():
            raise PluginError("empty stdin request") from None
        try:
            yield json.loads(full_raw)
        except json.JSONDecodeError as exc:
            raise PluginError(f"invalid request JSON: {exc}") from exc
        return

    yield first_obj
    while True:
        next_line = sys.stdin.readline()
        while next_line and not next_line.strip():
            next_line = sys.stdin.readline()
        if not next_line:
            return
        try:
            yield json.loads(next_line)
        except json.JSONDecodeError as exc:
            raise PluginError(f"invalid NDJSON line: {exc}") from exc


def run_stdio_stream() -> int:
    try:
        for req_obj in iter_stdin_requests():
            resp = execute_request(req_obj)
            sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
            sys.stdout.flush()
    except PluginError as exc:
        sys.stderr.write(f"{PLUGIN_ID}: {exc}\n")
        return 1
    return 0


def run_selftest() -> int:
    class FakeCli(MynoteCliClient):
        def __init__(self, responses: dict[tuple[str, ...], Any]) -> None:
            self.bin_path, self.env, self.responses, self.calls = "/usr/bin/mynote", {}, responses, []

        def run_json(self, sub_args: list[str], allowed_error_codes: frozenset[str] = frozenset()) -> Any:
            key = tuple(sub_args)
            self.calls.append(key)
            val = self.responses.get(key)
            if isinstance(val, PluginError):
                raise val
            return val

    def mk_op(op_id: str, op_type: str, dev: str, ts: int, *, avail: bool = True, locked: bool = False, shredded: bool = False) -> dict[str, Any]:
        return {
            "op_id": op_id, "op_type": op_type, "hlc": f"{ts:015d}-00000-{dev}",
            "device_id": dev, "actor": "human", "content_available": avail,
            "has_content": op_type not in ("SET_META", "DELETE"),
            "is_locked": locked, "shredded": shredded, "created_at_ms": ts,
        }

    now_ms = 1_764_446_400_000
    b1, b2 = "01BLK000000000000000000001", "01BLK000000000000000000002"
    responses: dict[tuple[str, ...], Any] = {
        ("buf", "ls", "--json"): [
            {"id": "01BUF1", "name": "scratch", "position": "a0", "updated_at_ms": now_ms},
            {"id": "01BUF2", "name": "ops", "position": "a1", "updated_at_ms": now_ms},
        ],
        ("ls", "--limit", "30", "--json"): [
            {"id": b1, "buffer_id": "01BUF1", "buffer_name": "scratch", "lang": "markdown", "is_locked": False, "public_hint": None, "head_op_ids": ["op3"], "has_conflict": False, "preview": "deployed v2 router", "actor": "human", "updated_at_ms": now_ms - 60_000},
            {"id": b2, "buffer_id": "01BUF2", "buffer_name": "ops", "lang": "text", "is_locked": True, "public_hint": "prod-db-creds", "head_op_ids": ["op_lock"], "has_conflict": False, "preview": "LEAKED_SECRET_MUST_NEVER_APPEAR", "actor": "human", "updated_at_ms": now_ms - 30_000},
        ],
        ("trash", "ls", "--json"): [],
        ("block", "get", b1, "--json"): {
            "id": b1, "buffer_id": "01BUF1", "lang": "markdown", "is_locked": False, "public_hint": None,
            "head_op_ids": ["op3"], "has_conflict": False, "content": "deployed v2 router\nsecond line",
            "versions": [{"op_id": "op3", "hlc": "", "device_id": "DEV_PEER", "actor": "human", "is_display": True, "is_locked": False, "content": "deployed v2 router\nsecond line"}],
            "updated_at_ms": now_ms - 60_000,
        },
        ("block", "history", b1, "--limit", "50", "--json"): [
            mk_op("op3", "UPDATE", "DEV_PEER", now_ms - 60_000),
            mk_op("op2", "UPDATE", "DEV_PEER", now_ms - 360_000),
            mk_op("op1_shred", "CREATE", "DEV_PEER", now_ms - 1_400_000, avail=False, shredded=True),
            mk_op("op_local", "UPDATE", "DEV_LOCAL", now_ms - 50_000),
        ],
        ("block", "get", b2, "--json"): {
            "id": b2, "buffer_id": "01BUF2", "lang": "text", "is_locked": True, "public_hint": "prod-db-creds",
            "head_op_ids": ["op_lock"], "has_conflict": False, "content": "LEAKED_SECRET_MUST_NEVER_APPEAR",
            "versions": [], "updated_at_ms": now_ms - 30_000,
        },
        ("block", "history", b2, "--limit", "50", "--json"): [mk_op("op_lock", "LOCK", "DEV_PEER", now_ms - 30_000, locked=True)],
        ("clip", "history", "--limit", "10", "--json"): [
            {"clip_id": "01CLIP1", "device_id": "DEV_PEER", "kind": "text", "mime": "text/plain", "source_mode": "manual", "created_at_ms": now_ms - 10_000, "text_preview": "trace-id-9981"}
        ],
    }

    fake = FakeCli(responses)
    res_handoff = execute_request(
        {"v": 1, "plugin_id": PLUGIN_ID, "slot": "command", "action": "context-handoff", "content": "", "lang": "text", "args": {"other_device_only": True, "now_ms": now_ms}},
        environ={"MYNOTE_DEVICE_ID": "DEV_LOCAL", "MYNOTE_EXEC_SCOPES": "block_read,block_insert"},
        client=fake,
    )
    md = res_handoff["view"]["markdown"]
    assert res_handoff["kind"] == "view" and res_handoff["view"]["kind"] == "markdown"
    assert "DEV_LOCAL` (local)" not in md and "op_count=2" in md
    assert "[shredded version]" in md and "[LOCKED BLOCK: prod-db-creds]" in md
    assert "LEAKED_SECRET_MUST_NEVER_APPEAR" not in md
    assert ("clip", "history", "--limit", "10", "--json") not in fake.calls

    fake_clip = FakeCli(responses)
    res_pm = execute_request(
        {"v": 1, "plugin_id": PLUGIN_ID, "slot": "command", "action": "export-postmortem", "content": "", "lang": "text", "args": {"now_ms": now_ms}},
        environ={"MYNOTE_EXEC_SCOPES": "block_read,block_insert,clip_read"},
        client=fake_clip,
    )
    assert res_pm["kind"] == "insert_block" and res_pm["buffer"] == "postmortem"
    assert ("clip", "history", "--limit", "10", "--json") in fake_clip.calls
    assert "trace-id-9981" in res_pm["content"] and "LEAKED_SECRET_MUST_NEVER_APPEAR" not in res_pm["content"]
    return 0


def main() -> int:
    if len(sys.argv) == 2 and sys.argv[1] == "--selftest":
        return run_selftest()
    return run_stdio_stream()


if __name__ == "__main__":
    sys.exit(main())
