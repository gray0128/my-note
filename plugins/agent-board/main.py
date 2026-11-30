#!/usr/bin/env python3
from __future__ import annotations

from dataclasses import dataclass
import json
import math
import os
import subprocess
import sys
from typing import Any, Mapping

BOARD_SCHEMA = "mynote-agent-board/v1"
DEFAULT_BOARD_TITLE = "Agent Handoff Board"
DEFAULT_TASK_ID = "task-1"
DEFAULT_TASK_TITLE = "Initial handoff task"
SUBPROCESS_TIMEOUT_SEC = 4.0
MAX_LABEL_CHARS = 160
MAX_TOAST_CHARS = 220

BIDI_CONTROL_CHARS = frozenset(
    chr(cp) for cp in (*range(0x202A, 0x202F), *range(0x2066, 0x206A))
)
LINE_SEPARATOR_CHARS = frozenset(("\r", "\n", "\t", "\u0085", "\u2028", "\u2029"))
KNOWN_TASK_KEYS = frozenset({"id", "title", "owner", "status", "step", "artifact_commit"})
KNOWN_BOARD_KEYS = frozenset({"schema", "board_title", "tasks"})


class BoardError(Exception):
    pass


@dataclass(frozen=True)
class BoardOptions:
    target_buffer: str
    default_owner: str


@dataclass
class BoardTask:
    id: str
    title: str
    owner: str
    status: str
    step: str
    artifact_commit: str
    extra: dict[str, Any]

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "id": self.id,
            "title": self.title,
            "owner": self.owner,
            "status": self.status,
            "step": self.step,
            "artifact_commit": self.artifact_commit,
        }
        for k, v in self.extra.items():
            if k not in KNOWN_TASK_KEYS:
                out[k] = v
        return out


@dataclass
class AgentBoard:
    board_title: str
    tasks: list[BoardTask]
    extra: dict[str, Any]

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "schema": BOARD_SCHEMA,
            "board_title": self.board_title,
            "tasks": [t.to_dict() for t in self.tasks],
        }
        for k, v in self.extra.items():
            if k not in KNOWN_BOARD_KEYS:
                out[k] = v
        return out


def strip_controls(raw: str, max_chars: int | None = None) -> str:
    if not raw:
        return ""
    chars: list[str] = []
    for ch in raw:
        code = ord(ch)
        if ch in LINE_SEPARATOR_CHARS:
            chars.append(" ")
        elif code < 0x20 or (0x7F <= code <= 0x9F) or ch in BIDI_CONTROL_CHARS:
            continue
        else:
            chars.append(ch)
    cleaned = " ".join("".join(chars).split())
    if max_chars is not None and len(cleaned) > max_chars:
        return cleaned[: max(1, max_chars - 3)].rstrip() + "..."
    return cleaned


def mermaid_quoted_label(raw: str, fallback: str = "empty") -> str:
    base = strip_controls(raw, max_chars=MAX_LABEL_CHARS)
    if not base:
        base = fallback
    escaped = (
        base.replace("\\", "#92;")
        .replace('"', "#quot;")
        .replace("<", "#lt;")
        .replace(">", "#gt;")
        .replace("`", "'")
    )
    return f'"{escaped}"'


def coerce_scalar_str(raw: Any, field: str) -> str:
    if raw is None:
        return ""
    if isinstance(raw, bool) or isinstance(raw, (dict, list)):
        raise BoardError(f"field '{field}' must be a string")
    if isinstance(raw, int):
        return str(raw)
    if isinstance(raw, float):
        if not math.isfinite(raw):
            raise BoardError(f"field '{field}' cannot be non-finite")
        return str(int(raw)) if raw.is_integer() else str(raw)
    if isinstance(raw, str):
        return raw
    raise BoardError(f"field '{field}' must be a string")


