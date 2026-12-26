#!/usr/bin/env python3
"""Unit and integration tests for plugins/bi-translate (local 127.0.0.1 OpenAI-compatible mock server)."""

from __future__ import annotations

import http.server
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import threading
import tomllib
from typing import Any
import unittest

PLUGIN_DIR = Path(__file__).resolve().parents[2] / "plugins" / "bi-translate"
_spec = importlib.util.spec_from_file_location("bi_translate_main", PLUGIN_DIR / "main.py")
assert _spec is not None and _spec.loader is not None
bt = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = bt
_spec.loader.exec_module(bt)


class _MockOpenAIHandler(http.server.BaseHTTPRequestHandler):
    requests_log: list[dict[str, Any]] = []
    redirect_to: str = ""
    filter_reason: str = ""
    error_status: int = 0
    error_body: str = ""
    bad_sep_once: bool = False
    sse_mode: bool = False
    sse_fallback_json: bool = False
    raw_content_override: str = ""

    def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
        return

    def _send_json(self, status: int, data: dict[str, Any]) -> None:
        raw = json.dumps(data, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def _send_sse(self, events: list[str]) -> None:
        body = "".join(f"{evt}\n\n" for evt in events).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self) -> None:  # noqa: N802
        length = int(self.headers.get("Content-Length", "0"))
        body_raw = self.rfile.read(length).decode("utf-8") if length else "{}"
        payload = json.loads(body_raw) if body_raw else {}

        self.__class__.requests_log.append(
            {
                "path": self.path,
                "headers": {k.lower(): v for k, v in self.headers.items()},
                "payload": payload,
            }
        )

        if self.__class__.redirect_to:
            self.send_response(302)
            self.send_header("Location", self.__class__.redirect_to)
            self.end_headers()
            return

        if self.__class__.error_status:
            raw = self.__class__.error_body.encode("utf-8")
            self.send_response(self.__class__.error_status)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
            return

        messages = payload.get("messages", [])
        sys_prompt = messages[0]["content"] if len(messages) >= 1 else ""
        user_prompt = messages[-1]["content"] if messages else ""

        if self.__class__.filter_reason:
            self._send_json(
                200,
                {"choices": [{"message": {"content": ""}, "finish_reason": self.__class__.filter_reason}]},
            )
            return

        if self.__class__.sse_mode and payload.get("stream") is True and not self.__class__.sse_fallback_json:
            events = [
                ": heartbeat",
                "data: " + json.dumps({"choices": [{"delta": {"reasoning_content": "internal thought"}}]}),
                "data: " + json.dumps({"choices": [{"delta": {"content": "<think>plan</think>中文"}}]}),
                "data: " + json.dumps({"choices": [{"delta": {"content": "流式译文"}}]}),
                "data: [DONE]",
            ]
            self._send_sse(events)
            return

        if self.__class__.raw_content_override:
            out = self.__class__.raw_content_override
        elif "句式" in user_prompt and "其他表达方式" in user_prompt:
            out = "\n".join(f"## {sec}\n说明内容。" for sec in bt.LESSON_SECTIONS)
        elif "dictionary assistant" in sys_prompt.lower():
            term = user_prompt.splitlines()[1].strip() if "\n" in user_prompt else user_prompt
            if "compact contiguous" in sys_prompt.lower():
                if "serendipity" in term.lower():
                    out = (
                        "**serendipity** `/ˌserənˈdɪpəti/`\n"
                        "- **n.** 意外发现珍宝的运气；机缘巧合\n"
                        "- **例句**：Finding this note was pure serendipity. — 发现这条笔记纯属机缘巧合。"
                    )
                else:
                    out = (
                        "**幂等** `idempotent` `/ˌaɪdəmˈpoʊtənt/`\n"
                        "- **adj.** 幂等的；重复执行结果不变的\n"
                        "- **例句**：PUT requests should be idempotent. — PUT 请求应当是幂等的。"
                    )
            else:
                out = (
                    f"## {term}\n\n"
                    "- **音标**：`/ˌserənˈdɪpəti/`\n"
                    "- **n.** 意外发现珍宝的运气\n"
                    "- **例句**：Pure serendipity. — 纯属机缘巧合。"
                )
        elif self.__class__.bad_sep_once and bt.SEPARATOR in user_prompt:
            self.__class__.bad_sep_once = False
            out = "BROKEN_NO_SEPARATOR"
        else:
            src_block = user_prompt.split("\n\n", 1)[-1]
            to_en = "into English (英语)" in user_prompt
            to_ja = "into Japanese (日语)" in user_prompt
            to_zh_hant = "into Traditional Chinese (繁体中文)" in user_prompt
            if bt.SEPARATOR in src_block:
                parts = [p.strip() for p in src_block.split(bt.SEPARATOR)]
                if to_en:
                    out_parts = [f"EN translation #{idx + 1}" for idx, _ in enumerate(parts)]
                elif to_ja:
                    out_parts = [f"日本語訳第{idx + 1}段落" for idx, _ in enumerate(parts)]
                elif to_zh_hant:
                    out_parts = [f"繁體譯文第{idx + 1}段" for idx, _ in enumerate(parts)]
                else:
                    out_parts = [f"中文译文第{idx + 1}段" for idx, _ in enumerate(parts)]
                out = f"\n{bt.SEPARATOR}\n".join(out_parts)
            else:
                if to_en:
                    out = "EN translation"
                elif to_ja:
                    out = "日本語訳です"
                elif to_zh_hant:
                    out = "繁體譯文內容"
                else:
                    out = "中文译文内容"

        self._send_json(
            200,
            {"choices": [{"message": {"content": out}, "finish_reason": "stop"}]},
        )


