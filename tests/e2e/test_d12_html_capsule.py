#!/usr/bin/env python3
"""
D12 Slice 3 E2E Audit: `html-capsule` Offline Brief & WebCrypto Capsule over `file://`
in Real Headless Chromium and WebKit (`docs/official-plugins-spec.md` §3.7 & §4.3).
"""

from __future__ import annotations

import json
import os
import runpy
import shutil
import subprocess
import tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
BIN = Path(os.environ.get("MYNOTE_BIN", str(ROOT / "target" / "debug" / "mynote")))
PLUGIN_SRC = ROOT / "plugins" / "html-capsule"

INIT_XSS_GUARD_JS = """(() => {
  window.__xssExecuted = false;
  const trip = () => { window.__xssExecuted = true; };
  try { window.alert = trip; } catch {}
  try { window.confirm = trip; } catch {}
  try { window.prompt = trip; } catch {}
  window.__cspViolations = [];
  document.addEventListener("securitypolicyviolation", (e) => {
    window.__cspViolations.push({
      directive: e.violatedDirective,
      blocked: e.blockedURI,
    });
  });
})();"""


def run_mynote(
    data_dir: Path,
    plugins_dir: Path,
    args: list[str],
    stdin_text: str | None = None,
) -> subprocess.CompletedProcess[str]:
    home = data_dir / "home"
    xdg = data_dir / "xdg"
    home.mkdir(parents=True, exist_ok=True)
    xdg.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ)
    env.update(
        {
            "MYNOTE_DATA_DIR": str(data_dir),
            "MYNOTE_PLUGINS_DIR": str(plugins_dir),
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(xdg),
            "NO_PROXY": "*",
        }
    )
    return subprocess.run(
        [str(BIN), *args],
        input=stdin_text,
        text=True,
        encoding="utf-8",
        capture_output=True,
        env=env,
        check=False,
    )