def parse_buffer_name(raw: Any, default: str) -> str:
    if raw is None:
        val = default
    elif isinstance(raw, str):
        val = raw.strip()
    else:
        raise BoardError("option 'target_buffer' must be a non-empty string")
    if not val or len(val) > 64:
        raise BoardError("option 'target_buffer' must be 1..=64 characters")
    if val.startswith("-"):
        raise BoardError("option 'target_buffer' cannot start with '-'")
    if any(ord(ch) < 0x20 or (0x7F <= ord(ch) <= 0x9F) or ch in BIDI_CONTROL_CHARS for ch in val):
        raise BoardError("option 'target_buffer' contains forbidden control characters")
    return val


def parse_options(raw_args: Any) -> tuple[BoardOptions, dict[str, Any]]:
    if raw_args is None:
        args: dict[str, Any] = {}
    elif isinstance(raw_args, dict):
        args = raw_args
    else:
        raise BoardError("request 'args' must be a JSON object")

    target_buffer = parse_buffer_name(args.get("target_buffer"), "handoff")
    raw_owner = args.get("default_owner")
    default_owner = strip_controls(coerce_scalar_str(raw_owner, "default_owner")) if raw_owner is not None else ""
    return BoardOptions(target_buffer=target_buffer, default_owner=default_owner), args


def parse_task_entry(raw: Any, idx: int, strict_schema: bool) -> BoardTask:
    if not isinstance(raw, dict):
        if not strict_schema and isinstance(raw, str) and strip_controls(raw):
            return BoardTask(
                id=f"task-{idx + 1}",
                title=strip_controls(raw),
                owner="",
                status="pending",
                step="",
                artifact_commit="",
                extra={},
            )
        raise BoardError(f"tasks[{idx}] must be a JSON object")

    raw_id = raw.get("id")
    if raw_id is None and not strict_schema:
        task_id = f"task-{idx + 1}"
    else:
        if not isinstance(raw_id, str):
            raise BoardError(f"tasks[{idx}].id must be a non-empty string")
        task_id = strip_controls(raw_id)
        if not task_id:
            raise BoardError(f"tasks[{idx}].id must be a non-empty string")

    def read_str_field(key: str, default: str = "") -> str:
        val = raw.get(key)
        if val is None:
            return default
        if not isinstance(val, str):
            if not strict_schema and not isinstance(val, (bool, dict, list)):
                return coerce_scalar_str(val, f"tasks[{idx}].{key}")
            raise BoardError(f"tasks[{idx}].{key} must be a string")
        return val

    title = read_str_field("title", task_id)
    owner = read_str_field("owner", "")
    status = read_str_field("status", "pending")
    if not status.strip():
        status = "pending"
    step = read_str_field("step", "")
    artifact_commit = read_str_field("artifact_commit", "")
    extra = {k: v for k, v in raw.items() if k not in KNOWN_TASK_KEYS}

    return BoardTask(
        id=task_id,
        title=title,
        owner=owner,
        status=status,
        step=step,
        artifact_commit=artifact_commit,
        extra=extra,
    )


def ensure_unique_tasks(tasks: list[BoardTask]) -> list[BoardTask]:
    seen_ids: set[str] = set()
    for task in tasks:
        if task.id in seen_ids:
            raise BoardError(f"duplicate task id '{task.id}' on agent board")
        seen_ids.add(task.id)
    return tasks


def parse_board_json(content: str) -> AgentBoard:
    try:
        doc = json.loads(content)
    except ValueError as exc:
        raise BoardError(f"invalid '{BOARD_SCHEMA}' JSON: {exc}") from exc

    if not isinstance(doc, dict):
        raise BoardError(f"expected '{BOARD_SCHEMA}' JSON object")
    if doc.get("schema") != BOARD_SCHEMA:
        raise BoardError(f"expected schema '{BOARD_SCHEMA}', got {doc.get('schema')!r}")

    raw_title = doc.get("board_title")
    if raw_title is None:
        board_title = DEFAULT_BOARD_TITLE
    elif isinstance(raw_title, str):
        board_title = raw_title if raw_title.strip() else DEFAULT_BOARD_TITLE
    else:
        raise BoardError("board_title must be a string")

    raw_tasks = doc.get("tasks")
    if not isinstance(raw_tasks, list):
        raise BoardError("tasks must be a JSON array")

    tasks = ensure_unique_tasks(
        [parse_task_entry(item, idx, strict_schema=True) for idx, item in enumerate(raw_tasks)]
    )
    extra = {k: v for k, v in doc.items() if k not in KNOWN_BOARD_KEYS}
    return AgentBoard(board_title=board_title, tasks=tasks, extra=extra)


