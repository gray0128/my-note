#!/usr/bin/env python3
"""Unit tests for plugins/quick-excerpt."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tomllib
import unittest

PLUGIN_DIR = Path(__file__).resolve().parents[2] / "plugins" / "quick-excerpt"
_spec = importlib.util.spec_from_file_location("quick_excerpt_main", PLUGIN_DIR / "main.py")
assert _spec is not None and _spec.loader is not None
main = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = main
_spec.loader.exec_module(main)


def base_req(**overrides: object) -> dict[str, object]:
    req: dict[str, object] = {
        "slot": "command",
        "action": "add-to-default-buffer",
        "content": "",
        "selection": "",
        "lang": "text",
        "buffer": "notes",
        "block_id": "blk-1",
        "args": {},
    }
    req.update(overrides)
    return req


class ManifestTests(unittest.TestCase):
    def test_plugin_toml_contract(self) -> None:
        manifest_path = PLUGIN_DIR / "plugin.toml"
        data = tomllib.loads(manifest_path.read_text(encoding="utf-8"))

        self.assertEqual(data["schema_version"], 1)
        self.assertEqual(data["id"], "quick-excerpt")
        self.assertEqual(data["name"], "Quick Excerpt to Default Buffer")
        self.assertEqual(data["version"], "0.1.0")
        self.assertEqual(data["slots"], ["command"])
        self.assertEqual(data["runtime"], "exec")
        self.assertEqual(data["mode"], "worker")
        self.assertEqual(data["idle_ttl_ms"], 120000)
        self.assertEqual(data["timeout_ms"], 5000)
        self.assertIs(data["tier2_capable"], False)
        self.assertEqual(data["scopes"], ["block:read", "block:insert"])
        self.assertEqual(data["entry"], {"launcher": "python", "script": "main.py"})

        opts = {opt["key"]: opt for opt in data["options"]}
        self.assertEqual(
            set(opts.keys()),
            {"default_buffer", "dedent_code", "detect_lang", "wrap_as_quote"},
        )
        self.assertEqual(opts["default_buffer"]["label"], "Default Buffer")
        self.assertEqual(opts["default_buffer"]["kind"], "string")
        self.assertEqual(opts["default_buffer"]["default"], "inbox")
        self.assertEqual(opts["dedent_code"]["kind"], "boolean")
        self.assertIs(opts["dedent_code"]["default"], True)
        self.assertEqual(opts["detect_lang"]["kind"], "boolean")
        self.assertIs(opts["detect_lang"]["default"], True)
        self.assertEqual(opts["wrap_as_quote"]["kind"], "boolean")
        self.assertIs(opts["wrap_as_quote"]["default"], False)

        commands = data["contributes"]["commands"]
        self.assertEqual(len(commands), 1)
        self.assertEqual(commands[0]["id"], "add-to-default-buffer")
        self.assertEqual(commands[0]["title"], "Add Selection or Block to Default Buffer")
        self.assertEqual(commands[0]["languages"], [])


class ExtractionAndNormalizationTests(unittest.TestCase):
    def test_selection_takes_priority_over_content(self) -> None:
        resp = main.handle_request(
            base_req(selection="selected line", content="full block content")
        )
        self.assertEqual(
            resp,
            {
                "kind": "insert_block",
                "buffer": "inbox",
                "lang": "text",
                "content": "selected line",
            },
        )

    def test_args_underscore_selection_takes_priority_over_content(self) -> None:
        resp = main.handle_request(
            base_req(
                selection="   ",
                content="full block content",
                args={"_selection": "from args selection"},
            )
        )
        self.assertEqual(resp["kind"], "insert_block")
        self.assertEqual(resp["content"], "from args selection")

    def test_fallback_to_content_when_selection_empty_or_whitespace(self) -> None:
        resp = main.handle_request(base_req(selection=" \t\n ", content="fallback body"))
        self.assertEqual(resp["kind"], "insert_block")
        self.assertEqual(resp["content"], "fallback body")

    def test_empty_or_whitespace_returns_toast(self) -> None:
        for sel, content in [("", ""), ("  \n\t ", "   \r\n  "), ("", "\ufeff\r\n\r\n")]:
            resp = main.handle_request(base_req(selection=sel, content=content))
            self.assertEqual(
                resp,
                {
                    "kind": "toast",
                    "level": "info",
                    "message": "No non-empty text selected to add.",
                },
            )

    def test_bom_crlf_and_trailing_blank_lines_normalized(self) -> None:
        raw = "\ufeffline 1\r\nline 2\rline 3\r\n\r\n  \r\n"
        resp = main.handle_request(base_req(selection=raw))
        self.assertEqual(resp["content"], "line 1\nline 2\nline 3")


class LanguageDetectionAndFormattingTests(unittest.TestCase):
    def test_single_fenced_code_block_unwrapped_and_dedented(self) -> None:
        fenced = "```rust\n    fn main() {\n        println!(\"hi\");\n    }\n```"
        resp = main.handle_request(base_req(selection=fenced, lang="markdown"))
        self.assertEqual(resp["lang"], "rust")
        self.assertEqual(resp["content"], 'fn main() {\n    println!("hi");\n}')

    def test_single_fenced_block_with_empty_body_returns_toast(self) -> None:
        resp = main.handle_request(base_req(selection="```python\n   \n```"))
        self.assertEqual(resp["kind"], "toast")

    def test_multiple_fenced_blocks_stay_markdown(self) -> None:
        multi = "```python\nx = 1\n```\n\n```json\n{\"a\": 1}\n```"
        resp = main.handle_request(base_req(selection=multi, lang="markdown"))
        self.assertEqual(resp["lang"], "markdown")
        self.assertEqual(resp["content"], multi)

    def test_source_specific_lang_preserved(self) -> None:
        resp = main.handle_request(
            base_req(
                selection="    x = 1\n    y = 2",
                lang="python",
                options={"detect_lang": True, "wrap_as_quote": True},
            )
        )
        self.assertEqual(resp["lang"], "python")
        self.assertEqual(resp["content"], "x = 1\ny = 2")

    def test_detect_languages(self) -> None:
        cases = [
            ('{"a": 1, "b": [2, 3]}', "json"),
            ("SELECT id, name FROM users WHERE active = 1;", "sql"),
            ("pub fn add(a: i32, b: i32) -> i32 { a + b }", "rust"),
            ("def greet(name: str) -> str:\n    return f'hi {name}'", "python"),
            ("interface User {\n  id: string;\n  active: boolean;\n}", "typescript"),
            ("const sum = (a, b) => {\n  return a + b;\n};", "javascript"),
            ("#!/usr/bin/env bash\nset -euo pipefail\necho ok", "bash"),
            ("[package]\nname = \"demo\"\nversion = \"0.1.0\"", "toml"),
            ("name: demo\nversion: 1\nenabled: true", "yaml"),
            ("# Title\n\nSee [docs](https://example.com).", "markdown"),
        ]
        for snippet, expected_lang in cases:
            with self.subTest(expected_lang=expected_lang):
                resp = main.handle_request(base_req(selection=snippet, lang="text"))
                self.assertEqual(resp["lang"], expected_lang)

    def test_detect_lang_disabled_keeps_source_or_text(self) -> None:
        resp = main.handle_request(
            base_req(
                selection='{"a": 1}',
                lang="text",
                options={"detect_lang": False},
            )
        )
        self.assertEqual(resp["lang"], "text")

    def test_dedent_disabled_preserves_indent(self) -> None:
        resp = main.handle_request(
            base_req(
                selection="    let x = 1;\n        let y = 2;",
                lang="rust",
                options={"dedent_code": False},
            )
        )
        self.assertEqual(resp["content"], "    let x = 1;\n        let y = 2;")

    def test_wrap_as_quote_with_source_buffer_footer(self) -> None:
        resp = main.handle_request(
            base_req(
                selection="First line\n\nSecond line",
                lang="text",
                buffer="meeting-notes",
                options={"wrap_as_quote": True, "default_buffer": "inbox"},
            )
        )
        self.assertEqual(resp["lang"], "markdown")
        self.assertEqual(resp["buffer"], "inbox")
        self.assertEqual(
            resp["content"],
            "> First line\n>\n> Second line\n> — from meeting-notes",
        )

    def test_wrap_as_quote_omits_footer_when_same_buffer(self) -> None:
        resp = main.handle_request(
            base_req(
                selection="Note to self",
                lang="markdown",
                buffer="inbox",
                options={"wrap_as_quote": True, "default_buffer": "inbox"},
            )
        )
        self.assertEqual(resp["lang"], "markdown")
        self.assertEqual(resp["content"], "> Note to self")

    def test_wrap_as_quote_does_not_quote_code(self) -> None:
        resp = main.handle_request(
            base_req(
                selection='{"ok": true}',
                lang="text",
                buffer="scratch",
                options={"wrap_as_quote": True, "detect_lang": True},
            )
        )
        self.assertEqual(resp["lang"], "json")
        self.assertEqual(resp["content"], '{"ok": true}')


class ValidationAndWorkerProtocolTests(unittest.TestCase):
    def test_invalid_slot_action_and_options_raise(self) -> None:
        with self.assertRaises(main.PluginError):
            main.handle_request(base_req(slot="transform"))
        with self.assertRaises(main.PluginError):
            main.handle_request(base_req(action="other-action"))
        with self.assertRaises(main.PluginError):
            main.handle_request(base_req(options={"default_buffer": ""}))
        with self.assertRaises(main.PluginError):
            main.handle_request(base_req(options={"default_buffer": "-flag"}))
        with self.assertRaises(main.PluginError):
            main.handle_request(base_req(options={"default_buffer": "a" * 65}))
        with self.assertRaises(main.PluginError):
            main.handle_request(base_req(options={"default_buffer": "bad\nname"}))
        with self.assertRaises(main.PluginError):
            main.handle_request(base_req(options={"dedent_code": "yes"}))
        # Unknown extra options are tolerated so host metadata keys never crash invocations.
        ok = main.handle_request(base_req(selection="hello", options={"unknown": True}))
        self.assertEqual(ok["kind"], "insert_block")

    def test_worker_ndjson_roundtrip_and_errors(self) -> None:
        payloads = [
            json.dumps(base_req(selection="hello world", buffer="reading")),
            "",
            json.dumps(base_req(slot="inspector")),
            "{bad json",
            json.dumps(base_req(selection="", content="")),
        ]
        proc = subprocess.run(
            [sys.executable, str(PLUGIN_DIR / "main.py")],
            input="\n".join(payloads) + "\n",
            text=True,
            capture_output=True,
            check=True,
        )
        lines = [json.loads(line) for line in proc.stdout.strip().splitlines()]
        self.assertEqual(len(lines), 4)
        self.assertEqual(lines[0]["kind"], "insert_block")
        self.assertEqual(lines[0]["buffer"], "inbox")
        self.assertEqual(lines[1]["kind"], "error")
        self.assertIn("unsupported slot", lines[1]["error"])
        self.assertEqual(lines[2]["kind"], "error")
        self.assertIn("invalid JSON", lines[2]["error"])
        self.assertEqual(lines[3]["kind"], "toast")
        self.assertIn("quick-excerpt:", proc.stderr)



    def test_daemon_exec_envelope_merged_args_and_buffer_id(self) -> None:
        resp = main.handle_request(
            {
                "v": 1,
                "plugin_id": "quick-excerpt",
                "slot": "command",
                "action": "add-to-default-buffer",
                "content": "full block",
                "lang": "markdown",
                "block_id": "01JBLK",
                "buffer_id": "reading-notes",
                "args": {
                    "default_buffer": "highlights",
                    "dedent_code": True,
                    "detect_lang": True,
                    "wrap_as_quote": True,
                    "_selection": "selected insight",
                },
            }
        )
        self.assertEqual(
            resp,
            {
                "kind": "insert_block",
                "buffer": "highlights",
                "lang": "markdown",
                "content": "> selected insight\n> — from reading-notes",
            },
        )


    def test_ulid_buffer_id_suppressed_and_fallback_default_buffer(self) -> None:
        ulid = "01JFX8Y7Z9ABCDEFGHJKMNPQRS"
        resp_ulid = main.handle_request(
            {
                "slot": "command",
                "action": "add-to-default-buffer",
                "content": "quoted text",
                "lang": "markdown",
                "buffer_id": ulid,
                "args": {"wrap_as_quote": True},
            }
        )
        self.assertEqual(resp_ulid["content"], "> quoted text")
        self.assertNotIn(ulid, resp_ulid["content"])

        resp_src = main.handle_request(
            {
                "slot": "command",
                "action": "add-to-default-buffer",
                "content": "from research",
                "lang": "markdown",
                "buffer_id": ulid,
                "args": {
                    "wrap_as_quote": True,
                    "_source_buffer": "research",
                    "_fallback_default_buffer": "captures",
                },
            }
        )
        self.assertEqual(resp_src["buffer"], "captures")
        self.assertEqual(resp_src["content"], "> from research\n> — from research")

        resp_self = main.handle_request(
            {
                "slot": "command",
                "action": "add-to-default-buffer",
                "content": "self note",
                "lang": "markdown",
                "buffer_id": ulid,
                "args": {
                    "default_buffer": "highlights",
                    "wrap_as_quote": True,
                    "_source_buffer": "highlights",
                    "_fallback_default_buffer": "captures",
                },
            }
        )
        self.assertEqual(resp_self["buffer"], "highlights")
        self.assertEqual(resp_self["content"], "> self note")


if __name__ == "__main__":
    unittest.main()
