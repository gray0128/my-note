#!/usr/bin/env python3
"""my-note official Tier-1 exec worker plugin: quick-excerpt."""

from __future__ import annotations

from dataclasses import dataclass
import json
import re
import sys
import textwrap
from typing import Any

PLUGIN_ID = "quick-excerpt"
SUPPORTED_SLOT = "command"
SUPPORTED_ACTION = "add-to-default-buffer"

GENERIC_LANGS = frozenset({"", "text", "plain", "plaintext", "txt", "markdown", "md"})
PROSE_LANGS = frozenset({"markdown", "text"})
CODE_LANGS = frozenset(
    {
        "json",
        "sql",
        "rust",
        "python",
        "typescript",
        "javascript",
        "bash",
        "toml",
        "yaml",
        "go",
        "c",
        "cpp",
        "java",
        "html",
        "css",
        "xml",
        "diff",
        "sh",
        "zsh",
        "fish",
        "js",
        "ts",
        "py",
        "rs",
        "yml",
    }
)

LANG_ALIASES = {
    "py": "python",
    "python3": "python",
    "rs": "rust",
    "js": "javascript",
    "jsx": "javascript",
    "mjs": "javascript",
    "cjs": "javascript",
    "ts": "typescript",
    "tsx": "typescript",
    "sh": "bash",
    "shell": "bash",
    "zsh": "bash",
    "yml": "yaml",
    "md": "markdown",
    "txt": "text",
    "plain": "text",
    "plaintext": "text",
}

FENCE_OPEN_RE = re.compile(r"^ {0,3}(`{3,}|~{3,})([^\n]*)$")
MD_HEADING_RE = re.compile(r"(?m)^ {0,3}#{1,6}\s+\S")
MD_LIST_RE = re.compile(r"(?m)^ {0,3}(?:[-*+]|\d+\.)\s+\S")
MD_LINK_RE = re.compile(r"\[[^\]]+\]\([^)\s]+\)")
MD_QUOTE_RE = re.compile(r"(?m)^ {0,3}>\s+")
TOML_SECTION_RE = re.compile(r"(?m)^\[{1,2}[A-Za-z0-9_.-]+\]{1,2}\s*$")
TOML_KV_RE = re.compile(r'(?m)^[A-Za-z0-9_-]+\s*=\s*(?:"[^"]*"|\'[^\']*\'|true|false|\[|\d)')
YAML_KV_RE = re.compile(r"(?m)^[A-Za-z_][A-Za-z0-9_.-]*\s*:\s*(?:\S.*)?$")
SQL_START_RE = re.compile(
    r"(?is)^\s*(?:SELECT|INSERT\s+INTO|UPDATE|DELETE\s+FROM|WITH|CREATE\s+(?:TABLE|INDEX|VIEW)|ALTER\s+TABLE|DROP\s+(?:TABLE|INDEX|VIEW))\b"
)
SQL_CLAUSE_RE = re.compile(r"(?i)\b(?:FROM|WHERE|JOIN|VALUES|SET|GROUP\s+BY|ORDER\s+BY|LIMIT|INTO)\b")
RUST_RE = re.compile(
    r"(?m)\b(?:fn\s+[A-Za-z_]\w*\s*(?:<[^>]*>)?\s*\(|impl\b|pub\s+(?:fn|struct|enum|trait|mod|use|type|const)|let\s+mut\b|match\s+\w+|#\[derive|println!|eprintln!)"
)
PY_RE = re.compile(
    r"(?m)^(?:from\s+[A-Za-z_.]+\s+import\s+|import\s+[A-Za-z_.]+|def\s+[A-Za-z_]\w*\s*\(.*\)\s*(?:->\s*[^:]+)?:\s*$|class\s+[A-Za-z_]\w*.*:\s*$|if\s+__name__\s*==\s*['\"]__main__['\"]:\s*$|@[A-Za-z_][\w.]*)"
)
TS_RE = re.compile(
    r"(?m)\b(?:interface\s+[A-Z]\w*|type\s+[A-Z]\w*\s*=|export\s+(?:interface|type)|readonly\s+\w+|as\s+const|:\s*(?:string|number|boolean|unknown|any|void|never)\b)"
)
JS_RE = re.compile(
    r"(?m)\b(?:const|let|var)\s+[A-Za-z_$][\w$]*\s*=|function\s+[A-Za-z_$][\w$]*\s*\(|export\s+(?:default\s+)?(?:function|const|class)|=>\s*\{|console\.log\("
)
BASH_SHEBANG_RE = re.compile(r"^#!\s*/(?:usr/)?bin/(?:env\s+)?(?:ba|z|da)?sh\b")
BASH_CMD_RE = re.compile(
    r"(?m)^(?:\$\s+)?(?:export\s+[A-Z_][A-Z0-9_]*=|echo\s+|cd\s+|ls\s+|mkdir\s+|rm\s+|cp\s+|mv\s+|chmod\s+|curl\s+|wget\s+|grep\s+|sed\s+|awk\s+|cat\s+|git\s+|cargo\s+|python3?\s+|npm\s+|pnpm\s+|yarn\s+|docker\s+|if\s+\[|for\s+\w+\s+in\s+|set\s+-[eou]+)"
)


