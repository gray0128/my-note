#!/usr/bin/env python3
"""
M3 Mobile Read-Only PWA WebKit E2E Audit:
  - Markdown & Mermaid default to Preview mode + Source toggle works
  - Task checkboxes strictly disabled (read-only)
  - SEC-06: 0 XSS, 0 external requests, 0 forbidden tags/attrs/styles, 0 CSP violations
  - Copy PNG in WebKit produces valid PNG magic bytes (> 500 bytes), 0 Tainted Canvas error
  - SEC-08: 7 IDB stores ciphertext-only, non-extractable CryptoKey, 0 LS/SS/Cache leaks
"""

from __future__ import annotations

import json
import os
import pty
import re
import select
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target" / "debug" / "mynote"
CLOUD_DIR = ROOT / "cloud-cf"
XSS_FIXTURE = ROOT / "tests" / "fixtures" / "xss_vectors.json"
PNG_MAGIC = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
LOOPBACK_HOSTS = {"localhost", "127.0.0.1", "::1", "[::1]"}

INIT_HARNESS_JS = """(() => {
  window.__xssExecuted = false;
  const tripXss = () => { window.__xssExecuted = true; };
  try { window.alert = tripXss; } catch {}
  try { window.confirm = tripXss; } catch {}
  try { window.prompt = tripXss; } catch {}

  window.__cspViolations = [];
  document.addEventListener("securitypolicyviolation", (e) => {
    const tgt = e.target;
    window.__cspViolations.push({
      directive: e.violatedDirective,
      effective: e.effectiveDirective,
      blocked: e.blockedURI,
      sourceFile: e.sourceFile || "",
      line: e.lineNumber || 0,
      col: e.columnNumber || 0,
      sample: e.sample || "",
      target: tgt && tgt.tagName ? `${tgt.tagName}.${tgt.className || ""}` : "",
    });
  });

  window.__clipboardWrites = [];
  const clipboardStub = {
    async write(items) {
      const entry = { kind: "write", items: [] };
      for (const item of items) {
        const record = {};
        for (const type of item.types) {
          const blob = await item.getType(type);
          if (type.startsWith("text/")) {
            record[type] = await blob.text();
          } else {
            record[type] = Array.from(new Uint8Array(await blob.arrayBuffer()));
          }
        }
        entry.items.push(record);
      }
      window.__clipboardWrites.push(entry);
    },
    async writeText(text) {
      window.__clipboardWrites.push({ kind: "writeText", text: String(text) });
    },
  };
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: clipboardStub,
  });
})();"""