def format_board_json(board: AgentBoard) -> str:
    return json.dumps(board.to_dict(), indent=2, ensure_ascii=False)


def first_heading_or_line(content: str) -> str:
    for line in content.splitlines():
        cleaned = strip_controls(line)
        if not cleaned:
            continue
        stripped = cleaned.lstrip("#").strip()
        if stripped.startswith("- [ ] ") or stripped.startswith("- [x] ") or stripped.startswith("- [X] "):
            stripped = stripped[6:].strip()
        elif stripped.startswith("- ") or stripped.startswith("* "):
            stripped = stripped[2:].strip()
        if stripped:
            return stripped
    return ""


def build_initial_board(content: str, args: dict[str, Any], opts: BoardOptions) -> AgentBoard:
    raw_explicit_title = args.get("board_title") if "board_title" in args else args.get("title")
    explicit_title = (
        strip_controls(coerce_scalar_str(raw_explicit_title, "board_title"))
        if raw_explicit_title is not None
        else ""
    )

    if isinstance(args.get("tasks"), list) and args["tasks"]:
        tasks = ensure_unique_tasks(
            [parse_task_entry(item, idx, strict_schema=False) for idx, item in enumerate(args["tasks"])]
        )
        return AgentBoard(
            board_title=explicit_title or DEFAULT_BOARD_TITLE,
            tasks=tasks,
            extra={},
        )

    trimmed = content.strip()
    if trimmed.startswith("{") or trimmed.startswith("["):
        try:
            parsed = json.loads(trimmed)
        except ValueError:
            parsed = None
        if isinstance(parsed, dict) and parsed.get("schema") == BOARD_SCHEMA:
            board = parse_board_json(trimmed)
            if explicit_title:
                board.board_title = explicit_title
            if not board.tasks:
                board.tasks.append(
                    BoardTask(
                        id=DEFAULT_TASK_ID,
                        title=DEFAULT_TASK_TITLE,
                        owner=opts.default_owner,
                        status="pending",
                        step="",
                        artifact_commit="",
                        extra={},
                    )
                )
            return board
        if isinstance(parsed, dict) and isinstance(parsed.get("tasks"), list) and parsed["tasks"]:
            tasks = ensure_unique_tasks(
                [parse_task_entry(item, idx, strict_schema=False) for idx, item in enumerate(parsed["tasks"])]
            )
            raw_bt = parsed.get("board_title")
            bt = strip_controls(raw_bt) if isinstance(raw_bt, str) and strip_controls(raw_bt) else DEFAULT_BOARD_TITLE
            return AgentBoard(board_title=explicit_title or bt, tasks=tasks, extra={})
        if isinstance(parsed, list) and parsed:
            tasks = ensure_unique_tasks(
                [parse_task_entry(item, idx, strict_schema=False) for idx, item in enumerate(parsed)]
            )
            return AgentBoard(board_title=explicit_title or DEFAULT_BOARD_TITLE, tasks=tasks, extra={})

    task_id = (
        strip_controls(coerce_scalar_str(args.get("task_id"), "task_id"))
        if args.get("task_id") is not None
        else ""
    ) or DEFAULT_TASK_ID

    arg_task_title = (
        strip_controls(coerce_scalar_str(args.get("task_title"), "task_title"))
        if args.get("task_title") is not None
        else ""
    )
    inferred_title = first_heading_or_line(content)
    task_title = arg_task_title or inferred_title or DEFAULT_TASK_TITLE

    arg_owner = (
        strip_controls(coerce_scalar_str(args.get("owner"), "owner"))
        if args.get("owner") is not None
        else ""
    )
    owner = arg_owner if arg_owner else opts.default_owner

    status = (
        strip_controls(coerce_scalar_str(args.get("status"), "status"))
        if args.get("status") is not None
        else ""
    ) or "pending"

    step = (
        strip_controls(coerce_scalar_str(args.get("step"), "step"))
        if args.get("step") is not None
        else ""
    )
    raw_commit = args.get("artifact_commit") if "artifact_commit" in args else args.get("commit")
    artifact_commit = (
        strip_controls(coerce_scalar_str(raw_commit, "artifact_commit"))
        if raw_commit is not None
        else ""
    )

    return AgentBoard(
        board_title=explicit_title or DEFAULT_BOARD_TITLE,
        tasks=[
            BoardTask(
                id=task_id,
                title=task_title,
                owner=owner,
                status=status,
                step=step,
                artifact_commit=artifact_commit,
                extra={},
            )
        ],
        extra={},
    )