class TestManifest(unittest.TestCase):
    def test_plugin_toml_schema(self) -> None:
        toml_path = PLUGIN_DIR / "plugin.toml"
        data = tomllib.loads(toml_path.read_text(encoding="utf-8"))
        self.assertEqual(data["schema_version"], 1)
        self.assertEqual(data["id"], "bi-translate")
        self.assertEqual(data["runtime"], "exec")
        self.assertEqual(data["mode"], "worker")
        self.assertEqual(data["idle_ttl_ms"], 120000)
        self.assertTrue(1 <= data["timeout_ms"] <= 30000)
        self.assertFalse(data.get("tier2_capable", False))
        self.assertEqual(data["entry"], {"launcher": "python", "script": "main.py"})

        opt_keys = {o["key"] for o in data["options"]}
        expected_keys = {
            "api_key",
            "base_url",
            "model",
            "source_language",
            "target_language",
            "first_language",
            "second_language",
            "dictionary_mode",
            "stream",
            "insert_style",
            "context",
            "glossary",
            "style",
            "custom_prompt",
            "temperature",
            "top_p",
            "max_tokens",
            "extra_json",
            "http_timeout_sec",
        }
        self.assertEqual(opt_keys, expected_keys)
        self.assertNotIn("api_mode", opt_keys)
        self.assertNotIn("glossary_ids", opt_keys)

        opt_map = {o["key"]: o for o in data["options"]}
        self.assertEqual(opt_map["dictionary_mode"]["kind"], "boolean")
        self.assertTrue(opt_map["dictionary_mode"]["default"])
        self.assertEqual(opt_map["stream"]["kind"], "boolean")
        self.assertFalse(opt_map["stream"]["default"])
        self.assertEqual(opt_map["base_url"]["default"], "https://api.openai.com/v1")
        self.assertEqual(opt_map["model"]["default"], "gpt-4o-mini")

        for opt in data["options"]:
            self.assertRegex(opt["key"], r"^[a-z0-9_-]+$")
            self.assertIn(opt["kind"], {"string", "number", "boolean", "secret"})
            if opt["kind"] == "secret":
                self.assertNotIn("default", opt)

        transforms = {t["id"] for t in data["contributes"]["transforms"]}
        inspectors = {i["id"] for i in data["contributes"]["inspectors"]}
        self.assertEqual(transforms, {"interleave-translate"})
        self.assertEqual(inspectors, {"preview-bi-diff", "dict-lookup", "explain-english"})
        for entry in (*data["contributes"]["transforms"], *data["contributes"]["inspectors"]):
            self.assertIn("md", entry["languages"])