class PluginError(ValueError):
    """Raised on invalid plugin slot, action, payload, or options."""


@dataclass(frozen=True)
class Options:
    default_buffer: str = "inbox"
    dedent_code: bool = True
    detect_lang: bool = True
    wrap_as_quote: bool = False


def validate_buffer_name(value: Any) -> str:
    if not isinstance(value, str):
        raise PluginError("option 'default_buffer' must be a string")
    if not (1 <= len(value) <= 64):
        raise PluginError("option 'default_buffer' must be 1..=64 characters long")
    if value.startswith("-"):
        raise PluginError("option 'default_buffer' must not start with '-'")
    for ch in value:
        if ord(ch) < 0x20 or ord(ch) == 0x7F or not ch.isprintable():
            raise PluginError("option 'default_buffer' must contain only printable non-control characters")
    return value


def _validate_bool(name: str, value: Any) -> bool:
    if not isinstance(value, bool):
        raise PluginError(f"option '{name}' must be a boolean")
    return value


ULID_RE = re.compile(r"^[0-9A-HJKMNP-TV-Z]{26}$")


def parse_options(raw_options: Any) -> Options:
    if raw_options is None:
        return Options()
    if not isinstance(raw_options, dict):
        raise PluginError("options must be a JSON object")

    default_buffer = (
        validate_buffer_name(raw_options["default_buffer"])
        if "default_buffer" in raw_options
        else "inbox"
    )
    dedent_code = (
        _validate_bool("dedent_code", raw_options["dedent_code"])
        if "dedent_code" in raw_options
        else True
    )
    detect_lang = (
        _validate_bool("detect_lang", raw_options["detect_lang"])
        if "detect_lang" in raw_options
        else True
    )
    wrap_as_quote = (
        _validate_bool("wrap_as_quote", raw_options["wrap_as_quote"])
        if "wrap_as_quote" in raw_options
        else False
    )
    return Options(
        default_buffer=default_buffer,
        dedent_code=dedent_code,
        detect_lang=detect_lang,
        wrap_as_quote=wrap_as_quote,
    )


def normalize_text(text: str) -> str:
    if text.startswith("\ufeff"):
        text = text[1:]
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    lines = text.split("\n")
    while lines and lines[-1].strip() == "":
        lines.pop()
    return "\n".join(lines)


def canonical_lang(lang: str | None) -> str:
    if not lang:
        return ""
    cleaned = lang.strip().lower().split()[0] if lang.strip() else ""
    return LANG_ALIASES.get(cleaned, cleaned)


def extract_single_fenced_block(text: str) -> tuple[str, str] | None:
    lines = text.split("\n")
    if len(lines) < 2:
        return None
    open_match = FENCE_OPEN_RE.match(lines[0])
    if not open_match:
        return None
    fence_marker = open_match.group(1)
    fence_char = fence_marker[0]
    fence_len = len(fence_marker)
    info = open_match.group(2).strip()
    close_re = re.compile(rf"^ {{0,3}}{re.escape(fence_char)}{{{fence_len},}}\s*$")

    # Reject if the fence closes before the final line (multiple blocks / trailing prose).
    for idx in range(1, len(lines) - 1):
        if close_re.match(lines[idx]):
            return None
    if not close_re.match(lines[-1]):
        return None

    body = "\n".join(lines[1:-1])
    lang = canonical_lang(info)
    return lang, body


