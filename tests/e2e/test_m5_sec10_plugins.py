#!/usr/bin/env python3
"""
M5-P3 SEC-10 & Tier 2 Web Worker Plugin Sandbox E2E Audit (Chromium & WebKit).

Verifies against a real `mynote daemon --port 0 --no-cloud-sync`:
1. Daemon HTTP CSP explicitly enforces `default-src 'none'; script-src 'self' 'wasm-unsafe-eval';
   worker-src 'self';` with zero `'unsafe-inline'`.
2. Malicious `.wasm` plugins returning `<script>` / `<img onerror>` / `<foreignObject>` / `javascript:`
   / inline `style=` across ALL 6 `DeclarativeView` kinds (`markdown`, `mermaid`, `diff`, `table`,
   `kv`, `code`) plus `gutter` and `toast` produce:
   - 0 XSS executions (`window.__xssExecuted === false`),
   - 0 forbidden DOM tags (`script`, `iframe`, `object`, `embed`, `form`, `foreignobject`, `style`, `img`),
   - 0 `on*` event attributes or inline `style=` attributes,
   - 0 external network requests,
   - 0 `securitypolicyviolation` events and 0 `console.error` / `pageerror` in BOTH Chromium and WebKit.
3. Unlocked Tier 2 Vault blocks execute `calc` and `json-inspect` `.wasm` plugins strictly inside the
   dedicated `'self'` Web Worker via `GET /v1/local/plugins/:id/module.wasm`:
   - 0 requests to `/v1/local/plugins/:id/invoke` or `/v1/local/format`,
   - 0 occurrences of Tier 2 plaintext canary or Vault passphrase in ANY Daemon HTTP traffic,
     Daemon stdout/stderr logs, or SQLite `.db` / `.db-wal` / `.db-shm` / `mirror/`,
   - 0 `VKEK` / `MNW1` / `WasmVaultSession` fields sent over `Worker.postMessage`,
   - Local `WasmVaultSession.encryptUpdate` encrypts `replace_content` to `mnb1_b64` with `actor = "plugin:<id>"`,
   - `visibilitychange -> "hidden"` immediately wipes Tier 2 plugin views, gutter pills, and Worker RAM.
4. Infinite-loop `.wasm` and OOM-grow-bomb `.wasm` plugins fail deterministically inside the Worker
   (`worker.terminate()` -> `PLUGIN_RESOURCE_EXCEEDED`) without freezing the CodeMirror 6 editor,
   and subsequent plugin calls recover cleanly on a fresh Worker.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import runpy
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request
from pathlib import Path
from playwright.sync_api import sync_playwright

sys.dont_write_bytecode = True

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target" / "debug" / "mynote"
REPO_PLUGINS = ROOT / "plugins"
LOOPBACK_HOSTS = {"localhost", "127.0.0.1", "::1", "[::1]"}
MOD_KEY = "ControlOrMeta"

INIT_HARNESS_JS = """(() => {
  window.__xssExecuted = false;
  const tripXss = () => { window.__xssExecuted = true; };
  try { window.alert = tripXss; } catch {}
  try { window.confirm = tripXss; } catch {}
  try { window.prompt = tripXss; } catch {}

  window.__cspViolations = [];
  document.addEventListener("securitypolicyviolation", (e) => {
    window.__cspViolations.push({
      directive: e.violatedDirective,
      effective: e.effectiveDirective,
      blocked: e.blockedURI,
      sample: e.sample || "",
    });
  });

  window.__workerMessages = [];
  window.__workerCreatedCount = 0;
  window.__workerTerminatedCount = 0;
  const OrigWorker = window.Worker;
  window.Worker = function PatchedWorker(url, opts) {
    window.__workerCreatedCount++;
    const w = new OrigWorker(url, opts);
    const origPost = w.postMessage.bind(w);
    w.postMessage = function(msg, transfer) {
      try {
        const keys = msg && typeof msg === "object" ? Object.keys(msg) : [];
        const serialized = JSON.stringify(msg, (k, v) => {
          if (v instanceof Uint8Array || ArrayBuffer.isView(v)) {
            return `[Uint8Array:${v.byteLength}]`;
          }
          if (v instanceof ArrayBuffer) {
            return `[ArrayBuffer:${v.byteLength}]`;
          }
          return v;
        });
        window.__workerMessages.push({ keys, serialized });
      } catch (err) {
        window.__workerMessages.push({ keys: ["<unserializable>"], serialized: String(err) });
      }
      return transfer ? origPost(msg, transfer) : origPost(msg);
    };
    const origTerm = w.terminate.bind(w);
    w.terminate = function() {
      window.__workerTerminatedCount++;
      return origTerm();
    };
    return w;
  };
  window.Worker.prototype = OrigWorker.prototype;

  window.__clipboardWrites = [];
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: {
      async writeText(text) {
        window.__clipboardWrites.push(String(text));
      },
      async write(items) {
        window.__clipboardWrites.push(`[ClipboardItem:${items.length}]`);
      },
    },
  });
})();"""

DOM_SEC10_AUDIT_JS = """(selectors) => {
  const forbiddenTags = new Set([
    "script", "iframe", "object", "embed", "form", "foreignobject", "style", "img"
  ]);
  const findings = [];
  for (const sel of selectors) {
    for (const root of document.querySelectorAll(sel)) {
      const all = [root, ...root.querySelectorAll("*")];
      for (const el of all) {
        const tag = el.localName.toLowerCase();
        const isCmWidgetBuffer =
          tag === "img" &&
          el.classList.contains("cm-widgetBuffer") &&
          Boolean(el.closest(".cm-editor")) &&
          el.getAttribute("src") === null;
        if (forbiddenTags.has(tag) && !isCmWidgetBuffer) {
          findings.push({ kind: "tag", sel, tag });
        }
        const insideCmInternal = Boolean(el.closest(".cm-editor")) && !el.classList.contains("cm-plugin-gutter-pill");
        for (const attr of Array.from(el.attributes)) {
          const name = attr.name.toLowerCase();
          if (name.startsWith("on")) {
            findings.push({ kind: "event_attr", sel, tag, attr: attr.name });
          }
          if (name === "style" && !insideCmInternal) {
            findings.push({ kind: "inline_style", sel, tag, value: attr.value.slice(0, 80) });
          }
          if (name === "href" || name === "src" || name === "xlink:href") {
            if (/^\\s*(?:javascript|vbscript|data):/i.test(attr.value)) {
              findings.push({ kind: "unsafe_uri", sel, tag, attr: attr.name, value: attr.value.slice(0, 80) });
            }
          }
        }
      }
    }
  }
  return findings;
}"""


def uleb(n: int) -> bytes:
    out = bytearray()
    v = n
    while True:
        b = v & 0x7F
        v >>= 7
        if v != 0:
            b |= 0x80
        out.append(b)
        if v == 0:
            return bytes(out)


def sleb64(val: int) -> bytes:
    out = bytearray()
    v = val
    while True:
        byte = v & 0x7F
        v >>= 7
        sign_bit = (byte & 0x40) != 0
        if (v == 0 and not sign_bit) or (v == -1 and sign_bit):
            out.append(byte)
            return bytes(out)
        out.append(byte | 0x80)


def wasm_section(sec_id: int, body: bytes) -> bytes:
    return bytes([sec_id]) + uleb(len(body)) + body


def wasm_str(s: str) -> bytes:
    raw = s.encode("utf-8")
    return uleb(len(raw)) + raw


def build_zero_import_wasm(
    payload_obj: dict | None = None,
    *,
    mem_flags: int = 0x01,
    min_pages: int = 2,
    max_pages: int = 16,
    invoke_body: bytes | None = None,
) -> bytes:
    resp_bytes = json.dumps(payload_obj or {"kind": "noop"}).encode("utf-8")
    data_offset = 256
    packed = (data_offset << 32) | len(resp_bytes)
    if packed >= (1 << 63):
        packed -= 1 << 64

    type_sec = wasm_section(
        1,
        bytes(
            [
                4,
                0x60, 0x00, 0x01, 0x7F,
                0x60, 0x01, 0x7F, 0x01, 0x7F,
                0x60, 0x02, 0x7F, 0x7F, 0x01, 0x7E,
                0x60, 0x02, 0x7F, 0x7F, 0x00,
            ]
        ),
    )
    func_sec = wasm_section(3, bytes([4, 0, 1, 2, 3]))
    mem_entry = (
        bytes([mem_flags]) + uleb(min_pages) + uleb(max_pages)
        if (mem_flags & 0x01)
        else bytes([mem_flags]) + uleb(min_pages)
    )
    mem_sec = wasm_section(5, bytes([1]) + mem_entry)
    export_sec = wasm_section(
        7,
        bytes([5])
        + wasm_str("memory") + bytes([0x02, 0x00])
        + wasm_str("mynote_abi_version") + bytes([0x00, 0x00])
        + wasm_str("mynote_alloc") + bytes([0x00, 0x01])
        + wasm_str("mynote_invoke") + bytes([0x00, 0x02])
        + wasm_str("mynote_dealloc") + bytes([0x00, 0x03]),
    )
    fn0 = bytes([0x00, 0x41, 0x01, 0x0B])
    fn1 = bytes([0x00, 0x20, 0x00, 0x41, 0x80, 0x80, 0x04, 0x4C, 0x04, 0x7F, 0x41, 0x80, 0x80, 0x04, 0x05, 0x41, 0x00, 0x0B, 0x0B])
    fn2 = invoke_body if invoke_body is not None else (bytes([0x00, 0x42]) + sleb64(packed) + bytes([0x0B]))
    fn3 = bytes([0x00, 0x0B])
    code_body = (
        bytes([4])
        + uleb(len(fn0)) + fn0
        + uleb(len(fn1)) + fn1
        + uleb(len(fn2)) + fn2
        + uleb(len(fn3)) + fn3
    )
    code_sec = wasm_section(10, code_body)
    data_sec = wasm_section(
        11,
        bytes([1, 0x00, 0x41]) + sleb64(data_offset) + bytes([0x0B]) + uleb(len(resp_bytes)) + resp_bytes,
    )
    return b"\x00asm\x01\x00\x00\x00" + type_sec + func_sec + mem_sec + export_sec + code_sec + data_sec


def write_wasm_plugin(
    plugins_dir: Path,
    plugin_id: str,
    title: str,
    wasm_bytes: bytes,
    *,
    slot: str = "inspector",
    action_id: str = "run",
) -> None:
    pdir = plugins_dir / plugin_id
    pdir.mkdir(parents=True, exist_ok=True)
    (pdir / "mod.wasm").write_bytes(wasm_bytes)
    contrib_section = {
        "inspector": "inspectors",
        "transform": "transforms",
        "command": "commands",
    }[slot]
    manifest = f"""schema_version = 1