class TestHelpers(unittest.TestCase):
    def test_languages_and_chinese_marker_disjointness(self) -> None:
        self.assertTrue(bt._TRADITIONAL_MARKERS.isdisjoint(bt._SIMPLIFIED_MARKERS))
        for code in (
            "zh-Hans", "zh-Hant", "yue", "wyw", "en", "ja", "ko", "fr", "de",
            "es", "pt", "it", "ru", "uk", "ar", "th", "vi", "he", "hi", "bo", "kk", "mn", "ug",
        ):
            self.assertIn(code, bt.LANGUAGES)
        self.assertEqual(bt.canonical_language_code("zh-CN"), "zh-Hans")
        self.assertEqual(bt.canonical_language_code("zh-TW"), "zh-Hant")
        self.assertEqual(bt.canonical_language_code("jp"), "ja")
        self.assertEqual(bt.canonical_language_code("kr"), "ko")

    def test_resolve_target_bidirectional_pairs(self) -> None:
        self.assertEqual(bt.resolve_target("fr", "Hello"), "fr")
        self.assertEqual(bt.resolve_target("auto", "你好世界"), "en")
        self.assertEqual(bt.resolve_target("auto", "Hello world"), "zh-Hans")
        self.assertEqual(bt.resolve_target("auto", "中英abc"), "zh-Hans")
        self.assertEqual(bt.resolve_target("auto", "中文ab"), "en")
        self.assertEqual(bt.resolve_target("auto", "你好世界", "zh-Hans", "ja"), "ja")
        self.assertEqual(bt.resolve_target("auto", "こんにちは", "zh-Hans", "ja"), "zh-Hans")
        self.assertEqual(bt.resolve_target("auto", "繁體中文測試", "zh-Hant", "en"), "en")
        self.assertEqual(bt.resolve_target("auto", "简体中文测试", "zh-Hans", "zh-Hant"), "zh-Hant")
        self.assertEqual(bt.resolve_target("auto", "繁體軟體測試", "zh-Hans", "zh-Hant"), "zh-Hans")

    def test_resolve_endpoint_openai_compatible(self) -> None:
        self.assertEqual(
            bt.resolve_endpoint("http://127.0.0.1:11434"),
            "http://127.0.0.1:11434/v1/chat/completions",
        )
        self.assertEqual(
            bt.resolve_endpoint("https://api.openai.com/v1"),
            "https://api.openai.com/v1/chat/completions",
        )
        self.assertEqual(
            bt.resolve_endpoint("https://dashscope.aliyuncs.com/compatible-mode/v1/"),
            "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions",
        )
        self.assertEqual(
            bt.resolve_endpoint("https://ark.cn-beijing.volces.com/api/v3"),
            "https://ark.cn-beijing.volces.com/api/v3/chat/completions",
        )
        self.assertEqual(
            bt.resolve_endpoint("http://100.64.0.12:8080/v1/chat/completions"),
            "http://100.64.0.12:8080/v1/chat/completions",
        )
        with self.assertRaises(bt.PluginError):
            bt.resolve_endpoint("ftp://example.com/v1")
        with self.assertRaises(bt.PluginError):
            bt.resolve_endpoint("https://user:pass@example.com/v1")

    def test_is_word_or_phrase_classifier(self) -> None:
        for positive in ("serendipity", "break a leg", "幂等", "端到端加密", "zero knowledge proof"):
            with self.subTest(positive=positive):
                self.assertTrue(bt.is_word_or_phrase(positive))
        for negative in (
            "",
            "Hello world.",
            "This is a complete sentence with more than four words",
            "let x = 1",
            "foo()",
            "# Heading",
            "- list item",
            "first line\nsecond line",
            "hello, world",
            "https://example.com",
            "```python",
        ):
            with self.subTest(negative=negative):
                self.assertFalse(bt.is_word_or_phrase(negative))

    def test_glossary_parser_and_messages(self) -> None:
        raw = """
        # comment line
        glossary -> 术语表
        LLM→大模型
        KV=键值
        tab\t制表
        invalid line without delimiter
        """
        parsed = bt.parse_glossary(raw)
        self.assertIn("glossary -> 术语表", parsed)
        self.assertIn("LLM -> 大模型", parsed)
        self.assertIn("KV -> 键值", parsed)
        self.assertIn("tab -> 制表", parsed)
        self.assertNotIn("comment", parsed)

        msgs = bt.build_translate_messages(
            "Hello",
            "zh-Hans",
            context="API doc",
            glossary="Hello=你好",
            style="书面语",
            is_batch=True,
        )
        self.assertEqual(msgs[0]["role"], "system")
        self.assertIn("<SEP>", msgs[0]["content"])
        self.assertIn("Glossary", msgs[1]["content"])
        self.assertIn("Context:", msgs[1]["content"])
        self.assertIn("Style requirement: 书面语", msgs[1]["content"])

        custom = bt.build_translate_messages(
            "Hello",
            "zh-Hans",
            custom_prompt="[{source_lang}->{target_lang}] {source_text}",
        )
        self.assertEqual(custom[1]["content"], "[自动检测->简体中文] Hello")

    def test_scrub_secret_and_think_tag_cleanup(self) -> None:
        secret = "sk-abc/123+xyz=\"q\""
        msg = f"err raw={secret} url=sk-abc%2F123%2Bxyz%3D%22q%22 json=sk-abc/123+xyz=\\\"q\\\""
        scrubbed = bt.scrub_secret(msg, secret)
        self.assertNotIn("sk-abc", scrubbed)
        self.assertIn("[REDACTED]", scrubbed)
        self.assertEqual(bt.clean_model_output("<think>reasoning</think>\n  你好世界  "), "你好世界")

    def test_public_https_requires_api_key(self) -> None:
        with self.assertRaises(bt.PluginError):
            bt.call_translate_text(
                "Hello",
                "zh-Hans",
                {"base_url": "https://api.openai.com/v1", "api_key": ""},
            )


