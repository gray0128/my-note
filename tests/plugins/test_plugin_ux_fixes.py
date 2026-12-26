#!/usr/bin/env python3
"""Focused unit tests for official plugin UX fixes (manifest md support, hints, warnings, truncation)."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import sys
import tomllib
import unittest
from unittest import mock

PLUGINS_ROOT = Path(__file__).resolve().parents[2] / "plugins"


def _load_plugin_module(plugin_id: str, module_name: str):
    path = PLUGINS_ROOT / plugin_id / "main.py"
    spec = importlib.util.spec_from_file_location(module_name, path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules[module_name] = mod
    spec.loader.exec_module(mod)
    return mod


class TestPluginUxFixes(unittest.TestCase):
    def test_markdown_plugins_include_md_alias_in_manifests(self) -> None:
        checks = [
            ("bi-translate", "transforms", "interleave-translate"),
            ("bi-translate", "inspectors", "preview-bi-diff"),
            ("bi-translate", "inspectors", "dict-lookup"),
            ("bi-translate", "inspectors", "explain-english"),
            ("html-capsule", "commands", "export-html"),
            ("html-capsule", "commands", "export-capsule"),
            ("html-capsule", "inspectors", "preview-html"),
            ("micro-handoff", "commands", "send-handoff"),
            ("dead-drop", "commands", "send-drop"),
            ("dead-drop", "commands", "render-drop-client"),
            ("oplog-timeline", "inspectors", "preview-timeline"),
            ("calc", "commands", "eval-replace"),
            ("calc", "commands", "eval-table"),
            ("calc", "inspectors", "eval-gutter"),
        ]
        for plugin_id, section, action_id in checks:
            with self.subTest(plugin_id=plugin_id, section=section, action_id=action_id):
                data = tomllib.loads((PLUGINS_ROOT / plugin_id / "plugin.toml").read_text(encoding="utf-8"))
                entries = data["contributes"][section]
                match = next(e for e in entries if e["id"] == action_id)
                self.assertIn("markdown", match["languages"])
                self.assertIn("md", match["languages"])

    def test_html_capsule_missing_passphrase_mentions_desktop_settings(self) -> None:
        hc = _load_plugin_module("html-capsule", "html_capsule_ux_main")
        req = hc.parse_request(
            '{"slot":"command","action":"export-capsule","content":"hello","lang":"markdown","args":{}}'
        )
        with self.assertRaises(hc.PluginError) as ctx:
            hc.dispatch(req)
        msg = str(ctx.exception)
        self.assertIn("Desktop Plugin Settings", msg)
        self.assertIn("mynote ext config html-capsule --set-secret passphrase", msg)

    def test_micro_handoff_zero_peers_emits_warning_toast(self) -> None:
        mh = _load_plugin_module("micro-handoff", "micro_handoff_ux_main")
        with mock.patch.object(mh, "push_ephemeral_via_cli", return_value={"delivered_to": 0}):
            resp = mh.handle_request(
                {
                    "slot": "command",
                    "action": "send-handoff",
                    "content": "https://example.com/pr/99",
                    "args": {},
                }
            )
        self.assertEqual(resp["kind"], "toast")
        self.assertEqual(resp["level"], "warning")
        self.assertIn("0 online desktop", resp["message"])

        with mock.patch.object(mh, "push_ephemeral_via_cli", return_value={"delivered_to": 2}):
            resp_ok = mh.handle_request(
                {
                    "slot": "command",
                    "action": "send-handoff",
                    "content": "https://example.com/pr/99",
                    "args": {},
                }
            )
        self.assertEqual(resp_ok["kind"], "toast")
        self.assertEqual(resp_ok["level"], "success")
        self.assertIn("2 online desktop", resp_ok["message"])

    def test_query_runner_inspect_sql_surfaces_truncation_in_title(self) -> None:
        qr = _load_plugin_module("query-runner", "query_runner_ux_main")
        sql = (
            "CREATE TABLE t(n INT); "
            "INSERT INTO t VALUES (1),(2),(3),(4); "
            "SELECT n FROM t ORDER BY n;"
        )
        trunc_resp = qr.handle_request(
            {
                "slot": "inspector",
                "action": "inspect-sql",
                "content": sql,
                "lang": "sql",
                "args": {"max_sql_rows": 2},
            }
        )
        self.assertEqual(trunc_resp["kind"], "view")
        self.assertEqual(trunc_resp["title"], "SQL Query Result (truncated at 2 rows)")
        self.assertEqual(trunc_resp["view"]["rows"], [["1"], ["2"]])

        full_resp = qr.handle_request(
            {
                "slot": "inspector",
                "action": "inspect-sql",
                "content": sql,
                "lang": "sql",
                "args": {"max_sql_rows": 10},
            }
        )
        self.assertEqual(full_resp["title"], "SQL Query Result")
        self.assertEqual(len(full_resp["view"]["rows"]), 4)


if __name__ == "__main__":
    unittest.main()