def render_board_mermaid(board: AgentBoard) -> str:
    lines = ["flowchart LR", f"  B0[{mermaid_quoted_label(board.board_title, DEFAULT_BOARD_TITLE)}]"]
    if not board.tasks:
        lines.append(f'  B0 --> E0[{mermaid_quoted_label("no tasks")}]')
        return "\n".join(lines)

    for idx, task in enumerate(board.tasks):
        tid = strip_controls(task.id) or f"task-{idx + 1}"
        ttitle = strip_controls(task.title) or tid
        task_label = f"{tid}: {ttitle}" if ttitle != tid else tid
        owner_disp = strip_controls(task.owner) or "unassigned"
        status_disp = strip_controls(task.status) or "pending"
        state_label = f"status: {status_disp} | owner: {owner_disp}"

        lines.append(f"  B0 --> T{idx}[{mermaid_quoted_label(task_label, tid)}]")
        lines.append(f"  T{idx} --> S{idx}[{mermaid_quoted_label(state_label, status_disp)}]")

        step_disp = strip_controls(task.step)
        commit_disp = strip_controls(task.artifact_commit)
        if step_disp or commit_disp:
            meta_parts: list[str] = []
            if step_disp:
                meta_parts.append(f"step: {step_disp}")
            if commit_disp:
                meta_parts.append(f"commit: {commit_disp}")
            lines.append(f"  S{idx} --> A{idx}[{mermaid_quoted_label(' | '.join(meta_parts), 'progress')}]")

    return "\n".join(lines)


def render_overview_markdown(board: AgentBoard, target_buffer: str) -> str:
    safe_title = strip_controls(board.board_title, max_chars=120).replace("`", "'") or DEFAULT_BOARD_TITLE
    safe_buf = strip_controls(target_buffer, max_chars=64).replace("`", "'") or "handoff"
    mermaid_src = render_board_mermaid(board)
    return (
        f"# {safe_title}\n\n"
        f"Cross-device E2EE agent handoff board (`{BOARD_SCHEMA}`) isolated in buffer `{safe_buf}`.\n\n"
        f"```mermaid\n{mermaid_src}\n```\n"
    )


def render_board_kv_items(board: AgentBoard) -> list[dict[str, str]]:
    items: list[dict[str, str]] = [
        {"key": "board_title", "value": strip_controls(board.board_title) or DEFAULT_BOARD_TITLE},
        {"key": "task_count", "value": str(len(board.tasks))},
    ]
    for idx, task in enumerate(board.tasks):
        prefix = strip_controls(task.id) or f"task-{idx + 1}"
        items.extend(
            [
                {"key": f"{prefix}.title", "value": strip_controls(task.title)},
                {"key": f"{prefix}.status", "value": strip_controls(task.status)},
                {"key": f"{prefix}.owner", "value": strip_controls(task.owner)},
                {"key": f"{prefix}.step", "value": strip_controls(task.step)},
                {"key": f"{prefix}.artifact_commit", "value": strip_controls(task.artifact_commit)},
            ]
        )
    return items