class TestMockServerIntegration(unittest.TestCase):
    server: http.server.ThreadingHTTPServer
    base_url: str

    @classmethod
    def setUpClass(cls) -> None:
        cls.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _MockOpenAIHandler)
        port = cls.server.server_address[1]
        cls.base_url = f"http://127.0.0.1:{port}/v1"
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()

    @classmethod
    def tearDownClass(cls) -> None:
        cls.server.shutdown()
        cls.server.server_close()

    def setUp(self) -> None:
        _MockOpenAIHandler.requests_log.clear()
        _MockOpenAIHandler.redirect_to = ""
        _MockOpenAIHandler.filter_reason = ""
        _MockOpenAIHandler.error_status = 0
        _MockOpenAIHandler.error_body = ""
        _MockOpenAIHandler.bad_sep_once = False
        _MockOpenAIHandler.sse_mode = False
        _MockOpenAIHandler.sse_fallback_json = False
        _MockOpenAIHandler.raw_content_override = ""

    def test_authless_local_and_batch_sep_markdown(self) -> None:
        doc = """---
title: Demo
---

# Heading One

First English paragraph.

Second English paragraph.

```python
print("do not translate")
```

$$
E = mc^2
$$

<!-- html comment -->

---

| col1 | col2 |
| --- | --- |

![img](https://example.com/a.png)

https://example.com/bare

- List item text
"""
        resp = bt.handle_request(
            {
                "slot": "transform",
                "action": "interleave-translate",
                "content": doc,
                "args": {"base_url": self.base_url, "api_key": "", "insert_style": "blockquote"},
            }
        )
        self.assertEqual(resp["kind"], "replace_content")
        out = resp["content"]
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 1)
        self.assertNotIn("authorization", _MockOpenAIHandler.requests_log[0]["headers"])
        self.assertIn('print("do not translate")', out)
        self.assertIn("E = mc^2", out)
        self.assertIn("<!-- html comment -->", out)
        self.assertIn("title: Demo", out)
        self.assertIn("![img](https://example.com/a.png)", out)
        self.assertIn("> 中文译文第1段", out)
        self.assertIn("> 中文译文第2段", out)
        self.assertIn("> 中文译文第3段", out)
        self.assertIn("  > 中文译文第4段", out)

        _MockOpenAIHandler.requests_log.clear()
        resp2 = bt.handle_request(
            {
                "slot": "transform",
                "action": "interleave-translate",
                "content": out,
                "args": {"base_url": self.base_url, "api_key": "", "insert_style": "blockquote"},
            }
        )
        self.assertEqual(resp2["content"], out)
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 0)

    def test_dictionary_mode_on_off_and_idempotency(self) -> None:
        # English single word in blockquote style
        out_bq = bt.interleave_translate_markdown(
            "serendipity\n",
            {"base_url": self.base_url, "dictionary_mode": True, "insert_style": "blockquote"},
        )
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 1)
        self.assertIn("> **serendipity**", out_bq)
        self.assertIn("> - **n.**", out_bq)

        _MockOpenAIHandler.requests_log.clear()
        out_bq_2 = bt.interleave_translate_markdown(
            out_bq,
            {"base_url": self.base_url, "dictionary_mode": True, "insert_style": "blockquote"},
        )
        self.assertEqual(out_bq_2, out_bq)
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 0)

        # Chinese term in paragraph style (bullets normalized to '• ' so block stays cohesive)
        _MockOpenAIHandler.requests_log.clear()
        out_p = bt.interleave_translate_markdown(
            "幂等",
            {"base_url": self.base_url, "dictionary_mode": True, "insert_style": "paragraph"},
        )
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 1)
        self.assertIn("**幂等**", out_p)
        self.assertIn("• **adj.**", out_p)
        self.assertNotIn("\n- **adj.**", out_p)

        _MockOpenAIHandler.requests_log.clear()
        out_p_2 = bt.interleave_translate_markdown(
            out_p,
            {"base_url": self.base_url, "dictionary_mode": True, "insert_style": "paragraph"},
        )
        self.assertEqual(out_p_2, out_p)
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 0)

        # dictionary_mode=False uses plain translation instead of dictionary lookup
        _MockOpenAIHandler.requests_log.clear()
        plain = bt.interleave_translate_markdown(
            "serendipity",
            {"base_url": self.base_url, "dictionary_mode": False, "insert_style": "paragraph"},
        )
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 1)
        self.assertIn("中文译文内容", plain)
        self.assertNotIn("`/ˌserənˈdɪpəti/`", plain)

    def test_sse_streaming_and_json_fallback(self) -> None:
        _MockOpenAIHandler.sse_mode = True
        out = bt.interleave_translate_markdown(
            "Streaming test sentence.",
            {"base_url": self.base_url, "stream": True, "insert_style": "blockquote"},
        )
        self.assertTrue(_MockOpenAIHandler.requests_log[0]["payload"]["stream"])
        self.assertIn("> 中文流式译文", out)
        self.assertNotIn("<think>", out)
        self.assertNotIn("internal thought", out)

        _MockOpenAIHandler.requests_log.clear()
        _MockOpenAIHandler.sse_fallback_json = True
        out_json = bt.interleave_translate_markdown(
            "Fallback JSON sentence.",
            {"base_url": self.base_url, "stream": True, "insert_style": "blockquote"},
        )
        self.assertIn("> 中文译文内容", out_json)

    def test_sep_mismatch_falls_back_to_per_paragraph(self) -> None:
        _MockOpenAIHandler.bad_sep_once = True
        doc = "First English sentence.\n\nSecond English sentence.\n"
        out = bt.interleave_translate_markdown(
            doc,
            {"base_url": self.base_url, "insert_style": "paragraph"},
        )
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 3)
        self.assertEqual(out.count("中文译文内容"), 2)

    def test_bidirectional_and_custom_language_pair(self) -> None:
        doc = "Hello world.\n\n你好世界。\n"
        out = bt.interleave_translate_markdown(
            doc,
            {"base_url": self.base_url, "insert_style": "blockquote"},
        )
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 2)
        self.assertIn("> 中文译文内容", out)
        self.assertIn("> EN translation", out)

        _MockOpenAIHandler.requests_log.clear()
        out_ja = bt.interleave_translate_markdown(
            "你好世界。\n\nこんにちは。\n",
            {
                "base_url": self.base_url,
                "first_language": "zh-Hans",
                "second_language": "ja",
                "insert_style": "blockquote",
            },
        )
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 2)
        self.assertIn("> 日本語訳です", out_ja)
        self.assertIn("> 中文译文内容", out_ja)

    def test_optional_params_and_omission(self) -> None:
        bt.interleave_translate_markdown(
            "Hello team.",
            {
                "base_url": self.base_url,
                "api_key": "sk-test-secret",
                "temperature": "0.2",
                "top_p": "0.9",
                "max_tokens": "512",
                "extra_json": '{"seed": 7}',
            },
        )
        req = _MockOpenAIHandler.requests_log[0]
        self.assertEqual(req["path"], "/v1/chat/completions")
        self.assertEqual(req["headers"]["authorization"], "Bearer sk-test-secret")
        payload = req["payload"]
        self.assertEqual(payload["temperature"], 0.2)
        self.assertEqual(payload["top_p"], 0.9)
        self.assertEqual(payload["max_tokens"], 512)
        self.assertEqual(payload["seed"], 7)

        _MockOpenAIHandler.requests_log.clear()
        bt.interleave_translate_markdown(
            "Hello again.",
            {"base_url": self.base_url, "temperature": "", "top_p": "", "max_tokens": "", "extra_json": ""},
        )
        payload2 = _MockOpenAIHandler.requests_log[0]["payload"]
        for key in ("temperature", "top_p", "max_tokens", "stream"):
            self.assertNotIn(key, payload2)

    def test_inspectors_diff_dict_lookup_and_explain_english(self) -> None:
        diff_resp = bt.handle_request(
            {
                "slot": "inspector",
                "action": "preview-bi-diff",
                "content": "Hello world.",
                "args": {"base_url": self.base_url},
            }
        )
        self.assertEqual(diff_resp["kind"], "view")
        self.assertEqual(diff_resp["title"], "Bilingual Translation Preview")
        self.assertEqual(diff_resp["view"]["kind"], "diff")
        self.assertEqual(diff_resp["view"]["before"], "Hello world.")
        self.assertIn("中文译文内容", diff_resp["view"]["after"])

        # _selection takes priority over content for dict-lookup
        dict_resp = bt.handle_request(
            {
                "slot": "inspector",
                "action": "dict-lookup",
                "content": "Long paragraph ignored when selection exists.",
                "args": {"base_url": self.base_url, "_selection": "serendipity"},
            }
        )
        self.assertEqual(dict_resp["kind"], "view")
        self.assertEqual(dict_resp["title"], "Dictionary · serendipity")
        self.assertEqual(dict_resp["view"]["kind"], "markdown")
        self.assertIn("serendipity", dict_resp["view"]["markdown"])
        self.assertEqual(_MockOpenAIHandler.requests_log[-1]["payload"]["max_tokens"], 1024)

        # Long dict-lookup inputs truncate cleanly with an ellipsis past 24 chars
        long_dict_resp = bt.handle_request(
            {
                "slot": "inspector",
                "action": "dict-lookup",
                "content": "supercalifragilisticexpialidocious phrase",
                "args": {"base_url": self.base_url},
            }
        )
        self.assertEqual(long_dict_resp["title"], "Dictionary · supercalifragilisticexpi...")

        lesson_resp = bt.handle_request(
            {
                "slot": "inspector",
                "action": "explain-english",
                "content": "Break a leg!",
                "args": {"base_url": self.base_url},
            }
        )
        self.assertEqual(lesson_resp["kind"], "view")
        self.assertEqual(lesson_resp["title"], "语法与表达精讲")
        self.assertEqual(lesson_resp["view"]["kind"], "markdown")
        for sec in bt.LESSON_SECTIONS:
            self.assertIn(f"## {sec}", lesson_resp["view"]["markdown"])
        self.assertEqual(_MockOpenAIHandler.requests_log[-1]["payload"]["max_tokens"], 2048)

        # Empty input fails fast with zero HTTP calls
        _MockOpenAIHandler.requests_log.clear()
        with self.assertRaises(bt.PluginError):
            bt.handle_request({"slot": "inspector", "action": "dict-lookup", "content": "   ", "args": {"base_url": self.base_url}})
        with self.assertRaises(bt.PluginError):
            bt.call_explain_english("   \n\t ", {"base_url": self.base_url})
        self.assertEqual(len(_MockOpenAIHandler.requests_log), 0)

    def test_redirect_filter_and_error_scrubbing(self) -> None:
        _MockOpenAIHandler.redirect_to = "http://evil.example/leak"
        with self.assertRaises(bt.PluginError) as ctx:
            bt.call_translate_text("Hello.", "zh-Hans", {"base_url": self.base_url, "api_key": "sk-secret-999"})
        self.assertIn("redirect", str(ctx.exception).lower())

        _MockOpenAIHandler.redirect_to = ""
        for reason in ("sensitive", "content_filter"):
            with self.subTest(reason=reason):
                _MockOpenAIHandler.filter_reason = reason
                with self.assertRaises(bt.PluginError) as ctx2:
                    bt.call_translate_text("Hello.", "zh-Hans", {"base_url": self.base_url})
                self.assertIn(reason, str(ctx2.exception).lower())

        _MockOpenAIHandler.filter_reason = ""
        _MockOpenAIHandler.error_status = 401
        _MockOpenAIHandler.error_body = "Bad key sk-secret-999"
        with self.assertRaises(bt.PluginError) as ctx3:
            bt.call_translate_text("Hello.", "zh-Hans", {"base_url": self.base_url, "api_key": "sk-secret-999"})
        self.assertNotIn("sk-secret-999", str(ctx3.exception))
        self.assertIn("[REDACTED]", str(ctx3.exception))

    def test_ssrf_and_cleartext_wan_guards(self) -> None:
        blocked = [
            "http://169.254.169.254/v1",
            "http://[::ffff:169.254.169.254]/v1",
            "http://[fe80::1]/v1",
            "http://[fd00:ec2::254]/v1",
            "http://0.0.0.0:8000/v1",
            "http://api.openai.com/v1",
        ]
        for url in blocked:
            with self.subTest(url=url):
                with self.assertRaises(bt.PluginError):
                    bt.validate_base_url(url)

        allowed = [
            "https://api.openai.com/v1",
            "http://localhost:11434/v1",
            "http://192.168.31.10:8000/v1",
            "http://100.64.1.2:8000/v1",
        ]
        for url in allowed:
            with self.subTest(url=url):
                parsed = bt.validate_base_url(url)
                self.assertIn(parsed.scheme, ("http", "https"))

    def test_paragraph_idempotency_multilingual_and_table(self) -> None:
        md = (
            "Hello world from notes.\n\n"
            "col1 | col2\n"
            "--- | ---\n"
            "val1 | val2\n"
        )
        opts = {
            "base_url": self.base_url,
            "target_language": "auto",
            "insert_style": "paragraph",
        }
        first = bt.interleave_translate_markdown(md, opts)
        calls_after_first = len(_MockOpenAIHandler.requests_log)
        self.assertGreaterEqual(calls_after_first, 1)
        self.assertIn("col1 | col2\n--- | ---\nval1 | val2", first)
        self.assertIn("中文译文内容", first)

        second = bt.interleave_translate_markdown(first, opts)
        self.assertEqual(second, first)
        self.assertEqual(len(_MockOpenAIHandler.requests_log), calls_after_first)

        for sample in ("Привет мир", "안녕하세요 세계", "こんにちは", "བོད་སྐད"):
            self.assertTrue(bt._is_translatable_text(sample), sample)

    def test_worker_ndjson_subprocess(self) -> None:
        env = os.environ.copy()
        req1 = json.dumps(
            {
                "slot": "transform",
                "action": "interleave-translate",
                "content": "```bash\necho hi\n```\n",
                "block_id": "b1",
                "lang": "markdown",
                "args": {"base_url": self.base_url},
            }
        )
        req2 = json.dumps(
            {
                "slot": "transform",
                "action": "interleave-translate",
                "content": "Hello worker.",
                "block_id": "b2",
                "lang": "markdown",
                "args": {"base_url": self.base_url},
            }
        )
        proc = subprocess.run(
            [sys.executable, str(PLUGIN_DIR / "main.py")],
            input=f"{req1}\n{req2}\n",
            text=True,
            capture_output=True,
            env=env,
            timeout=10,
            check=True,
        )
        lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
        self.assertEqual(len(lines), 2)
        r1 = json.loads(lines[0])
        r2 = json.loads(lines[1])
        self.assertEqual(r1, {"kind": "replace_content", "content": "```bash\necho hi\n```\n"})
        self.assertEqual(r2["kind"], "replace_content")
        self.assertIn("中文译文内容", r2["content"])


if __name__ == "__main__":
    unittest.main()