def _is_valid_json(text: str) -> bool:
    stripped = text.strip()
    if not stripped or stripped[0] not in "{[":
        return False
    try:
        json.loads(stripped)
        return True
    except json.JSONDecodeError:
        return False


def detect_language(text: str, source_lang: str, wrap_as_quote: bool) -> str:
    stripped = text.strip()
    if not stripped:
        return "markdown" if wrap_as_quote else (source_lang or "text")

    if _is_valid_json(stripped):
        return "json"

    if SQL_START_RE.match(stripped) and (SQL_CLAUSE_RE.search(stripped) or ";" in stripped):
        return "sql"

    if BASH_SHEBANG_RE.match(stripped):
        return "bash"

    if RUST_RE.search(stripped):
        return "rust"

    if PY_RE.search(stripped):
        return "python"

    if TS_RE.search(stripped) and (JS_RE.search(stripped) or "interface " in stripped or "type " in stripped):
        return "typescript"

    if JS_RE.search(stripped):
        return "javascript"

    # Check Markdown before TOML/YAML/Bash for headings, fences, links, or quotes.
    has_md_fence = any(FENCE_OPEN_RE.match(line) for line in text.split("\n"))
    if has_md_fence or MD_HEADING_RE.search(text) or MD_LINK_RE.search(text) or MD_QUOTE_RE.search(text):
        return "markdown"

    if TOML_SECTION_RE.search(stripped) and TOML_KV_RE.search(stripped):
        return "toml"
    toml_kv_lines = TOML_KV_RE.findall(stripped)
    if len(toml_kv_lines) >= 2 and not stripped.startswith("{"):
        return "toml"

    non_empty_lines = [line for line in stripped.split("\n") if line.strip() and not line.strip().startswith("#")]
    if non_empty_lines:
        yaml_hits = len(YAML_KV_RE.findall(stripped))
        if yaml_hits >= 2 and yaml_hits >= len(non_empty_lines) * 0.6:
            return "yaml"

    if BASH_CMD_RE.search(stripped):
        return "bash"

    if MD_LIST_RE.search(text):
        return "markdown"

    if wrap_as_quote:
        return "markdown"
    if source_lang:
        return source_lang
    return "text"


def _has_shared_indent(text: str) -> bool:
    non_empty = [line for line in text.split("\n") if line.strip()]
    if not non_empty:
        return False
    return all(line[0] in (" ", "\t") for line in non_empty)


def _format_blockquote(text: str, source_buffer: str | None, default_buffer: str) -> str:
    quoted_lines = [f"> {line}" if line != "" else ">" for line in text.split("\n")]
    if source_buffer and source_buffer.strip() and source_buffer.strip() != default_buffer:
        quoted_lines.append(f"> — from {source_buffer.strip()}")
    return "\n".join(quoted_lines)


def _extract_raw_excerpt(req: dict[str, Any], args: dict[str, Any]) -> str:
    selection = req.get("selection")
    if isinstance(selection, str) and selection.strip():
        return selection
    arg_selection = args.get("_selection")
    if isinstance(arg_selection, str) and arg_selection.strip():
        return arg_selection
    content = req.get("content")
    if isinstance(content, str):
        return content
    return ""