def summarize_board_transition(board: AgentBoard) -> str:
    title = strip_controls(board.board_title, max_chars=60) or DEFAULT_BOARD_TITLE
    if not board.tasks:
        return strip_controls(f"[{title}] 0 tasks", max_chars=MAX_TOAST_CHARS)

    parts: list[str] = []
    for task in board.tasks:
        tid = strip_controls(task.id, max_chars=32) or "task"
        status = strip_controls(task.status, max_chars=32) or "pending"
        owner = strip_controls(task.owner, max_chars=32) or "unassigned"
        seg = f"{tid}: status={status} owner={owner}"
        step = strip_controls(task.step, max_chars=32)
        commit = strip_controls(task.artifact_commit, max_chars=32)
        if step:
            seg += f" step={step}"
        if commit:
            seg += f" commit={commit}"
        parts.append(seg)

    return strip_controls(f"[{title}] " + "; ".join(parts), max_chars=MAX_TOAST_CHARS)


def select_target_task(board: AgentBoard, args: dict[str, Any]) -> BoardTask:
    if not board.tasks:
        raise BoardError("agent board contains no tasks")

    raw_tid = args.get("task_id")
    task_id = strip_controls(coerce_scalar_str(raw_tid, "task_id")) if raw_tid is not None else ""
    if task_id:
        for task in board.tasks:
            if task.id == task_id:
                return task
        raise BoardError(f"task '{task_id}' not found on agent board")

    if len(board.tasks) == 1:
        return board.tasks[0]
    raise BoardError("args.task_id is required when agent board contains multiple tasks")


def validate_mynote_bin(raw_bin: str) -> str:
    trimmed = raw_bin.strip()
    if not trimmed:
        raise BoardError("MYNOTE_BIN environment variable is missing or empty")
    if any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in trimmed):
        raise BoardError("MYNOTE_BIN contains forbidden control characters")
    leaf = os.path.basename(trimmed.replace("\\", "/")).strip().rstrip(" .").lower()
    if not leaf or leaf.endswith((".bat", ".cmd")) or leaf in ("cmd", "cmd.exe"):
        raise BoardError(f"MYNOTE_BIN forbids batch scripts and cmd.exe: '{trimmed}'")
    return trimmed