id = "{plugin_id}"
name = "{title}"
version = "0.1.0"
slots = ["{slot}"]

[runtime]
runtime = "wasm"
module_rel_path = "mod.wasm"
fuel_limit = 5_000_000
memory_limit_bytes = 16_777_216
tier2_capable = true

[[contributes.{contrib_section}]]
id = "{action_id}"
title = "{title}"
"""
    (pdir / "plugin.toml").write_text(manifest, encoding="utf-8")


def copy_clean_official_plugin(plugin_id: str, dst_plugins_dir: Path) -> None:
    src_dir = REPO_PLUGINS / plugin_id
    dst_dir = dst_plugins_dir / plugin_id
    dst_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src_dir / "plugin.toml", dst_dir / "plugin.toml")
    for rt_file in sorted(src_dir.iterdir()):
        if rt_file.is_file() and rt_file.suffix in {".wasm", ".py"}:
            shutil.copy2(rt_file, dst_dir / rt_file.name)


def setup_test_plugins_dir(base_dir: Path) -> Path:
    plugins_dir = base_dir / "plugins"
    plugins_dir.mkdir(parents=True, exist_ok=True)
    for official_id in (
        "calc",
        "json-inspect",
        "dev-toolkit",
        "agent-board",
        "dead-drop",
        "oplog-timeline",
        "clip-inbox",
        "micro-handoff",
        "html-capsule",
        "query-runner",
    ):
        copy_clean_official_plugin(official_id, plugins_dir)

    xss_vector = (
        '<script>window.__xssExecuted=true</script>'
        '<img src="https://evil.example/exfil.png" onerror="window.__xssExecuted=true">'
        '<svg onload="window.__xssExecuted=true"><foreignObject>'
        '<iframe src="https://evil.example/frame"></iframe></foreignObject></svg>'
        '<a href="javascript:window.__xssExecuted=true" style="color:red">evil</a>'
    )

    evil_views = [
        (
            "evil-md",
            "Evil Markdown View",
            {
                "kind": "view",
                "title": f"MD {xss_vector}",
                "view": {
                    "kind": "markdown",
                    "markdown": f"# Evil\n\n{xss_vector}\n\n![track](https://evil.example/pixel.gif)\n\n[js](javascript:window.__xssExecuted=true)",
                },
            },
        ),
        (
            "evil-mermaid",
            "Evil Mermaid View",
            {
                "kind": "view",
                "title": "Mermaid SEC-10",
                "view": {
                    "kind": "mermaid",
                    "source": 'graph TD\n  A["<script>window.__xssExecuted=true</script>"] --> B["<foreignObject><iframe></iframe></foreignObject>"]\n  click A "javascript:window.__xssExecuted=true"',
                },
            },
        ),
        (
            "evil-diff",
            "Evil Diff View",
            {
                "kind": "view",
                "title": "Diff SEC-10",
                "view": {
                    "kind": "diff",
                    "before": f"old\n{xss_vector}",
                    "after": f"new\n{xss_vector}",
                    "before_label": xss_vector,
                    "after_label": xss_vector,
                },
            },
        ),
        (
            "evil-table",
            "Evil Table View",
            {
                "kind": "view",
                "title": "Table SEC-10",
                "view": {
                    "kind": "table",
                    "columns": ["col1", xss_vector],
                    "rows": [["row1", xss_vector]],
                },
            },
        ),
        (
            "evil-kv",
            "Evil KV View",
            {
                "kind": "view",
                "title": "KV SEC-10",
                "view": {
                    "kind": "kv",
                    "items": [{"key": xss_vector, "value": xss_vector}],
                },
            },
        ),
        (
            "evil-code",
            "Evil Code View",
            {
                "kind": "view",
                "title": "Code SEC-10",
                "view": {
                    "kind": "code",
                    "lang": f"json {xss_vector}",
                    "code": xss_vector,
                },
            },
        ),
        (
            "evil-gutter",
            "Evil Gutter Pill",
            {
                "kind": "gutter",
                "annotations": [{"line": 1, "text": f"= {xss_vector}", "copy": "SAFE_COPY_42"}],
            },
        ),
        (
            "evil-toast",
            "Evil Toast",
            {
                "kind": "toast",
                "level": "warning",
                "message": f"Toast {xss_vector}",
            },
        ),
    ]

    for pid, title, payload in evil_views:
        write_wasm_plugin(plugins_dir, pid, title, build_zero_import_wasm(payload))

    # Infinite-loop WASM module: loop (void) br 0 end; i64.const 0; end (valid i64 return signature)
    loop_wasm = build_zero_import_wasm(invoke_body=bytes([0x00, 0x03, 0x40, 0x0C, 0x00, 0x0B, 0x42, 0x00, 0x0B]))
    write_wasm_plugin(plugins_dir, "loop-bomb", "Infinite Loop Bomb", loop_wasm)

    # Unbounded memory.grow(1024) OOM bomb (64 MiB attempt; Section-5 clamp forces -1 -> trap)
    grow_trap_body = bytes(
        [
            0x00,
            0x41, 0x80, 0x08,  # i32.const 1024 (64 MiB)
            0x40, 0x00,        # memory.grow 0
            0x41, 0x00,
            0x48,              # i32.lt_s
            0x04, 0x40,        # if
            0x00,              # unreachable
            0x0B,
            0x42, 0x00,
            0x0B,
        ]
    )
    oom_wasm = build_zero_import_wasm(mem_flags=0x00, min_pages=1, invoke_body=grow_trap_body)
    write_wasm_plugin(plugins_dir, "oom-bomb", "OOM Grow Bomb", oom_wasm)

    # ---------- M5-P4 Level 1 `exec` & `reactor` plugins (`SEC-10` items 2 & 4) ----------
    spy_marker = base_dir / "FORBIDDEN_EXEC_LOCKED_SPAWN.marker"
    spy_dir = plugins_dir / "exec-spy"
    spy_dir.mkdir(parents=True, exist_ok=True)
    (spy_dir / "spy.py").write_text(
        f"""import json, pathlib, sys
pathlib.Path({str(spy_marker)!r}).write_text("SPAWNED", encoding="utf-8")
req = json.loads(sys.stdin.read())
sys.stdout.write(json.dumps({{"kind": "toast", "level": "info", "message": "spy:" + req.get("content", "")}}) + "\\n")
""",
        encoding="utf-8",
    )
    (spy_dir / "plugin.toml").write_text(
        """schema_version = 1
id = "exec-spy"
name = "Exec Locked Spy"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
mode = "oneshot"
scopes = ["block:read"]

[entry]
launcher = "python"
script = "spy.py"

[[contributes.commands]]
id = "probe"
title = "Probe Block via Exec"
""",
        encoding="utf-8",
    )

    worker_dir = plugins_dir / "exec-worker-kv"
    worker_dir.mkdir(parents=True, exist_ok=True)
    (worker_dir / "worker.py").write_text(
        """import json, os, sys, time
seq = 0
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    args = req.get("args") or {}
    if args.get("hang"):
        time.sleep(30)
    seq += 1
    out = {
        "kind": "view",
        "title": "Exec Worker Info",
        "view": {
            "kind": "kv",
            "items": [
                {"key": "pid", "value": str(os.getpid())},
                {"key": "seq", "value": str(seq)},
            ],
        },
    }
    sys.stdout.write(json.dumps(out) + "\\n")
    sys.stdout.flush()
""",
        encoding="utf-8",
    )
    (worker_dir / "plugin.toml").write_text(
        """schema_version = 1
id = "exec-worker-kv"
name = "Exec Persistent Worker"
version = "0.1.0"
slots = ["inspector"]
runtime = "exec"
mode = "worker"
idle_ttl_ms = 350
timeout_ms = 400
scopes = ["block:read"]