def handle_request(req: Any) -> dict[str, Any]:
    if not isinstance(req, dict):
        raise PluginError("request must be a JSON object")

    slot = req.get("slot")
    if slot != SUPPORTED_SLOT:
        raise PluginError(f"unsupported slot: {slot!r} (expected {SUPPORTED_SLOT!r})")

    action = req.get("action")
    if action != SUPPORTED_ACTION:
        raise PluginError(f"unsupported action: {action!r} (expected {SUPPORTED_ACTION!r})")

    raw_args = req.get("args")
    if raw_args is None:
        args: dict[str, Any] = {}
    elif isinstance(raw_args, dict):
        args = raw_args
    else:
        raise PluginError("field 'args' must be a JSON object")

    raw_options = req.get("options")
    if raw_options is None and "_options" in args:
        raw_options = args["_options"]
    if raw_options is not None:
        opts = parse_options(raw_options)
    else:
        merged_opts = {k: v for k, v in args.items() if not str(k).startswith("_")}
        opts = parse_options(merged_opts)

    fallback_buf = args.get("_fallback_default_buffer")
    if (
        opts.default_buffer == "inbox"
        and isinstance(fallback_buf, str)
        and fallback_buf.strip()
        and fallback_buf.strip() != "inbox"
    ):
        opts = Options(
            default_buffer=validate_buffer_name(fallback_buf.strip()),
            dedent_code=opts.dedent_code,
            detect_lang=opts.detect_lang,
            wrap_as_quote=opts.wrap_as_quote,
        )

    raw_excerpt = _extract_raw_excerpt(req, args)
    normalized = normalize_text(raw_excerpt)
    if not normalized.strip():
        return {
            "kind": "toast",
            "level": "info",
            "message": "No non-empty text selected to add.",
        }

    src_lang_raw = req.get("lang")
    src_lang = canonical_lang(src_lang_raw) if isinstance(src_lang_raw, str) else ""
    src_is_generic = src_lang in GENERIC_LANGS

    fenced = extract_single_fenced_block(normalized)
    if fenced is not None:
        fence_lang, fence_body = fenced
        body = normalize_text(fence_body)
        if not body.strip():
            return {
                "kind": "toast",
                "level": "info",
                "message": "No non-empty text selected to add.",
            }
        if fence_lang and fence_lang not in GENERIC_LANGS:
            out_lang = fence_lang
            out_text = body
        elif opts.detect_lang:
            detected = detect_language(body, fence_lang or src_lang, opts.wrap_as_quote)
            out_lang = detected
            out_text = body
        else:
            out_lang = fence_lang or (src_lang if not src_is_generic else "text")
            out_text = body
    else:
        out_text = normalized
        if not src_is_generic:
            out_lang = src_lang
        elif opts.detect_lang:
            out_lang = detect_language(out_text, src_lang, opts.wrap_as_quote)
        else:
            out_lang = "markdown" if opts.wrap_as_quote else (src_lang or "text")

    if opts.dedent_code and (out_lang in CODE_LANGS or _has_shared_indent(out_text)):
        out_text = textwrap.dedent(out_text)

    raw_src_buf = args.get("_source_buffer") or req.get("buffer")
    if not raw_src_buf:
        candidate_bid = req.get("buffer_id")
        if isinstance(candidate_bid, str) and not ULID_RE.match(candidate_bid.strip()):
            raw_src_buf = candidate_bid
    source_buffer = raw_src_buf if isinstance(raw_src_buf, str) else None
    if opts.wrap_as_quote and out_lang in PROSE_LANGS:
        out_text = _format_blockquote(out_text, source_buffer, opts.default_buffer)
        out_lang = "markdown"

    return {
        "kind": "insert_block",
        "buffer": opts.default_buffer,
        "lang": out_lang,
        "content": out_text,
    }


def main() -> int:
    for raw_line in sys.stdin:
        line = raw_line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
            resp = handle_request(req)
        except json.JSONDecodeError as exc:
            msg = f"invalid JSON input: {exc}"
            sys.stderr.write(f"{PLUGIN_ID}: {msg}\n")
            sys.stderr.flush()
            resp = {"kind": "error", "error": msg}
        except PluginError as exc:
            msg = str(exc)
            sys.stderr.write(f"{PLUGIN_ID}: {msg}\n")
            sys.stderr.flush()
            resp = {"kind": "error", "error": msg}
        except Exception as exc:  # pragma: no cover - defensive worker guard
            msg = f"unexpected error: {exc}"
            sys.stderr.write(f"{PLUGIN_ID}: {msg}\n")
            sys.stderr.flush()
            resp = {"kind": "error", "error": msg}

        sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
        sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