DOM_SEC06_AUDIT_JS = """(selectors) => {
  const forbiddenTags = new Set([
    "script", "iframe", "object", "embed", "form", "foreignobject", "style", "img"
  ]);
  const findings = [];
  for (const sel of selectors) {
    for (const root of document.querySelectorAll(sel)) {
      const all = [root, ...root.querySelectorAll("*")];
      for (const el of all) {
        const tag = el.localName.toLowerCase();
        if (forbiddenTags.has(tag)) {
          findings.push({ kind: "tag", sel, tag });
        }
        for (const attr of Array.from(el.attributes)) {
          const name = attr.name.toLowerCase();
          if (name.startsWith("on")) {
            findings.push({ kind: "event_attr", sel, tag, attr: attr.name });
          }
          if (name === "style") {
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


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run_cli(
    data_dir: Path,
    args: list[str],
    *,
    input_text: str | None = None,
    check: bool = True,
) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(
        [str(BIN), "--data-dir", str(data_dir), *args],
        input=input_text,
        text=True,
        capture_output=True,
        check=False,
    )
    if check and proc.returncode != 0:
        raise RuntimeError(f"CLI failed ({proc.returncode}): {args}\nstdout={proc.stdout}\nstderr={proc.stderr}")
    return proc


def run_pty_cmd(
    data_dir: Path,
    args: list[str],
    prompts_and_answers: list[tuple[str, str]],
    env_extra: dict[str, str] | None = None,
    timeout_s: float = 25.0,
) -> tuple[int, str]:
    master_fd, slave_fd = pty.openpty()
    env = os.environ.copy()
    if env_extra:
        env.update(env_extra)
    proc = subprocess.Popen(
        [str(BIN), "--data-dir", str(data_dir), *args],
        stdin=slave_fd,
        stdout=slave_fd,
        stderr=slave_fd,
        start_new_session=True,
        close_fds=True,
        env=env,
    )
    os.close(slave_fd)
    buf = b""
    idx = 0
    deadline = time.monotonic() + timeout_s
    try:
        while time.monotonic() < deadline:
            r, _, _ = select.select([master_fd], [], [], 0.1)
            if master_fd in r:
                try:
                    chunk = os.read(master_fd, 4096)
                except OSError:
                    break
                if not chunk:
                    break
                buf += chunk
                decoded = buf.decode("utf-8", errors="replace")
                while idx < len(prompts_and_answers):
                    needle, answer = prompts_and_answers[idx]
                    if needle in decoded:
                        time.sleep(0.05)
                        os.write(master_fd, (answer + "\n").encode("utf-8"))
                        idx += 1
                    else:
                        break
            if proc.poll() is not None:
                while True:
                    r2, _, _ = select.select([master_fd], [], [], 0.05)
                    if master_fd not in r2:
                        break
                    try:
                        c2 = os.read(master_fd, 4096)
                    except OSError:
                        break
                    if not c2:
                        break
                    buf += c2
                break
        rc = proc.wait(timeout=5)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)
        try:
            os.close(master_fd)
        except OSError:
            pass
    return rc, buf.decode("utf-8", errors="replace")


def wait_for_wrangler(url: str, proc: subprocess.Popen[str], timeout_s: float = 30.0) -> None:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            out, err = proc.communicate()
            raise RuntimeError(f"wrangler dev exited early ({proc.returncode}):\n{out}\n{err}")
        try:
            with urllib.request.urlopen(url, timeout=1.5) as resp:
                if resp.status == 200:
                    return
        except Exception:
            time.sleep(0.25)
    raise RuntimeError(f"timed out waiting for wrangler dev at {url}")


def add_block(data_dir: Path, content: str, lang: str, buf: str = "scratch") -> str:
    proc = run_cli(data_dir, ["--json", "add", "--buf", buf, "--lang", lang], input_text=content)
    return json.loads(proc.stdout)["data"]["block_id"]


def check_non_loopback_request(url: str) -> bool:
    if url.startswith(("data:", "blob:", "about:")):
        return False
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme in {"http", "https", "ws", "wss"}:
        return (parsed.hostname or "").lower() not in LOOPBACK_HOSTS
    return False


def assert_png_bytes(raw: list[int], label: str) -> None:
    assert raw[:8] == PNG_MAGIC, f"{label}: invalid PNG magic bytes: {raw[:8]}"
    assert len(raw) > 500, f"{label}: PNG unexpectedly tiny ({len(raw)} bytes)"


def main() -> None:
    assert BIN.exists(), f"mynote binary missing at {BIN}"
    assert XSS_FIXTURE.exists(), f"XSS fixture missing at {XSS_FIXTURE}"
    assert (ROOT / "web" / "dist-pwa" / "index.html").exists(), "web/dist-pwa missing; run `pnpm --dir web build:pwa`"
    wrangler_bin = CLOUD_DIR / "node_modules" / ".bin" / "wrangler"
    assert wrangler_bin.exists(), f"wrangler missing at {wrangler_bin}"

    raw_vectors = json.loads(XSS_FIXTURE.read_text(encoding="utf-8"))
    port = pick_free_port()
    base_url = f"http://127.0.0.1:{port}"
    boot_token = "e2e-m3-pwa-bootstrap-token"
    tmp_desktop = Path(tempfile.mkdtemp(prefix="mynote-m3-pwa-desk-"))
    tmp_wrangler = Path(tempfile.mkdtemp(prefix="mynote-m3-pwa-cf-"))

    wrangler = subprocess.Popen(
        [
            str(wrangler_bin),
            "dev",
            "--local",
            "--ip",
            "127.0.0.1",
            "--port",
            str(port),
            "--persist-to",
            str(tmp_wrangler),
            "--var",
            f"BOOTSTRAP_TOKEN:{boot_token}",
            "--show-interactive-dev-session=false",
        ],
        cwd=str(CLOUD_DIR),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        env={**os.environ, "CI": "1"},
    )
    try:
        wait_for_wrangler(base_url, wrangler)
        rc, out = run_pty_cmd(
            tmp_desktop,
            ["device", "bootstrap", "--url", base_url],
            [],
            env_extra={"MYNOTE_BOOTSTRAP_TOKEN": boot_token},
        )
        assert rc == 0, f"desktop bootstrap failed ({rc}): {out}"

        md_canary = "PWA_M3_MD_CANARY_888111"
        mermaid_canary = "PWA_M3_MERMAID_CANARY_999222"

        pwa_md_body = "\n\n".join(
            [
                f"# Mobile M3 {md_canary}",
                "- [ ] Mobile unchecked task\n- [x] Mobile checked task",
                "| Engine | Mode |\n| --- | --- |\n| WebKit | ReadOnly |",
                *raw_vectors["markdown_xss"],
                *raw_vectors["external_images"],
            ]
        )
        md_blk_id = add_block(tmp_desktop, pwa_md_body, "markdown")
        mermaid_blk_id = add_block(
            tmp_desktop,
            f'flowchart LR\n  Phone["{mermaid_canary}"] --> Relay["Cloudflare"]',
            "mermaid",
        )
        mermaid_xss_ids = [add_block(tmp_desktop, vec, "mermaid") for vec in raw_vectors["mermaid_xss"]]

        push_out = run_cli(tmp_desktop, ["--json", "sync", "push"]).stdout
        assert json.loads(push_out)["ok"] is True

        rc, pair_out = run_pty_cmd(tmp_desktop, ["device", "add", "--name", "iPhoneWebKitM3", "--scope", "read"], [])
        assert rc == 0, f"device add failed ({rc}): {pair_out}"
        m = re.search(r"(mynote-pair:v1:[A-Za-z0-9_-]+)", pair_out)
        assert m, f"pairing code missing:\n{pair_out}"
        pair_code = m.group(1)

        with sync_playwright() as p:
            browser = p.webkit.launch()
            context = browser.new_context(viewport={"width": 390, "height": 844})
            page = context.new_page()
            page.add_init_script(INIT_HARNESS_JS)

            page_errors: list[str] = []
            outbound_urls: list[str] = []
            page.on("pageerror", lambda err: page_errors.append(str(err)))
            page.on("request", lambda req: outbound_urls.append(req.url) if check_non_loopback_request(req.url) else None)

            res = page.goto(base_url, wait_until="networkidle")
            assert res is not None and res.status == 200
            csp = res.headers.get("content-security-policy", "")
            assert "style-src 'self'" in csp and "'unsafe-inline'" not in csp, f"Weak PWA CSP: {csp}"
            assert "img-src 'self' data: blob:" in csp, f"Missing data:/blob: img-src in PWA CSP: {csp}"

            page.wait_for_selector('[data-testid="pwa-pair-input"]', timeout=15000)
            page.fill('[data-testid="pwa-pair-input"]', pair_code)
            page.click('[data-testid="pwa-pair-submit"]')

            page.wait_for_selector(f'[data-block-id="{md_blk_id}"][data-view-mode="preview"] .md-preview', timeout=20000)
            page.wait_for_selector(
                f'[data-block-id="{mermaid_blk_id}"][data-view-mode="preview"] .diagram-viewport svg',
                timeout=20000,
            )
            for mx_id in mermaid_xss_ids:
                page.wait_for_function(
                    f"""() => {{
                        const card = document.querySelector('[data-block-id="{mx_id}"]');
                        return card && (
                            card.querySelector('.diagram-viewport svg') !== null ||
                            card.querySelector('.diagram-syntax-hint:not(.hidden)') !== null
                        );
                    }}""",
                    timeout=15000,
                )
            time.sleep(0.5)

            cb_states = page.evaluate(
                f"""() => Array.from(document.querySelectorAll('[data-block-id="{md_blk_id}"] .md-preview input[type="checkbox"]'))
                    .map(el => ({{ disabled: el.disabled, checked: el.checked }}))"""
            )
            assert len(cb_states) >= 2, f"Expected >= 2 checkboxes in PWA preview, got {cb_states}"
            assert all(st["disabled"] for st in cb_states), f"Mobile PWA checkboxes MUST be disabled: {cb_states}"

            page.click(f'[data-testid="pwa-toggle-mode-{md_blk_id}"]')
            page.wait_for_selector(f'[data-block-id="{md_blk_id}"][data-view-mode="source"] pre.ro-pre', timeout=5000)
            page.click(f'[data-testid="pwa-toggle-mode-{md_blk_id}"]')
            page.wait_for_selector(f'[data-block-id="{md_blk_id}"][data-view-mode="preview"] .md-preview', timeout=5000)

            assert not page.evaluate("() => Boolean(window.__xssExecuted)"), "SEC-06 VIOLATION in Mobile WebKit PWA!"
            dom_findings = page.evaluate(DOM_SEC06_AUDIT_JS, [".md-preview", ".diagram-viewport"])
            assert len(dom_findings) == 0, f"SEC-06 Mobile WebKit DOM VIOLATIONS: {dom_findings}"
            assert len(outbound_urls) == 0, f"SEC-06 Mobile WebKit EXFILTRATION: {outbound_urls}"

            page.evaluate("() => { window.__clipboardWrites = []; }")
            mermaid_card = page.locator(f'[data-block-id="{mermaid_blk_id}"]')
            mermaid_card.locator(".diagram-copy-trigger").click()
            mermaid_card.locator(".diagram-copy-png").click()
            page.wait_for_function(
                """() => window.__clipboardWrites.some(w => w.kind === 'write' && w.items.some(it => 'image/png' in it))""",
                timeout=10000,
            )
            pwa_png_bytes = page.evaluate(
                """() => {
                    const hit = window.__clipboardWrites.find(w => w.kind === 'write' && w.items.some(it => 'image/png' in it));
                    return hit.items.find(it => 'image/png' in it)['image/png'];
                }"""
            )
            assert_png_bytes(pwa_png_bytes, "Mobile WebKit PWA Copy PNG")

            csp_violations = page.evaluate("() => window.__cspViolations || []")
            assert len(csp_violations) == 0, f"Mobile WebKit PWA CSP VIOLATIONS: {csp_violations}"

            audit = page.evaluate(
                """async () => {
                    const ls = Object.entries(localStorage);
                    const ss = Object.entries(sessionStorage);
                    const cacheEntries = [];
                    if ('caches' in window) {
                        for (const name of await caches.keys()) {
                            const c = await caches.open(name);
                            for (const req of await c.keys()) {
                                const resp = await c.match(req);
                                const body = resp ? await resp.clone().text().catch(() => '') : '';
                                cacheEntries.push({ cache: name, url: req.url, body });
                            }
                        }
                    }
                    const db = await new Promise((resolve, reject) => {
                        const r = indexedDB.open('mynote_pwa_v1');
                        r.onsuccess = () => resolve(r.result);
                        r.onerror = () => reject(r.error);
                    });
                    const storeNames = [...db.objectStoreNames].sort();
                    const encodeVal = (v) => {
                        if (v instanceof CryptoKey) return { __cryptoKey: true, extractable: v.extractable };
                        if (v instanceof ArrayBuffer) return { __utf8: new TextDecoder().decode(new Uint8Array(v)) };
                        if (ArrayBuffer.isView(v)) return { __utf8: new TextDecoder().decode(new Uint8Array(v.buffer, v.byteOffset, v.byteLength)) };
                        if (Array.isArray(v)) {
                            if (v.length > 0 && v.every(x => typeof x === 'number' && x >= 0 && x <= 255)) {
                                return { __numUtf8: new TextDecoder().decode(new Uint8Array(v)) };
                            }
                            return v.map(encodeVal);
                        }
                        if (v && typeof v === 'object') {
                            const out = {};
                            for (const [k, val] of Object.entries(v)) out[k] = encodeVal(val);
                            return out;
                        }
                        return v;
                    };
                    const stores = {};
                    let wrapKeyExtractable = null;
                    for (const name of storeNames) {
                        const tx = db.transaction(name, 'readonly');
                        const st = tx.objectStore(name);
                        const keys = await new Promise((res, rej) => { const r = st.getAllKeys(); r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); });
                        const vals = await new Promise((res, rej) => { const r = st.getAll(); r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); });
                        stores[name] = keys.map((k, i) => {
                            if (name === 'device_keystore' && k === 'device_wrap_key' && vals[i] instanceof CryptoKey) {
                                wrapKeyExtractable = vals[i].extractable;
                            }
                            return { key: k, value: encodeVal(vals[i]) };
                        });
                    }
                    db.close();
                    return { ls, ss, cacheEntries, storeNames, wrapKeyExtractable, stores };
                }"""
            )
            expected_stores = sorted(["device_keystore", "meta", "buffers", "blocks", "block_keys", "vault_header", "clip_items"])
            assert audit["storeNames"] == expected_stores, f"Unexpected IDB stores: {audit['storeNames']}"
            assert audit["wrapKeyExtractable"] is False, "SEC-08 VIOLATION: extractable wrap key!"
            assert len(audit["ls"]) == 0 and len(audit["ss"]) == 0, "SEC-08 VIOLATION: LS/SS non-empty!"
            for ce in audit["cacheEntries"]:
                assert "/v1/" not in ce["url"], f"SEC-08 VIOLATION: /v1/ cached: {ce['url']}"
            full_dump = json.dumps(audit)
            for canary in (md_canary, mermaid_canary):
                assert canary not in full_dump, f"SEC-08 FORENSIC VIOLATION: '{canary}' found in WebKit storage!"

            assert len(page_errors) == 0, f"Unexpected WebKit PWA page errors: {page_errors}"
            print(
                f"[m3:webkit-pwa] PASS (Preview default + Source toggle + disabled checkboxes + Copy PNG {len(pwa_png_bytes)}B + SEC-06 + SEC-08)"
            )
            browser.close()
    finally:
        wrangler.terminate()
        try:
            wrangler.wait(timeout=5)
        except subprocess.TimeoutExpired:
            wrangler.kill()
        shutil.rmtree(tmp_desktop, ignore_errors=True)
        shutil.rmtree(tmp_wrangler, ignore_errors=True)


if __name__ == "__main__":
    main()