def run_mynote_json(
    environ: Mapping[str, str],
    sub_args: list[str],
    stdin_text: str | None = None,
) -> Any:
    bin_path = validate_mynote_bin(environ.get("MYNOTE_BIN", ""))
    run_kwargs: dict[str, Any] = {}
    if os.name == "nt":
        run_kwargs["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)

    stdin_bytes = stdin_text.encode("utf-8") if stdin_text is not None else None
    try:
        completed = subprocess.run(
            [bin_path, *sub_args],
            input=stdin_bytes,
            stdin=None if stdin_bytes is not None else subprocess.DEVNULL,
            capture_output=True,
            env=dict(environ),
            shell=False,
            timeout=SUBPROCESS_TIMEOUT_SEC,
            **run_kwargs,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise BoardError(f"MYNOTE_BIN {' '.join(sub_args[:2])} invocation failed: {exc}") from exc

    stdout_text = (completed.stdout or b"").decode("utf-8", errors="replace").strip()
    if not stdout_text:
        stderr_raw = (completed.stderr or b"").decode("utf-8", errors="replace")
        stderr_tail = strip_controls(stderr_raw, max_chars=200)
        raise BoardError(
            f"MYNOTE_BIN {' '.join(sub_args[:2])} returned empty stdout "
            f"(exit={completed.returncode}, stderr={stderr_tail})"
        )

    try:
        envelope = json.loads(stdout_text)
    except ValueError as exc:
        raise BoardError(f"MYNOTE_BIN {' '.join(sub_args[:2])} emitted invalid JSON: {exc}") from exc

    if not isinstance(envelope, dict):
        raise BoardError(f"MYNOTE_BIN {' '.join(sub_args[:2])} envelope must be a JSON object")
    if envelope.get("ok") is True:
        return envelope.get("data")

    err_obj = envelope.get("error") if isinstance(envelope.get("error"), dict) else {}
    err_code = str(err_obj.get("code") or "UNKNOWN_ERROR")
    err_msg = strip_controls(str(err_obj.get("message") or completed.stderr or "CLI error"), max_chars=200)
    raise BoardError(f"MYNOTE_BIN {' '.join(sub_args[:2])} failed [{err_code}]: {err_msg}")


def execute_init_board(
    content: str,
    args: dict[str, Any],
    opts: BoardOptions,
    environ: Mapping[str, str],
) -> dict[str, Any]:
    board = build_initial_board(content, args, opts)
    overview_md = render_overview_markdown(board, opts.target_buffer)
    receipt = run_mynote_json(
        environ,
        ["add", "--buf", opts.target_buffer, "--lang", "markdown", "--json"],
        stdin_text=overview_md,
    )
    if not isinstance(receipt, dict):
        raise BoardError("MYNOTE_BIN add --json did not return a receipt object")
    overview_block_id = receipt.get("block_id")
    if not isinstance(overview_block_id, str) or not overview_block_id.strip():
        raise BoardError("MYNOTE_BIN add --json receipt is missing 'block_id'")

    return {
        "kind": "insert_block",
        "buffer": opts.target_buffer,
        "after_block_id": overview_block_id.strip(),
        "lang": "json",
        "content": format_board_json(board),
    }


def apply_task_metadata_updates(task: BoardTask, args: dict[str, Any]) -> None:
    if "step" in args and args["step"] is not None:
        task.step = strip_controls(coerce_scalar_str(args["step"], "step"))
    raw_commit = args.get("artifact_commit") if "artifact_commit" in args else args.get("commit")
    if raw_commit is not None:
        task.artifact_commit = strip_controls(coerce_scalar_str(raw_commit, "artifact_commit"))
    if "task_title" in args and args["task_title"] is not None:
        new_title = strip_controls(coerce_scalar_str(args["task_title"], "task_title"))
        if new_title:
            task.title = new_title


def execute_claim_task(content: str, args: dict[str, Any], opts: BoardOptions) -> dict[str, Any]:
    board = parse_board_json(content)
    task = select_target_task(board, args)

    arg_owner = (
        strip_controls(coerce_scalar_str(args.get("owner"), "owner"))
        if args.get("owner") is not None
        else ""
    )
    task.owner = arg_owner if arg_owner else opts.default_owner
    task.status = "in_progress"
    apply_task_metadata_updates(task, args)

    return {
        "kind": "replace_content",
        "content": format_board_json(board),
        "lang": "json",
    }


def execute_handoff_task(content: str, args: dict[str, Any]) -> dict[str, Any]:
    board = parse_board_json(content)
    task = select_target_task(board, args)

    if "next_owner" in args and args["next_owner"] is not None:
        task.owner = strip_controls(coerce_scalar_str(args["next_owner"], "next_owner"))
    elif "owner" in args and args["owner"] is not None:
        task.owner = strip_controls(coerce_scalar_str(args["owner"], "owner"))
    else:
        task.owner = ""

    arg_status = (
        strip_controls(coerce_scalar_str(args.get("status"), "status"))
        if args.get("status") is not None
        else ""
    )
    task.status = arg_status or "handoff_ready"
    apply_task_metadata_updates(task, args)

    return {
        "kind": "replace_content",
        "content": format_board_json(board),
        "lang": "json",
    }


def execute_on_board_saved(
    req: dict[str, Any],
    content: str,
    opts: BoardOptions,
    environ: Mapping[str, str],
) -> dict[str, Any]:
    raw_event = req.get("event")
    if raw_event is not None:
        if not isinstance(raw_event, dict) or raw_event.get("event") != "block.saved":
            return {"kind": "noop"}
        actor = str(raw_event.get("actor") or "").strip()
        if actor.startswith("plugin:"):
            return {"kind": "noop"}
        payload = raw_event.get("payload")
        if not isinstance(payload, dict) or payload.get("is_locked") is True:
            return {"kind": "noop"}
        ev_buffer_id = payload.get("buffer_id")
        if not isinstance(ev_buffer_id, str) or not ev_buffer_id.strip():
            return {"kind": "noop"}
        ev_buffer_id = ev_buffer_id.strip()
        req_buf = req.get("buffer_id")
        if isinstance(req_buf, str) and req_buf.strip() and req_buf.strip() != ev_buffer_id:
            return {"kind": "noop"}
        effective_content = content if content else (payload.get("content") if isinstance(payload.get("content"), str) else "")
    else:
        req_buf = req.get("buffer_id")
        if not isinstance(req_buf, str) or not req_buf.strip():
            return {"kind": "noop"}
        ev_buffer_id = req_buf.strip()
        effective_content = content

    raw_buffers = run_mynote_json(environ, ["buf", "ls", "--json"])
    if not isinstance(raw_buffers, list):
        return {"kind": "noop"}

    matched_buffer_ids: set[str] = set()
    for buf in raw_buffers:
        if not isinstance(buf, dict):
            continue
        bid = buf.get("id")
        bname = buf.get("name")
        if isinstance(bid, str) and bid.strip():
            clean_id = bid.strip()
            clean_name = bname.strip() if isinstance(bname, str) else ""
            if clean_name == opts.target_buffer or clean_id == opts.target_buffer:
                matched_buffer_ids.add(clean_id)

    if ev_buffer_id not in matched_buffer_ids:
        return {"kind": "noop"}

    if not effective_content.strip():
        return {"kind": "noop"}

    try:
        board = parse_board_json(effective_content)
    except BoardError:
        return {"kind": "noop"}

    return {
        "kind": "toast",
        "level": "info",
        "message": summarize_board_transition(board),
    }


def handle_request(req: dict[str, Any], environ: Mapping[str, str]) -> dict[str, Any]:
    opts, args = parse_options(req.get("args"))
    slot = str(req.get("slot") or "command").strip().lower()
    action = str(req.get("action") or "").strip()
    content = req.get("content")
    if not isinstance(content, str):
        raise BoardError("request 'content' must be a string")

    if action == "init-board":
        if slot != "command":
            raise BoardError(f"action 'init-board' cannot run on '{slot}' slot")
        return execute_init_board(content, args, opts, environ)

    if action == "claim-task":
        if slot != "command":
            raise BoardError(f"action 'claim-task' cannot run on '{slot}' slot")
        return execute_claim_task(content, args, opts)

    if action == "handoff-task":
        if slot != "command":
            raise BoardError(f"action 'handoff-task' cannot run on '{slot}' slot")
        return execute_handoff_task(content, args)

    if action == "inspect-board":
        if slot not in ("inspector", "command"):
            raise BoardError(f"action 'inspect-board' cannot run on '{slot}' slot")
        board = parse_board_json(content)
        return {
            "kind": "view",
            "title": "Render Agent Board Mermaid Flow",
            "view": {
                "kind": "mermaid",
                "source": render_board_mermaid(board),
            },
        }

    if action == "inspect-board-kv":
        if slot not in ("inspector", "command"):
            raise BoardError(f"action 'inspect-board-kv' cannot run on '{slot}' slot")
        board = parse_board_json(content)
        return {
            "kind": "view",
            "title": "Inspect Agent Board Summary",
            "view": {
                "kind": "kv",
                "items": render_board_kv_items(board),
            },
        }

    if action == "on-board-saved":
        if slot != "reactor":
            raise BoardError(f"action 'on-board-saved' requires 'reactor' slot, got '{slot}'")
        return execute_on_board_saved(req, content, opts, environ)

    raise BoardError(f"unknown agent-board action '{action}'")


def main() -> int:
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        try:
            payload = json.loads(line)
            if not isinstance(payload, dict):
                raise BoardError("worker request line must be a JSON object")
            result = handle_request(payload, os.environ)
            sys.stdout.write(json.dumps(result, ensure_ascii=False) + "\n")
            sys.stdout.flush()
        except Exception as exc:
            err_msg = strip_controls(str(exc) or exc.__class__.__name__, max_chars=400)
            sys.stderr.write(f"agent-board error: {err_msg}\n")
            sys.stderr.flush()
            sys.stdout.write(json.dumps({"kind": "error", "error": err_msg}, ensure_ascii=False) + "\n")
            sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