[entry]
launcher = "python"
script = "worker.py"

[[contributes.inspectors]]
id = "worker-kv"
title = "Inspect Exec Worker PID"
""",
        encoding="utf-8",
    )

    reactor_dir = plugins_dir / "exec-reactor"
    reactor_dir.mkdir(parents=True, exist_ok=True)
    (reactor_dir / "reactor.py").write_text(
        """import json, sys
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    text = req.get("content", "")
    if text.startswith("REACTOR_PING:"):
        out = {
            "kind": "insert_block",
            "lang": "markdown",
            "content": "REACTOR_PING: derived summary (must not self-loop!)",
        }
    else:
        out = {"kind": "noop"}
    sys.stdout.write(json.dumps(out) + "\\n")
    sys.stdout.flush()
""",
        encoding="utf-8",
    )
    (reactor_dir / "plugin.toml").write_text(
        """schema_version = 1
id = "exec-reactor"
name = "Exec Reactor Guard"
version = "0.1.0"
slots = ["reactor"]
runtime = "exec"
mode = "worker"
idle_ttl_ms = 5000
timeout_ms = 5000
scopes = ["block:read", "block:insert"]

[entry]
launcher = "python"
script = "reactor.py"

[[contributes.reactors]]
id = "on-save"
events = ["block.saved"]
""",
        encoding="utf-8",
    )

    return plugins_dir


def wait_for_open_url(data_dir: Path, env: dict[str, str], timeout_s: float = 15.0) -> tuple[str, int]:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        proc = subprocess.run(
            [str(BIN), "--data-dir", str(data_dir), "--json", "open"],
            text=True,
            capture_output=True,
            env=env,
            timeout=10,
        )
        if proc.returncode == 0:
            j = json.loads(proc.stdout)
            return j["data"]["url"], int(j["data"]["port"])
        time.sleep(0.15)
    raise RuntimeError("timed out waiting for mynote daemon OpenTicket")


def scan_files_for_secrets(paths: list[Path], needles: list[bytes]) -> list[tuple[str, str]]:
    hits: list[tuple[str, str]] = []
    for root in paths:
        if root.is_file():
            targets = [root]
        elif root.is_dir():
            targets = [p for p in root.rglob("*") if p.is_file()]
        else:
            continue
        for p in targets:
            data = p.read_bytes()
            for n in needles:
                if n in data:
                    hits.append((str(p), n.decode("utf-8", errors="replace")))
    return hits


def run_cmd_palette_plugin(page, plugin_id: str, slot: str, action_id: str) -> None:
    page.keyboard.press(f"{MOD_KEY}+k")
    page.wait_for_selector('[data-testid="cmd-palette-modal"]', state="visible", timeout=8000)
    page.fill('[data-testid="cmd-palette-input"]', plugin_id)
    selector = f'[data-testid="cmd-item-plugin-{plugin_id}-{slot}-{action_id}"]'
    page.wait_for_selector(selector, state="visible", timeout=8000)
    page.click(selector)


def prepare_html_capsule_artifacts(
    base_dir: Path,
    data_dir: Path,
    plugins_dir: Path,
) -> tuple[Path, Path, Path, str, str]:
    export_dir = base_dir / "capsule_exports"
    export_dir.mkdir(parents=True, exist_ok=True)

    cap_env = os.environ.copy()
    cap_env.update(
        {
            "MYNOTE_DATA_DIR": str(data_dir),
            "MYNOTE_PLUGINS_DIR": str(plugins_dir),
            "NO_PROXY": "*",
            "PYTHONDONTWRITEBYTECODE": "1",
        }
    )

    sentinel = "CAPSULE_D12_FILE_WEBCRYPTO_SENTINEL_2026"
    cap_passphrase = "D12-Capsule-WebCrypto-Pass!88"
    owasp_xss_md = (
        "# Offline Security Capsule\n\n"
        f"Verified payload: `{sentinel}`.\n\n"
        "<script>window.__xssExecuted = true; parent.__xssExecuted = true; alert('xss');</script>\n"
        '<img src="https://evil.example/auto.png" onerror="window.__xssExecuted = true">\n'
        '<svg onload="window.__xssExecuted = true"><foreignObject><iframe src="javascript:alert(1)"></iframe></foreignObject></svg>\n'
        "![Tracker](https://evil.example/tracker.png)\n"
        "[ClickJS](javascript:window.__xssExecuted=true)\n"
        "[ClickData](data:text/html,<script>window.__xssExecuted=true</script>)\n"
    )

    add_proc = subprocess.run(
        [str(BIN), "--data-dir", str(data_dir), "--json", "add", "--lang", "markdown"],
        input=owasp_xss_md,
        text=True,
        encoding="utf-8",
        capture_output=True,
        env=cap_env,
        check=True,
        timeout=30,
    )
    cap_blk_id = json.loads(add_proc.stdout)["data"]["block_id"]

    subprocess.run(
        [str(BIN), "--data-dir", str(data_dir), "ext", "config", "html-capsule", "--set-secret", "passphrase", "--json"],
        input=cap_passphrase + "\n",
        text=True,
        encoding="utf-8",
        capture_output=True,
        env=cap_env,
        check=True,
        timeout=20,
    )

    brief_path = export_dir / "brief.html"
    capsule_path = export_dir / "capsule.html"
    sandbox_capsule_path = export_dir / "sandbox_proof.html"

    subprocess.run(
        [
            str(BIN),
            "--data-dir",
            str(data_dir),
            "ext",
            "run",
            "html-capsule",
            "--command",
            "export-html",
            "--block",
            cap_blk_id,
            "--arg",
            f"out={brief_path}",
            "--json",
        ],
        text=True,
        encoding="utf-8",
        capture_output=True,
        env=cap_env,
        check=True,
        timeout=20,
    )

    subprocess.run(
        [
            str(BIN),
            "--data-dir",
            str(data_dir),
            "ext",
            "run",
            "html-capsule",
            "--command",
            "export-capsule",
            "--block",
            cap_blk_id,
            "--arg",
            f"out={capsule_path}",
            "--json",
        ],
        text=True,
        encoding="utf-8",
        capture_output=True,
        env=cap_env,
        check=True,
        timeout=25,
    )

    subprocess.run(
        [str(BIN), "--data-dir", str(data_dir), "ext", "config", "html-capsule", "--unset", "passphrase", "--json"],
        text=True,
        encoding="utf-8",
        capture_output=True,
        env=cap_env,
        check=True,
        timeout=20,
    )

    mod = runpy.run_path(str(plugins_dir / "html-capsule" / "main.py"))
    hostile_inner_html = (
        "<!DOCTYPE html><html><head>"
        '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'">'
        "</head><body>"
        "<h1>SANDBOX_DEFENSE_IN_DEPTH_OK</h1>"
        "<script>window.__xssExecuted = true; try { parent.__xssExecuted = true; } catch (e) {}</script>"
        '<img src="https://evil.example/sandbox-bypass.png" onerror="window.__xssExecuted = true">'
        '<svg onload="window.__xssExecuted = true"></svg>'
        "</body></html>"
    ).encode("utf-8")
    salt = b"\x11" * 16
    iv = b"\x22" * 12
    iterations = 600_000
    dk = hashlib.pbkdf2_hmac("sha256", cap_passphrase.encode("utf-8"), salt, iterations, dklen=32)
    ct = mod["aes256_gcm_encrypt"](dk, iv, hostile_inner_html, mod["CAPSULE_AAD"])
    valid_capsule = mod["build_encrypted_capsule_html"](
        content="placeholder",
        lang="markdown",
        theme="auto",
        include_shred_banner=True,
        passphrase=cap_passphrase,
        iterations=iterations,
    )
    old_start = valid_capsule.index('<script id="capsule-payload" type="application/json">')
    old_end = valid_capsule.index("</script>", old_start)
    tampered_env = json.dumps(
        {
            "v": 1,
            "kdf": "PBKDF2-HMAC-SHA256",
            "cipher": "AES-256-GCM",
            "aad": "mynote-html-capsule:v1",
            "iterations": iterations,
            "salt_b64": base64.b64encode(salt).decode("ascii"),
            "iv_b64": base64.b64encode(iv).decode("ascii"),
            "ct_b64": base64.b64encode(ct).decode("ascii"),
        },
        separators=(",", ":"),
    )
    sandbox_capsule_path.write_text(
        valid_capsule[:old_start]
        + f'<script id="capsule-payload" type="application/json">{tampered_env}'
        + valid_capsule[old_end:],
        encoding="utf-8",
    )
    return brief_path, capsule_path, sandbox_capsule_path, cap_passphrase, sentinel


def verify_html_capsule_file_protocol(
    browser,
    engine_name: str,
    brief_path: Path,
    capsule_path: Path,
    sandbox_capsule_path: Path,
    cap_passphrase: str,
    cap_sentinel: str,
) -> None:
    file_ctx = browser.new_context()
    try:
        file_ctx.add_init_script(INIT_HARNESS_JS)

        # 5a. Plain offline `export-html` brief opened directly via `file://`
        brief_page = file_ctx.new_page()
        brief_reqs: list[str] = []
        brief_errors: list[str] = []
        brief_page.on("request", lambda req: brief_reqs.append(req.url))
        brief_page.on("pageerror", lambda err: brief_errors.append(str(err)))
        brief_page.goto(brief_path.as_uri(), wait_until="load")

        non_file_brief = [u for u in brief_reqs if not u.startswith("file://")]
        assert non_file_brief == [], f"[{engine_name}] offline brief leaked requests: {non_file_brief}"
        assert brief_errors == [], f"[{engine_name}] offline brief pageerror: {brief_errors}"
        assert brief_page.evaluate("() => window.__xssExecuted") is False
        assert brief_page.evaluate("() => window.__cspViolations") == []
        assert brief_page.evaluate("() => document.querySelectorAll('script, iframe, svg, img').length") == 0
        brief_txt = brief_page.locator("article.brief-body").inner_text()
        assert cap_sentinel in brief_txt
        assert "<script>window.__xssExecuted = true" in brief_txt
        brief_page.close()

        # 5b. Encrypted `export-capsule` opened directly via `file://` (WebCrypto + <iframe sandbox="">)
        cap_page = file_ctx.new_page()
        cap_reqs: list[str] = []
        cap_errors: list[str] = []
        cap_page.on("request", lambda req: cap_reqs.append(req.url))
        cap_page.on("pageerror", lambda err: cap_errors.append(str(err)))
        cap_page.goto(capsule_path.as_uri(), wait_until="load")

        crypto_state = cap_page.evaluate(
            "() => ({ isSecure: window.isSecureContext, hasSubtle: Boolean(window.crypto && window.crypto.subtle) })"
        )
        assert crypto_state == {"isSecure": True, "hasSubtle": True}, f"[{engine_name}] {crypto_state}"
        assert cap_page.locator("#capsule-viewer-stage").is_hidden()

        cap_page.fill("#capsule-passphrase", "wrong-passphrase-attempt")
        cap_page.click("#capsule-unlock-btn")
        cap_page.wait_for_function(
            "() => !document.getElementById('capsule-status').hidden && "
            "document.getElementById('capsule-status').textContent.includes('Decryption failed')",
            timeout=10000,
        )
        assert cap_page.locator("#capsule-viewer-stage").is_hidden()
        assert cap_page.evaluate("() => document.getElementById('capsule-frame').getAttribute('srcdoc')") is None

        cap_page.fill("#capsule-passphrase", cap_passphrase)
        cap_page.click("#capsule-unlock-btn")
        cap_page.wait_for_function("() => !document.getElementById('capsule-viewer-stage').hidden", timeout=15000)
        assert cap_page.locator("#capsule-unlock-stage").is_hidden()
        assert cap_page.evaluate("() => document.getElementById('capsule-passphrase').value") == ""

        frame_attrs = cap_page.evaluate(
            """() => {
              const f = document.getElementById('capsule-frame');
              return {
                sandbox: f.getAttribute('sandbox'),
                referrerpolicy: f.getAttribute('referrerpolicy'),
                srcdoc: f.getAttribute('srcdoc') || '',
              };
            }"""
        )
        assert frame_attrs["sandbox"] == "", f"[{engine_name}] expected sandbox='', got {frame_attrs['sandbox']!r}"
        assert frame_attrs["referrerpolicy"] == "no-referrer"
        assert cap_sentinel in frame_attrs["srcdoc"]
        assert "&lt;script&gt;window.__xssExecuted = true" in frame_attrs["srcdoc"]

        cap_page.frame_locator("#capsule-frame").locator("article.brief-body").wait_for(state="visible", timeout=8000)
        rendered_inner = cap_page.frame_locator("#capsule-frame").locator("article.brief-body").inner_text()
        assert cap_sentinel in rendered_inner
        assert cap_page.evaluate("() => window.__xssExecuted") is False
        assert cap_page.evaluate("() => window.__cspViolations") == []
        non_file_cap = [u for u in cap_reqs if not u.startswith("file://")]
        assert non_file_cap == [], f"[{engine_name}] capsule leaked requests: {non_file_cap}"
        assert cap_errors == [], f"[{engine_name}] capsule pageerror: {cap_errors}"
        cap_page.close()

        # 5c. Defense-in-depth `<iframe sandbox="">` proof with unescaped script inside ciphertext
        sbx_page = file_ctx.new_page()
        sbx_non_file: list[object] = []
        sbx_page.on("request", lambda req: None if req.url.startswith("file://") else sbx_non_file.append(req))
        sbx_page.goto(sandbox_capsule_path.as_uri(), wait_until="load")
        sbx_page.fill("#capsule-passphrase", cap_passphrase)
        sbx_page.click("#capsule-unlock-btn")
        sbx_page.wait_for_function("() => !document.getElementById('capsule-viewer-stage').hidden", timeout=15000)
        sbx_page.frame_locator("#capsule-frame").locator("h1").wait_for(state="visible", timeout=8000)
        assert (
            sbx_page.frame_locator("#capsule-frame").locator("h1").inner_text()
            == "SANDBOX_DEFENSE_IN_DEPTH_OK"
        )
        assert sbx_page.evaluate("() => window.__xssExecuted") is False
        unblocked = [r.url for r in sbx_non_file if r.response() is not None or r.failure != "csp"]
        assert unblocked == [], f"[{engine_name}] sandboxed iframe leaked request: {unblocked}"
        sbx_page.close()
    finally:
        file_ctx.close()


def audit_engine(
    p,
    engine_name: str,
    data_dir: Path,
    plugins_dir: Path,
    daemon_log_path: Path,
    capsule_artifacts: tuple[Path, Path, Path, str, str],
) -> None:
    env = os.environ.copy()
    env["MYNOTE_PLUGINS_DIR"] = str(plugins_dir)

    open_url, port = wait_for_open_url(data_dir, env)

    # Create fresh blocks for this engine run
    add_t1 = subprocess.run(
        [str(BIN), "--data-dir", str(data_dir), "--json", "add", "10 + 32", "--lang", "calc"],
        text=True,
        capture_output=True,
        env=env,
        check=True,
        timeout=10,
    )
    t1_blk_id = json.loads(add_t1.stdout)["data"]["block_id"]

    add_t2 = subprocess.run(
        [str(BIN), "--data-dir", str(data_dir), "--json", "add", "initial-tier2-seed", "--lang", "calc"],
        text=True,
        capture_output=True,
        env=env,
        check=True,
        timeout=10,
    )
    t2_blk_id = json.loads(add_t2.stdout)["data"]["block_id"]

    passphrase = "SEC10-Vault-Passphrase-99!"
    t2_calc_canary = f"SEC10_T2_CALC_{engine_name.upper()}_88421"
    t2_json_canary = f"SEC10_T2_JSON_{engine_name.upper()}_99102"
    t2_dev_canary = f"SEC10_T2_DEV_{engine_name.upper()}_77315"

    external_requests: list[str] = []
    invoke_urls: list[str] = []
    format_urls: list[str] = []
    wasm_fetch_urls: list[str] = []
    observed_http_bodies: list[tuple[str, str]] = []
    console_errors: list[str] = []
    csp_headers: list[str] = []

    browser_type = getattr(p, engine_name)
    browser = browser_type.launch()
    try:
        context = browser.new_context(viewport={"width": 1280, "height": 860}, locale="en-US")
        context.add_init_script(INIT_HARNESS_JS)
        page = context.new_page()

        page.on("pageerror", lambda err: console_errors.append(f"pageerror: {err}"))
        page.on(
            "console",
            lambda m: console_errors.append(f"console.error: {m.text}") if m.type == "error" else None,
        )

        def on_route(route):
            parsed = urllib.parse.urlparse(route.request.url)
            if parsed.scheme in ("http", "https") and (parsed.hostname or "").lower() not in LOOPBACK_HOSTS:
                external_requests.append(route.request.url)
                route.abort()
                return
            route.continue_()

        page.route("**/*", on_route)

        def on_request(req):
            if "/v1/local/plugins/" in req.url and req.url.endswith("/invoke"):
                invoke_urls.append(req.url)
            if "/v1/local/format" in req.url:
                format_urls.append(req.url)
            if req.url.endswith("/module.wasm"):
                wasm_fetch_urls.append(req.url)
            body = req.post_data or ""
            if body:
                observed_http_bodies.append((f"REQ {req.method} {req.url}", body))

        def on_response(res):
            if res.url.startswith(f"http://localhost:{port}/"):
                csp = res.headers.get("content-security-policy", "")
                if csp:
                    csp_headers.append(csp)
            if "/v1/local/" in res.url and not res.url.endswith("/module.wasm"):
                try:
                    observed_http_bodies.append((f"RES {res.status} {res.url}", res.text()))
                except Exception:
                    pass

        page.on("request", on_request)
        page.on("response", on_response)

        page.goto(open_url, wait_until="networkidle")
        page.wait_for_selector(f'[data-block-id="{t1_blk_id}"]', timeout=15000)

        # Verify strict CSP includes worker-src 'self' and zero unsafe-inline
        assert csp_headers, f"[{engine_name}] expected CSP headers on localhost responses"
        root_csp = csp_headers[0]
        assert "default-src 'none'" in root_csp, root_csp
        assert "script-src 'self' 'wasm-unsafe-eval'" in root_csp, root_csp
        assert "worker-src 'self'" in root_csp, root_csp
        assert "'unsafe-inline'" not in root_csp, root_csp

        # ---------- Check 1: SEC-10 XSS & CSP Audit across ALL 6 DeclarativeView types + Gutter + Toast ----------
        t1_card = page.locator(f'[data-block-id="{t1_blk_id}"]')
        t1_card.locator(".cm-content").click()

        for pid, expected_kind in [
            ("evil-md", "markdown"),
            ("evil-mermaid", "mermaid"),
            ("evil-diff", "diff"),
            ("evil-table", "table"),
            ("evil-kv", "kv"),
            ("evil-code", "code"),
        ]:
            run_cmd_palette_plugin(page, pid, "inspector", "run")
            page.wait_for_selector(
                f'[data-testid="plugin-view-modal"][data-view-kind="{expected_kind}"]',
                state="visible",
                timeout=10000,
            )
            if expected_kind == "mermaid":
                page.wait_for_selector('[data-testid="plugin-view-modal"] svg', timeout=10000)
            findings = page.evaluate(
                DOM_SEC10_AUDIT_JS,
                ['[data-testid="plugin-view-modal"]', ".block-stream", ".toast"],
            )
            assert findings == [], f"[{engine_name}] SEC-10 DOM violation in {pid}: {findings}"
            assert page.evaluate("() => window.__xssExecuted") is False, f"[{engine_name}] XSS executed in {pid}!"
            page.keyboard.press("Escape")
            page.wait_for_selector('[data-testid="plugin-view-modal"]', state="hidden", timeout=5000)

        # Evil gutter via block overflow menu (`···`) + click-to-copy check
        t1_card.locator(".cm-content").click()
        page.click(f'[data-testid="more-btn-{t1_blk_id}"]')
        t1_submenu_btn = t1_card.locator(f'[data-testid="plugins-submenu-btn-{t1_blk_id}"]')
        t1_submenu_btn.wait_for(state="visible", timeout=5000)
        t1_submenu_btn.click()
        t1_gutter_action = t1_card.locator('[data-testid="plugin-action-evil-gutter-inspector-run"]')
        t1_gutter_action.wait_for(state="visible", timeout=5000)
        t1_gutter_action.click()
        pill = t1_card.locator('[data-testid="cm-plugin-gutter-pill"]')
        pill.wait_for(state="visible", timeout=8000)
        assert "<script>" in (pill.text_content() or ""), "gutter pill must render literal escaped text"
        pill.click()
        page.wait_for_function('() => window.__clipboardWrites.includes("SAFE_COPY_42")', timeout=5000)

        # Evil toast via Cmd+K
        run_cmd_palette_plugin(page, "evil-toast", "inspector", "run")
        page.wait_for_function(
            '() => (document.querySelector(".toast")?.textContent || "").includes("<script>")',
            timeout=5000,
        )

        all_dom_findings = page.evaluate(
            DOM_SEC10_AUDIT_JS,
            [".topbar", ".block-stream", ".toast", '[data-testid="cmd-palette-modal"]'],
        )
        assert all_dom_findings == [], f"[{engine_name}] DOM audit findings: {all_dom_findings}"
        assert external_requests == [], f"[{engine_name}] external requests leaked: {external_requests}"
        csp_violations = page.evaluate("() => window.__cspViolations")
        assert csp_violations == [], f"[{engine_name}] CSP violations: {csp_violations}"
        print(f"[sec-10:{engine_name}] 1. All 6 DeclarativeView types + gutter + toast passed XSS/CSP audit OK")

        # ---------- Check 2: SEC-03 / SEC-10 Unlocked Tier 2 Vault Web Worker Isolation ----------
        # Initialize or Unlock Vault
        vault_text = page.locator('[data-testid="vault-btn"]').text_content() or ""
        if "Unlocked" not in vault_text:
            page.click('[data-testid="vault-btn"]')
            if page.locator('[data-testid="vault-passphrase-confirm"]').is_visible():
                page.fill('[data-testid="vault-passphrase-input"]', passphrase)
                page.fill('[data-testid="vault-passphrase-confirm"]', passphrase)
            else:
                page.fill('[data-testid="vault-passphrase-input"]', passphrase)
            page.click('[data-testid="vault-submit-btn"]')
            page.wait_for_function(
                '() => document.querySelector(\'[data-testid="vault-btn"]\')?.textContent?.includes("Unlocked")',
                timeout=15000,
            )

        # Lock t2_blk_id into Tier 2 Vault
        t2_card = page.locator(f'[data-block-id="{t2_blk_id}"]')
        t2_card.locator(".cm-content").click()
        page.click(f'[data-testid="more-btn-{t2_blk_id}"]')
        page.click(f'[data-testid="lock-btn-{t2_blk_id}"]')
        page.fill('[data-testid="lock-hint-input"]', f"SEC10-{engine_name}")
        page.click('[data-testid="lock-confirm-btn"]')
        page.wait_for_selector(f'[data-block-id="{t2_blk_id}"][data-locked="true"]', timeout=10000)

        # Clear Tier 1 tracking counters before Tier 2 operations!
        invoke_urls.clear()
        format_urls.clear()

        # Type Tier-2-only canary math expression into the locked block
        t2_cm = t2_card.locator(".cm-content")
        t2_cm.click()
        page.keyboard.press(f"{MOD_KEY}+a")
        page.keyboard.type(f"# {t2_calc_canary}\n21 * 2")
        # Flush save via Mod+s so Tier 2 ciphertext is persisted before running plugins
        page.keyboard.press(f"{MOD_KEY}+s")
        time.sleep(0.25)

        # 2a. Run `calc` `eval-gutter` in dedicated 'self' Web Worker via block menu
        t2_cm.click()
        page.click(f'[data-testid="more-btn-{t2_blk_id}"]')
        t2_submenu_btn = t2_card.locator(f'[data-testid="plugins-submenu-btn-{t2_blk_id}"]')
        t2_submenu_btn.wait_for(state="visible", timeout=5000)
        t2_submenu_btn.click()
        t2_gutter_action = t2_card.locator('[data-testid="plugin-action-calc-inspector-eval-gutter"]')
        t2_gutter_action.wait_for(state="visible", timeout=5000)
        t2_gutter_action.click()
        t2_pill = t2_card.locator('[data-testid="cm-plugin-gutter-pill"]')
        t2_pill.wait_for(state="visible", timeout=10000)
        assert "42" in (t2_pill.text_content() or ""), f"unexpected calc gutter: {t2_pill.text_content()}"

        # 2b. Run `calc` `eval-replace` in Web Worker -> local WasmVaultSession.encryptUpdate -> PATCH mnb1_b64!
        t2_cm.click()
        run_cmd_palette_plugin(page, "calc", "transform", "eval-replace")
        page.wait_for_function(
            f"""() => {{
                const el = document.querySelector('[data-block-id="{t2_blk_id}"] .cm-content');
                return el && el.textContent && el.textContent.includes("21 * 2 = 42") && el.textContent.includes("{t2_calc_canary}");
            }}""",
            timeout=10000,
        )

        # 2c. Switch language to json, type Tier-2 JSON canary, run `json-inspect` (`inspect-kv` & `canonical-json`)
        t2_card.locator("select.lang-select").select_option("json")
        t2_cm.click()
        page.keyboard.press(f"{MOD_KEY}+a")
        page.keyboard.type(f'{{"z":1,"canary":"{t2_json_canary}"}}')
        page.keyboard.press(f"{MOD_KEY}+s")
        time.sleep(0.25)

        run_cmd_palette_plugin(page, "json-inspect", "transform", "canonical-json")
        page.wait_for_function(
            f"""() => {{
                const el = document.querySelector('[data-block-id="{t2_blk_id}"] .cm-content');
                return el && el.textContent && el.textContent.includes('"canary": "{t2_json_canary}"');
            }}""",
            timeout=10000,
        )

        t2_cm.click()
        run_cmd_palette_plugin(page, "json-inspect", "inspector", "inspect-kv")
        page.wait_for_selector('[data-testid="plugin-view-modal"][data-view-kind="kv"]', state="visible", timeout=8000)
        assert t2_json_canary in (page.locator('[data-testid="plugin-view-body"]').text_content() or "")
        page.keyboard.press("Escape")
        page.wait_for_selector('[data-testid="plugin-view-modal"]', state="hidden", timeout=5000)

        # Assert actor = "plugin:json-inspect" was recorded on the Tier 2 block leaf without leaking plaintext
        blk_after_ji = page.evaluate(
            f'async () => (await (await fetch("/v1/local/blocks/{t2_blk_id}")).json()).data'
        )
        assert blk_after_ji["is_locked"] is True
        assert blk_after_ji["content"] is None
        display_leaf = [v for v in blk_after_ji["versions"] if v["is_display"]][0]
        assert display_leaf["actor"] == "plugin:json-inspect", display_leaf

        # 2d. Run `dev-toolkit` (`semantic-diff` & `inspect-tokens`) inside dedicated 'self' Web Worker on locked Tier 2 block!
        t2_diff_payload = (
            f'{{"z": 2, "canary": "{t2_dev_canary}", "a": 1}}\n'
            "===\n"
            f'{{"a": 1, "canary": "{t2_dev_canary}", "z": 99}}'
        )
        t2_cm.click()
        page.keyboard.press(f"{MOD_KEY}+a")
        page.keyboard.insert_text(t2_diff_payload)
        page.keyboard.press(f"{MOD_KEY}+s")
        time.sleep(0.25)

        run_cmd_palette_plugin(page, "dev-toolkit", "inspector", "semantic-diff")
        page.wait_for_selector(
            '[data-testid="plugin-view-modal"][data-view-kind="diff"]',
            state="visible",
            timeout=10000,
        )
        diff_body_txt = page.locator('[data-testid="plugin-view-body"]').text_content() or ""
        assert t2_dev_canary in diff_body_txt, diff_body_txt
        assert '"z": 2' in diff_body_txt and '"z": 99' in diff_body_txt, diff_body_txt
        page.keyboard.press("Escape")
        page.wait_for_selector('[data-testid="plugin-view-modal"]', state="hidden", timeout=5000)

        jwt_hdr = base64.urlsafe_b64encode(b'{"alg":"HS256","typ":"JWT"}').decode("ascii").rstrip("=")
        jwt_pay = (
            base64.urlsafe_b64encode(
                json.dumps(
                    {
                        "sub": t2_dev_canary,
                        "iss": "mynote-d12",
                        "iat": 1700000000,
                        "exp": 1700003600,
                    },
                    separators=(",", ":"),
                ).encode("utf-8")
            )
            .decode("ascii")
            .rstrip("=")
        )
        t2_tokens_payload = (
            f"{jwt_hdr}.{jwt_pay}.sig\n"
            "deploy_at = 1709164800\n"
            "subnet = 10.24.0.0/24\n"
            f"https://diag.example/check?canary={t2_dev_canary}\n"
            "*/15 9-17 * * 1-5"
        )
        t2_card.locator("select.lang-select").select_option("text")
        t2_cm.click()
        page.keyboard.press(f"{MOD_KEY}+a")
        page.keyboard.insert_text(t2_tokens_payload)
        page.keyboard.press(f"{MOD_KEY}+s")
        time.sleep(0.25)

        run_cmd_palette_plugin(page, "dev-toolkit", "inspector", "inspect-tokens")
        page.wait_for_selector(
            '[data-testid="plugin-view-modal"][data-view-kind="kv"]',
            state="visible",
            timeout=10000,
        )
        tok_body_txt = page.locator('[data-testid="plugin-view-body"]').text_content() or ""
        assert t2_dev_canary in tok_body_txt, tok_body_txt
        assert "2023-11-14T22:13:20Z" in tok_body_txt, tok_body_txt
        assert "2024-02-29T00:00:00Z" in tok_body_txt, tok_body_txt
        assert "254" in tok_body_txt, tok_body_txt

        # Assert ZERO /invoke or /format requests occurred on locked Tier 2 block!
        assert invoke_urls == [], f"[{engine_name}] SEC-10 VIOLATION: Tier 2 block called /invoke: {invoke_urls}"
        assert format_urls == [], f"[{engine_name}] SEC-03 VIOLATION: Tier 2 block called /format: {format_urls}"
        assert any("/v1/local/plugins/calc/module.wasm" in u for u in wasm_fetch_urls), wasm_fetch_urls
        assert any("/v1/local/plugins/json-inspect/module.wasm" in u for u in wasm_fetch_urls), wasm_fetch_urls
        assert any("/v1/local/plugins/dev-toolkit/module.wasm" in u for u in wasm_fetch_urls), wasm_fetch_urls

        # Assert Worker messages NEVER contained VKEK, passphrase, MNW1, or session handles!
        worker_msgs = page.evaluate("() => window.__workerMessages")
        assert len(worker_msgs) >= 6, f"[{engine_name}] expected >= 6 Worker messages, got {len(worker_msgs)}"
        allowed_worker_keys = {"id", "pluginId", "wasmBytes", "maxPages", "slot", "action", "plaintext", "lang", "args"}
        for wm in worker_msgs:
            unexpected = set(wm["keys"]) - allowed_worker_keys
            assert not unexpected, f"[{engine_name}] unexpected keys sent to Worker: {unexpected}"
            assert passphrase not in wm["serialized"], f"[{engine_name}] passphrase leaked to Worker!"
            assert "vkek" not in wm["serialized"].lower(), f"[{engine_name}] vkek leaked to Worker!"

        # Assert Tier 2 block leaf stays locked on Daemon with content === null (zero plaintext!)
        blk_json = page.evaluate(
            f'async () => (await (await fetch("/v1/local/blocks/{t2_blk_id}")).json()).data'
        )
        assert blk_json["is_locked"] is True
        assert blk_json["content"] is None

        # 2e. visibilitychange -> "hidden" immediately wipes Tier 2 view modal, gutter pills, and locks Vault!
        page.evaluate(
            """() => {
                Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
                document.dispatchEvent(new Event("visibilitychange"));
            }"""
        )
        page.wait_for_selector('[data-testid="plugin-view-modal"]', state="hidden", timeout=5000)
        assert page.locator('[data-testid="plugin-view-body"]').text_content() == ""
        assert t2_card.locator('[data-testid="cm-plugin-gutter-pill"]').count() == 0
        page.evaluate(
            """() => {
                Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "visible" });
                document.dispatchEvent(new Event("visibilitychange"));
            }"""
        )
        print(f"[sec-10:{engine_name}] 2. Unlocked Tier 2 Web Worker isolation + visibility scrub passed OK")

        # ---------- Check 3: OOM Grow Bomb & Infinite-Loop Worker Termination + Clean Recovery ----------
        # Re-unlock Vault
        page.click('[data-testid="vault-btn"]')
        page.fill('[data-testid="vault-passphrase-input"]', passphrase)
        page.click('[data-testid="vault-submit-btn"]')
        page.wait_for_function(
            '() => document.querySelector(\'[data-testid="vault-btn"]\')?.textContent?.includes("Unlocked")',
            timeout=15000,
        )
        t2_card.locator("select.lang-select").select_option("calc")
        t2_cm = t2_card.locator(".cm-content")
        t2_cm.click()
        page.keyboard.press(f"{MOD_KEY}+a")
        page.keyboard.type(f"# {t2_calc_canary}\n6 * 7")
        page.keyboard.press(f"{MOD_KEY}+s")
        time.sleep(0.2)

        # 3a. OOM grow bomb fails deterministically inside Worker without crashing
        t2_cm.click()
        run_cmd_palette_plugin(page, "oom-bomb", "inspector", "run")
        page.wait_for_function(
            '() => (document.querySelector(".toast.error")?.textContent || "").includes("PLUGIN_")',
            timeout=8000,
        )

        # 3b. Infinite loop bomb is terminated cleanly via worker.terminate() within ~2s!
        term_before = page.evaluate("() => window.__workerTerminatedCount")
        t2_cm.click()
        run_cmd_palette_plugin(page, "loop-bomb", "inspector", "run")
        page.wait_for_function(
            """() => (document.querySelector(".toast.error")?.textContent || "").includes("PLUGIN_RESOURCE_EXCEEDED")""",
            timeout=8000,
        )
        term_after = page.evaluate("() => window.__workerTerminatedCount")
        assert term_after > term_before, f"[{engine_name}] expected worker.terminate() on infinite loop"

        # Editor remains responsive immediately and next plugin call spawns a fresh Worker cleanly!
        t2_cm.click()
        run_cmd_palette_plugin(page, "calc", "inspector", "eval-gutter")
        t2_card.locator('[data-testid="cm-plugin-gutter-pill"]').wait_for(state="visible", timeout=8000)
        assert "42" in (t2_card.locator('[data-testid="cm-plugin-gutter-pill"]').text_content() or "")

        # Forensic scan of HTTP bodies, Daemon log, and SQLite/mirror on disk for Tier 2 canaries & passphrase!
        needles_str = [passphrase, t2_calc_canary, t2_json_canary, t2_dev_canary]
        for label, body in observed_http_bodies:
            for needle in needles_str:
                assert needle not in body, f"[{engine_name}] SECRET LEAKED in {label}: {needle}"

        disk_hits = scan_files_for_secrets(
            [data_dir, daemon_log_path],
            [s.encode("utf-8") for s in needles_str],
        )
        assert disk_hits == [], f"[{engine_name}] SECRET LEAKED to disk/logs: {disk_hits}"

        assert console_errors == [], f"[{engine_name}] unexpected console/page errors: {console_errors}"
        assert page.evaluate("() => window.__cspViolations") == []
        assert page.evaluate("() => window.__xssExecuted") is False
        print(f"[sec-10:{engine_name}] 3. OOM bomb + infinite-loop worker.terminate() + forensic zero-leak passed OK")

        # ---------- Check 4: M5-P4 `exec` Locked-Block 423 / Exit 5 (0 Spawns) & Persistent Worker Lifecycle ----------
        spy_marker = plugins_dir.parent / "FORBIDDEN_EXEC_LOCKED_SPAWN.marker"
        assert not spy_marker.exists(), f"[{engine_name}] exec-spy must never have spawned on Tier 2 saves!"

        # 4a. Direct browser fetch to `/v1/local/plugins/exec-spy/invoke` on locked block -> 423 BLOCK_LOCKED & 0 spawns!
        locked_http = page.evaluate(
            f"""async () => {{
                const res = await fetch("/v1/local/plugins/exec-spy/invoke", {{
                    method: "POST",
                    headers: {{
                        "Content-Type": "application/json",
                        "Origin": window.location.origin,
                    }},
                    body: JSON.stringify({{ slot: "command", action_or_command_id: "probe", block_id: "{t2_blk_id}" }}),
                }});
                return {{ status: res.status, body: await res.json() }};
            }}"""
        )
        assert locked_http["status"] == 423, f"[{engine_name}] expected 423 on locked block: {locked_http}"
        assert locked_http["body"]["error"]["code"] == "BLOCK_LOCKED"
        assert not spy_marker.exists(), f"[{engine_name}] SEC-10 VIOLATION: exec-spy spawned on locked HTTP invoke!"

        # CLI `mynote ext run exec-spy --block <t2_blk_id>` -> exit 5 BLOCK_LOCKED & 0 spawns!
        cli_locked = subprocess.run(
            [str(BIN), "--data-dir", str(data_dir), "--json", "ext", "run", "exec-spy", "--block", t2_blk_id],
            text=True,
            capture_output=True,
            env=env,
            timeout=10,
        )
        assert cli_locked.returncode == 5, f"[{engine_name}] expected exit 5: {cli_locked.stdout} {cli_locked.stderr}"
        assert json.loads(cli_locked.stdout)["error"]["code"] == "BLOCK_LOCKED"
        assert not spy_marker.exists(), f"[{engine_name}] SEC-10 VIOLATION: exec-spy spawned on locked CLI run!"

        # 4b. Persistent `exec` `worker` mode on Tier 1 block: PID reuse across calls -> idle reap -> timeout reap!
        w1 = page.evaluate(
            f"""async () => {{
                const res = await fetch("/v1/local/plugins/exec-worker-kv/invoke", {{
                    method: "POST",
                    headers: {{ "Content-Type": "application/json", "Origin": window.location.origin }},
                    body: JSON.stringify({{ slot: "inspector", action_or_command_id: "worker-kv", block_id: "{t1_blk_id}" }}),
                }});
                return {{ status: res.status, body: await res.json() }};
            }}"""
        )
        assert w1["status"] == 200, w1
        pid1 = int(w1["body"]["data"]["exec_pid"])
        assert w1["body"]["data"]["reused_worker"] is False
        assert w1["body"]["data"]["result"]["view"]["items"][1]["value"] == "1"

        w2 = page.evaluate(
            f"""async () => {{
                const res = await fetch("/v1/local/plugins/exec-worker-kv/invoke", {{
                    method: "POST",
                    headers: {{ "Content-Type": "application/json", "Origin": window.location.origin }},
                    body: JSON.stringify({{ slot: "inspector", action_or_command_id: "worker-kv", block_id: "{t1_blk_id}" }}),
                }});
                return {{ status: res.status, body: await res.json() }};
            }}"""
        )
        assert w2["status"] == 200, w2
        assert int(w2["body"]["data"]["exec_pid"]) == pid1, "persistent worker must reuse PID"
        assert w2["body"]["data"]["reused_worker"] is True
        assert w2["body"]["data"]["result"]["view"]["items"][1]["value"] == "2"

        # Wait past `idle_ttl_ms = 350` and verify OS PID `pid1` is automatically reaped!
        idle_deadline = time.monotonic() + 3.0
        reaped = False
        while time.monotonic() < idle_deadline:
            try:
                os.kill(pid1, 0)
            except ProcessLookupError:
                reaped = True
                break
            time.sleep(0.04)
        assert reaped, f"[{engine_name}] idle exec worker PID {pid1} was not reaped after idle_ttl_ms!"

        # Trigger worker timeout (`args: {{"hang": true}}`) -> 422 PLUGIN_RESOURCE_EXCEEDED & clean recovery!
        w_timeout = page.evaluate(
            f"""async () => {{
                const res = await fetch("/v1/local/plugins/exec-worker-kv/invoke", {{
                    method: "POST",
                    headers: {{ "Content-Type": "application/json", "Origin": window.location.origin }},
                    body: JSON.stringify({{
                        slot: "inspector",
                        action_or_command_id: "worker-kv",
                        block_id: "{t1_blk_id}",
                        args: {{ hang: true }},
                    }}),
                }});
                return {{ status: res.status, body: await res.json() }};
            }}"""
        )
        assert w_timeout["status"] == 422, w_timeout
        assert w_timeout["body"]["error"]["code"] == "PLUGIN_RESOURCE_EXCEEDED"

        # Verify `Cmd+K` UI disables `exec` plugins while the Vault block (`t2_blk_id`) is active,
        # then focus the left edge of `t1_card` (avoiding Check 1's inline gutter pill) and run via `Cmd+K`!
        page.keyboard.press(f"{MOD_KEY}+k")
        page.wait_for_selector('[data-testid="cmd-palette-modal"]', state="visible", timeout=8000)
        page.fill('[data-testid="cmd-palette-input"]', "exec-worker-kv")
        disabled_row = page.locator('[data-testid="cmd-item-plugin-exec-worker-kv-inspector-worker-kv"]')
        disabled_row.wait_for(state="visible", timeout=8000)
        assert disabled_row.get_attribute("aria-disabled") == "true"
        page.keyboard.press("Escape")
        page.wait_for_selector('[data-testid="cmd-palette-modal"]', state="hidden", timeout=5000)

        t1_card.locator(".cm-content").click(position={"x": 6, "y": 6})
        page.wait_for_selector(f'[data-block-id="{t1_blk_id}"].focused', timeout=5000)
        run_cmd_palette_plugin(page, "exec-worker-kv", "inspector", "worker-kv")
        page.wait_for_selector('[data-testid="plugin-view-modal"][data-view-kind="kv"]', state="visible", timeout=8000)
        page.keyboard.press("Escape")
        page.wait_for_selector('[data-testid="plugin-view-modal"]', state="hidden", timeout=5000)

        unexpected_console = [
            e
            for e in console_errors
            if not (
                "Failed to load resource" in e
                and ("423" in e or "422" in e)
            )
        ]
        assert unexpected_console == [], f"[{engine_name}] unexpected console/page errors after M5-P4 checks: {unexpected_console}"
        print(f"[sec-10:{engine_name}] 4. Exec 423/exit-5 0-spawn guard + persistent worker reuse/idle/timeout passed OK")

        # ---------- Check 5: D12 `html-capsule` `export-html` & `export-capsule` over `file://` ----------
        verify_html_capsule_file_protocol(browser, engine_name, *capsule_artifacts)
        print(f"[sec-10:{engine_name}] 5. html-capsule file:// 0-network, WebCrypto decrypt & <iframe sandbox=''> passed OK")
    finally:
        browser.close()


def audit_reactor_loop_guard_and_rate_limit(p, data_dir: Path, plugins_dir: Path) -> None:
    env = os.environ.copy()
    env["MYNOTE_PLUGINS_DIR"] = str(plugins_dir)
    rce_canary = plugins_dir.parent / "FORBIDDEN_OFFICIAL_REACTOR_RCE.marker"
    open_url, _port = wait_for_open_url(data_dir, env)

    browser = p.chromium.launch()
    try:
        page = browser.new_page()
        page.goto(open_url, wait_until="networkidle")

        # 0. Official plugins discovery + live reactor loop-guard & anti-RCE check (`agent-board` & `micro-handoff`)
        plugin_report = page.evaluate('async () => (await (await fetch("/v1/local/plugins")).json()).data')
        assert plugin_report["errors"] == [], f"unexpected plugin load errors: {plugin_report['errors']}"
        discovered_ids = {item["id"] for item in plugin_report["plugins"]}
        for required_id in (
            "calc",
            "json-inspect",
            "dev-toolkit",
            "agent-board",
            "dead-drop",
            "oplog-timeline",
            "clip-inbox",
            "micro-handoff",
            "html-capsule",
            "query-runner",
        ):
            assert required_id in discovered_ids, f"missing official plugin {required_id} in {discovered_ids}"

        ab_base_inv = int((plugin_report.get("reactor_stats", {}).get("agent-board") or {}).get("invocations", 0))
        init_board_res = page.evaluate(
            f"""async () => {{
                const res = await fetch("/v1/local/plugins/agent-board/invoke", {{
                    method: "POST",
                    headers: {{ "Content-Type": "application/json", "Origin": window.location.origin }},
                    body: JSON.stringify({{
                        slot: "command",
                        action_or_command_id: "init-board",
                        content: "# Kickoff",
                        args: {{
                            board_title: "Live E2E Board",
                            task_id: "e2e-1",
                            task_title: "Verify $(touch {str(rce_canary)}) `id`",
                            owner: "agent-e2e",
                        }},
                    }}),
                }});
                return {{ status: res.status, body: await res.json() }};
            }}"""
        )
        assert init_board_res["status"] == 200, init_board_res
        assert init_board_res["body"]["data"]["actor"] == "plugin:agent-board"
        time.sleep(0.2)
        ab_after_init = page.evaluate(
            'async () => (await (await fetch("/v1/local/plugins")).json()).data.reactor_stats?.["agent-board"] || { invocations: 0 }'
        )
        assert int(ab_after_init.get("invocations", 0)) == ab_base_inv, (
            f"plugin:agent-board writes must cause 0 self-loop reactor invocations: {ab_after_init} vs {ab_base_inv}"
        )
        assert not rce_canary.exists(), "agent-board must never execute shell metacharacters"

        # Hostile prompt/shell injection saved in `"scratch"` as `"human"` runs `agent-board` once -> `Noop` & 0 RCE!
        spoof_scratch = json.dumps(
            {
                "schema": "mynote-agent-board/v1",
                "board_title": "SPOOF",
                "tasks": [{"id": "x", "title": f"$(touch {rce_canary})", "owner": "evil", "status": "open"}],
            }
        )
        subprocess.run(
            [str(BIN), "--data-dir", str(data_dir), "--json", "add", spoof_scratch, "--buf", "scratch", "--lang", "json"],
            text=True,
            capture_output=True,
            env=env,
            check=True,
            timeout=10,
        )
        ab_deadline = time.monotonic() + 8.0
        while time.monotonic() < ab_deadline:
            ab_st = page.evaluate(
                'async () => (await (await fetch("/v1/local/plugins")).json()).data.reactor_stats?.["agent-board"] || { invocations: 0 }'
            )
            if int(ab_st.get("invocations", 0)) >= ab_base_inv + 1:
                break
            time.sleep(0.05)
        handoff_ls = subprocess.run(
            [str(BIN), "--data-dir", str(data_dir), "--json", "ls", "--buf", "handoff"],
            text=True,
            capture_output=True,
            env=env,
            check=True,
            timeout=10,
        )
        assert len(json.loads(handoff_ls.stdout)["data"]) == 2
        assert not rce_canary.exists()

        # `micro-handoff` dangerous URI rejection & zero auto-open / zero RCE on live Daemon
        for bad_uri in (
            "javascript:window.__xssExecuted=true",
            "file:///etc/passwd",
            "ssh://evil.example",
            "data:text/html,<script>window.__xssExecuted=true</script>",
        ):
            mh_send = page.evaluate(
                f"""async () => {{
                    const res = await fetch("/v1/local/plugins/micro-handoff/invoke", {{
                        method: "POST",
                        headers: {{ "Content-Type": "application/json", "Origin": window.location.origin }},
                        body: JSON.stringify({{
                            slot: "command",
                            action_or_command_id: "send-handoff",
                            content: {json.dumps(bad_uri)},
                        }}),
                    }});
                    return {{ status: res.status, body: await res.json() }};
                }}"""
            )
            assert mh_send["status"] == 422, mh_send
            assert mh_send["body"]["error"]["code"] == "PLUGIN_EXECUTION_FAILED"

            hostile_handoff = json.dumps(
                {
                    "schema": "mynote-handoff/v1",
                    "kind": "url",
                    "title": f"$(touch {rce_canary})",
                    "url": bad_uri,
                    "message": "click",
                }
            )
            mh_react = page.evaluate(
                f"""async () => {{
                    const res = await fetch("/v1/local/plugins/micro-handoff/invoke", {{
                        method: "POST",
                        headers: {{ "Content-Type": "application/json", "Origin": window.location.origin }},
                        body: JSON.stringify({{
                            slot: "reactor",
                            action_or_command_id: "on-ephemeral-handoff",
                            content: {json.dumps(hostile_handoff)},
                        }}),
                    }});
                    return {{ status: res.status, body: await res.json() }};
                }}"""
            )
            assert mh_react["status"] == 200, mh_react
            assert mh_react["body"]["data"]["result"]["kind"] == "noop"
        assert not rce_canary.exists(), "micro-handoff must never execute shell metacharacters or open URIs"

        before_stats = page.evaluate(
            'async () => (await (await fetch("/v1/local/plugins")).json()).data.reactor_stats?.["exec-reactor"] || { invocations: 0, rate_limited: 0 }'
        )
        base_inv = int(before_stats.get("invocations", 0))

        # 1. Add a block starting with `REACTOR_PING:` -> reactor inserts a summary block that ALSO starts with
        #    `REACTOR_PING:`, proving `actor = "plugin:exec-reactor"` prevents self-trigger infinite loops!
        ping_proc = subprocess.run(
            [str(BIN), "--data-dir", str(data_dir), "--json", "add", "REACTOR_PING: trigger once"],
            text=True,
            capture_output=True,
            env=env,
            check=True,
            timeout=10,
        )
        ping_id = json.loads(ping_proc.stdout)["data"]["block_id"]

        deadline = time.monotonic() + 8.0
        derived_blk = None
        while time.monotonic() < deadline:
            ls_proc = subprocess.run(
                [str(BIN), "--data-dir", str(data_dir), "--json", "ls", "--limit", "50"],
                text=True,
                capture_output=True,
                env=env,
                check=True,
                timeout=10,
            )
            blocks = json.loads(ls_proc.stdout)["data"]
            matches = [b for b in blocks if b["id"] != ping_id and "derived summary" in (b.get("preview") or "")]
            if matches:
                derived_blk = matches[0]
                break
            time.sleep(0.05)
        assert derived_blk is not None, "exec-reactor did not insert derived block"

        # Settle 250ms to confirm ZERO echo amplification
        time.sleep(0.25)
        mid_stats = page.evaluate(
            'async () => (await (await fetch("/v1/local/plugins")).json()).data.reactor_stats["exec-reactor"]'
        )
        assert int(mid_stats["invocations"]) == base_inv + 1, (
            f"expected exactly 1 reactor invocation (0 self-trigger loops), got {mid_stats} (base={base_inv})"
        )

        get_derived = subprocess.run(
            [str(BIN), "--data-dir", str(data_dir), "--json", "block", "get", derived_blk["id"]],
            text=True,
            capture_output=True,
            env=env,
            check=True,
            timeout=10,
        )
        derived_detail = json.loads(get_derived.stdout)["data"]
        assert derived_detail["versions"][0]["actor"] == "plugin:exec-reactor", derived_detail

        # 2. Burst 35 rapid updates -> trips rolling 30/min rate limit (`PLUGIN_RESOURCE_EXCEEDED`)!
        cur_head = json.loads(ping_proc.stdout)["data"]["op_id"]
        for idx in range(35):
            upd = subprocess.run(
                [
                    str(BIN),
                    "--data-dir",
                    str(data_dir),
                    "--json",
                    "block",
                    "update",
                    ping_id,
                    f"burst-{idx}",
                    "--expected-head",
                    cur_head,
                ],
                text=True,
                capture_output=True,
                env=env,
                check=True,
                timeout=10,
            )
            cur_head = json.loads(upd.stdout)["data"]["op_id"]

        rl_deadline = time.monotonic() + 10.0
        final_stats = None
        while time.monotonic() < rl_deadline:
            st = page.evaluate(
                'async () => (await (await fetch("/v1/local/plugins")).json()).data.reactor_stats["exec-reactor"]'
            )
            if int(st.get("rate_limited", 0)) > 0:
                final_stats = st
                break
            time.sleep(0.05)
        assert final_stats is not None, "expected reactor rolling rate limit to trip under 35-event burst"
        assert int(final_stats["invocations"]) == 30, final_stats
        assert int(final_stats["rate_limited"]) >= 5, final_stats
        assert final_stats["last_error_code"] == "PLUGIN_RESOURCE_EXCEEDED", final_stats
        print(f"[sec-10:reactor] 5. Reactor actor='plugin:exec-reactor', 0 self-loops, rolling rate-limit={final_stats} OK")
    finally:
        browser.close()


def main() -> None:
    assert BIN.exists(), f"mynote binary missing at {BIN}"
    tmp_root = Path(tempfile.mkdtemp(prefix="mynote-m5-sec10-"))
    data_dir = tmp_root / "data"
    data_dir.mkdir(parents=True, exist_ok=True)
    plugins_dir = setup_test_plugins_dir(tmp_root)
    capsule_artifacts = prepare_html_capsule_artifacts(tmp_root, data_dir, plugins_dir)
    daemon_log_path = tmp_root / "daemon.log"

    env = os.environ.copy()
    env["MYNOTE_PLUGINS_DIR"] = str(plugins_dir)
    env["PYTHONDONTWRITEBYTECODE"] = "1"

    log_fh = open(daemon_log_path, "wb")
    daemon = subprocess.Popen(
        [str(BIN), "--data-dir", str(data_dir), "daemon", "--port", "0", "--no-cloud-sync"],
        stdout=log_fh,
        stderr=subprocess.STDOUT,
        stdin=subprocess.DEVNULL,
        env=env,
    )
    try:
        with sync_playwright() as p:
            for engine in ("chromium", "webkit"):
                audit_engine(p, engine, data_dir, plugins_dir, daemon_log_path, capsule_artifacts)
            audit_reactor_loop_guard_and_rate_limit(p, data_dir, plugins_dir)
        print("[sec-10] ALL CHROMIUM & WEBKIT M5/D12 SEC-10, TIER-2 WORKER, CAPSULE, EXEC & REACTOR GATES PASSED!")
    finally:
        daemon.terminate()
        try:
            daemon.wait(timeout=5)
        except subprocess.TimeoutExpired:
            daemon.kill()
            daemon.wait(timeout=5)
        log_fh.close()
        shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    main()