def build_raw_script_capsule_for_sandbox_proof(out_path: Path, passphrase: str) -> None:
    mod = runpy.run_path(str(PLUGIN_SRC / "main.py"))
    import base64
    import hashlib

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
    dk = hashlib.pbkdf2_hmac("sha256", passphrase.encode("utf-8"), salt, iterations, dklen=32)
    ct = mod["aes256_gcm_encrypt"](dk, iv, hostile_inner_html, mod["CAPSULE_AAD"])

    valid_capsule = mod["build_encrypted_capsule_html"](
        content="placeholder",
        lang="markdown",
        theme="auto",
        include_shred_banner=True,
        passphrase=passphrase,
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
    patched = (
        valid_capsule[:old_start]
        + f'<script id="capsule-payload" type="application/json">{tampered_env}'
        + valid_capsule[old_end:]
    )
    out_path.write_text(patched, encoding="utf-8")


def verify_browser(
    p: object,
    browser_name: str,
    brief_path: Path,
    capsule_path: Path,
    sandbox_capsule_path: Path,
    passphrase: str,
    sentinel: str,
) -> None:
    browser_type = getattr(p, browser_name)
    browser = browser_type.launch(headless=True)
    try:
        context = browser.new_context()
        context.add_init_script(INIT_XSS_GUARD_JS)

        brief_page = context.new_page()
        brief_requests: list[str] = []
        brief_page_errors: list[str] = []
        brief_page.on("request", lambda req: brief_requests.append(req.url))
        brief_page.on("pageerror", lambda err: brief_page_errors.append(str(err)))

        brief_page.goto(brief_path.as_uri(), wait_until="load")
        non_file_brief = [u for u in brief_requests if not u.startswith("file://")]
        assert non_file_brief == [], f"[{browser_name}] offline brief made external requests: {non_file_brief}"
        assert brief_page_errors == [], f"[{browser_name}] offline brief pageerror: {brief_page_errors}"
        assert brief_page.evaluate("() => window.__xssExecuted") is False
        assert brief_page.evaluate("() => window.__cspViolations") == []
        assert brief_page.evaluate("() => document.querySelectorAll('script, iframe, svg, img').length") == 0
        body_txt = brief_page.locator("article.brief-body").inner_text()
        assert sentinel in body_txt
        assert "<script>window.__xssExecuted = true" in body_txt
        brief_page.close()

        cap_page = context.new_page()
        cap_requests: list[str] = []
        cap_page_errors: list[str] = []
        cap_page.on("request", lambda req: cap_requests.append(req.url))
        cap_page.on("pageerror", lambda err: cap_page_errors.append(str(err)))

        cap_page.goto(capsule_path.as_uri(), wait_until="load")
        crypto_state = cap_page.evaluate(
            "() => ({ isSecure: window.isSecureContext, hasSubtle: Boolean(window.crypto && window.crypto.subtle) })"
        )
        assert crypto_state == {"isSecure": True, "hasSubtle": True}, f"[{browser_name}] {crypto_state}"
        assert cap_page.locator("#capsule-viewer-stage").is_hidden()

        cap_page.fill("#capsule-passphrase", "   ")
        cap_page.click("#capsule-unlock-btn")
        cap_page.wait_for_function("() => !document.getElementById('capsule-status').hidden")
        assert "non-empty passphrase" in cap_page.locator("#capsule-status").inner_text()
        assert cap_page.locator("#capsule-viewer-stage").is_hidden()

        cap_page.fill("#capsule-passphrase", "wrong-passphrase-attempt")
        cap_page.click("#capsule-unlock-btn")
        cap_page.wait_for_function(
            "() => !document.getElementById('capsule-status').hidden && "
            "document.getElementById('capsule-status').textContent.includes('Decryption failed')"
        )
        assert cap_page.locator("#capsule-viewer-stage").is_hidden()
        assert cap_page.evaluate("() => document.getElementById('capsule-frame').getAttribute('srcdoc')") is None

        cap_page.fill("#capsule-passphrase", passphrase)
        cap_page.click("#capsule-unlock-btn")
        cap_page.wait_for_function("() => !document.getElementById('capsule-viewer-stage').hidden")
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
        assert frame_attrs["sandbox"] == "", f"[{browser_name}] expected empty sandbox='', got {frame_attrs['sandbox']!r}"
        assert frame_attrs["referrerpolicy"] == "no-referrer"
        assert sentinel in frame_attrs["srcdoc"]
        assert "&lt;script&gt;window.__xssExecuted = true" in frame_attrs["srcdoc"]

        cap_page.frame_locator("#capsule-frame").locator("article.brief-body").wait_for(state="visible")
        rendered_inner = cap_page.frame_locator("#capsule-frame").locator("article.brief-body").inner_text()
        assert sentinel in rendered_inner

        assert cap_page.evaluate("() => window.__xssExecuted") is False
        assert cap_page.evaluate("() => window.__cspViolations") == []
        non_file_cap = [u for u in cap_requests if not u.startswith("file://")]
        assert non_file_cap == [], f"[{browser_name}] capsule made external requests: {non_file_cap}"
        assert cap_page_errors == [], f"[{browser_name}] capsule pageerror: {cap_page_errors}"
        cap_page.close()

        sbx_page = context.new_page()
        sbx_non_file_reqs: list[object] = []
        sbx_page.on(
            "request",
            lambda req: None if req.url.startswith("file://") else sbx_non_file_reqs.append(req),
        )
        sbx_page.goto(sandbox_capsule_path.as_uri(), wait_until="load")
        sbx_page.fill("#capsule-passphrase", passphrase)
        sbx_page.click("#capsule-unlock-btn")
        sbx_page.wait_for_function("() => !document.getElementById('capsule-viewer-stage').hidden")
        sbx_page.frame_locator("#capsule-frame").locator("h1").wait_for(state="visible")
        assert (
            sbx_page.frame_locator("#capsule-frame").locator("h1").inner_text()
            == "SANDBOX_DEFENSE_IN_DEPTH_OK"
        )
        assert sbx_page.evaluate("() => window.__xssExecuted") is False
        unblocked_sbx = [
            req.url
            for req in sbx_non_file_reqs
            if req.response() is not None or req.failure != "csp"
        ]
        assert unblocked_sbx == [], f"[{browser_name}] sandboxed iframe leaked unblocked request: {unblocked_sbx}"
        sbx_page.close()

        print(f"[PASS] html-capsule {browser_name}: file:// 0 network requests, wrong pass rejected, WebCrypto decrypted in <iframe sandbox=''>, 0 XSS")
    finally:
        browser.close()


def main() -> int:
    assert BIN.is_file(), f"mynote binary not found at {BIN}; run 'cargo build --bin mynote' first"
    tmp_root = Path(tempfile.mkdtemp(prefix="mn-e2e-capsule-"))
    try:
        data_dir = tmp_root / "data"
        plugins_dir = tmp_root / "plugins"
        export_dir = tmp_root / "exports"
        export_dir.mkdir(parents=True, exist_ok=True)
        dst_plugin = plugins_dir / "html-capsule"
        dst_plugin.mkdir(parents=True, exist_ok=True)
        for fname in ("plugin.toml", "main.py"):
            shutil.copy2(PLUGIN_SRC / fname, dst_plugin / fname)

        sentinel = "CAPSULE_PLAINTEXT_SENTINEL_2026_OK"
        passphrase = "Playwright-WebCrypto-Capsule-Pass!99"
        owasp_xss_md = (
            f"# Offline Security Capsule\n\n"
            f"Verified payload: `{sentinel}`.\n\n"
            f"<script>window.__xssExecuted = true; parent.__xssExecuted = true; alert('xss');</script>\n"
            f'<img src="https://evil.example/auto.png" onerror="window.__xssExecuted = true">\n'
            f'<svg onload="window.__xssExecuted = true"><foreignObject><iframe src="javascript:alert(1)"></iframe></foreignObject></svg>\n'
            f"![Tracker](https://evil.example/tracker.png)\n"
            f"[ClickJS](javascript:window.__xssExecuted=true)\n"
            f"[ClickData](data:text/html,<script>window.__xssExecuted=true</script>)\n"
        )

        r_add = run_mynote(data_dir, plugins_dir, ["add", "--lang", "markdown", "--json"], owasp_xss_md)
        assert r_add.returncode == 0, r_add.stderr
        block_id = json.loads(r_add.stdout)["data"]["block_id"]

        r_sec = run_mynote(
            data_dir,
            plugins_dir,
            ["ext", "config", "html-capsule", "--set-secret", "passphrase", "--json"],
            passphrase + "\n",
        )
        assert r_sec.returncode == 0, r_sec.stderr

        brief_path = export_dir / "brief.html"
        capsule_path = export_dir / "capsule.html"
        sandbox_capsule_path = export_dir / "sandbox_proof.html"

        r_brief = run_mynote(
            data_dir,
            plugins_dir,
            [
                "ext",
                "run",
                "html-capsule",
                "--command",
                "export-html",
                "--block",
                block_id,
                "--arg",
                f"out={brief_path}",
                "--json",
            ],
        )
        assert r_brief.returncode == 0, r_brief.stderr

        r_cap = run_mynote(
            data_dir,
            plugins_dir,
            [
                "ext",
                "run",
                "html-capsule",
                "--command",
                "export-capsule",
                "--block",
                block_id,
                "--arg",
                f"out={capsule_path}",
                "--json",
            ],
        )
        assert r_cap.returncode == 0, r_cap.stderr

        build_raw_script_capsule_for_sandbox_proof(sandbox_capsule_path, passphrase)

        with sync_playwright() as p:
            for browser_name in ("chromium", "webkit"):
                verify_browser(
                    p,
                    browser_name,
                    brief_path,
                    capsule_path,
                    sandbox_capsule_path,
                    passphrase,
                    sentinel,
                )

        run_mynote(data_dir, plugins_dir, ["ext", "config", "html-capsule", "--unset", "passphrase", "--json"])
        return 0
    finally:
        shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
