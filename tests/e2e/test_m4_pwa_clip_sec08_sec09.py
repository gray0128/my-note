#!/usr/bin/env python3
"""
M4 Mobile Read-Only PWA Clipboard WebKit E2E Gate (SEC-08 ext + SEC-09 + clip-write isolation).

Runs against REAL `wrangler dev --local` (`web/dist-pwa`), headless `mynote` CLI,
real `deploy/ios-shortcuts/mynote-clip-push.js` crypto, and Playwright WebKit:
1. Seeds a desktop note, text clip, and 20x20 PNG clip via headless CLI and syncs.
2. Pairs Mobile PWA WebKit with `read+clip`:
   - Notes tab strictly read-only & zero overflow (EN & zh-CN).
   - Clipboard tab receives desktop text & PNG decrypted in RAM & zero overflow (EN & zh-CN).
   - Sends text & PNG from PWA; rejects crafted `image/svg+xml` with 0 upload.
   - Verifies desktop receives both via `mynote clip pull` + `clip history`.
   - Verifies Android `share_target` handoff consumes and deletes `mynote-share-handoff` cache.
   - Runs 7-store SEC-08 forensic storage audit (non-extractable CryptoKey, 0 plaintext canaries).
3. Verifies `clip-write` token isolation (`GET /v1/clip` & `GET /v1/sync/pull` -> 403 `TOKEN_SCOPE_FORBIDDEN`,
   `POST /v1/clip` -> 200 + desktop decrypts).
"""

from __future__ import annotations

import json
import os
import pty
import re
import select
import shutil
import socket
import struct
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import zlib
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
CLOUD_DIR = ROOT / "cloud-cf"
SCRIPTABLE_JS = ROOT / "deploy" / "ios-shortcuts" / "mynote-clip-push.js"


def resolve_mynote_bin() -> Path:
    if env_bin := os.environ.get("MYNOTE_BIN"):
        return Path(env_bin)
    if target_dir := os.environ.get("CARGO_TARGET_DIR"):
        cand = Path(target_dir) / "debug" / "mynote"
        if cand.exists():
            return cand
    return ROOT / "target" / "debug" / "mynote"


BIN = resolve_mynote_bin()

GEOMETRY_AUDIT_JS = """() => {
  const docEl = document.documentElement;
  const scrollWidth = docEl.scrollWidth;
  const innerWidth = window.innerWidth;
  const srLeaks = [];
  for (const el of document.querySelectorAll('.sr-only')) {
    const cs = window.getComputedStyle(el);
    if (cs.display === 'none') continue;
    if (el.offsetParent === document.body) {
      srLeaks.push(el.textContent?.trim() || el.tagName);
    }
  }
  return { scrollWidth, innerWidth, overflowPx: scrollWidth - innerWidth, srLeaks };
}"""

INIT_AUDIT_HOOKS_JS = """(() => {
  window.__cspViolations = [];
  window.addEventListener('securitypolicyviolation', (e) => {
    window.__cspViolations.push({ directive: e.violatedDirective, blocked: e.blockedURI });
  });
})();"""


def make_valid_png(width: int, height: int, r: int, g: int, b: int) -> bytes:
    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    raw_rows = bytearray()
    for y in range(height):
        raw_rows.append(0)
        for x in range(width):
            raw_rows.extend(((r + x * 5) & 0xFF, (g + y * 7) & 0xFF, b & 0xFF, 255))
    idat = zlib.compress(bytes(raw_rows), level=6)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", idat)
        + chunk(b"IEND", b"")
    )


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run_cli(
    data_dir: Path,
    args: list[str],
    *,
    env_extra: dict[str, str] | None = None,
    check: bool = True,
) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    if env_extra:
        env.update(env_extra)
    proc = subprocess.run(
        [str(BIN), "--data-dir", str(data_dir), *args],
        text=True,
        capture_output=True,
        env=env,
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


def assert_geometry(page, label: str) -> None:
    g = page.evaluate(GEOMETRY_AUDIT_JS)
    assert g["overflowPx"] <= 0, (
        f"[{label}] horizontal viewport overflow: scrollWidth={g['scrollWidth']} > innerWidth={g['innerWidth']}"
    )
    assert g["srLeaks"] == [], f"[{label}] .sr-only leaked to document.body: {g['srLeaks']}"


def wait_for_desktop_clip_history(
    data_dir: Path,
    env_extra: dict[str, str],
    predicate,
    description: str,
    timeout_s: float = 20.0,
) -> list[dict]:
    deadline = time.monotonic() + timeout_s
    last_items: list[dict] = []
    while time.monotonic() < deadline:
        run_cli(data_dir, ["--json", "clip", "pull"], env_extra=env_extra, check=False)
        proc = run_cli(data_dir, ["--json", "clip", "history", "--limit", "50"], env_extra=env_extra)
        last_items = json.loads(proc.stdout)["data"]
        if predicate(last_items):
            return last_items
        time.sleep(0.3)
    raise AssertionError(f"timed out waiting for desktop clip history condition ({description}); got: {last_items}")


def http_json_request(
    method: str,
    url: str,
    *,
    headers: dict[str, str] | None = None,
    body: dict | None = None,
) -> tuple[int, dict]:
    data = json.dumps(body).encode("utf-8") if body is not None else None
    hdrs = {"X-Mynote-Protocol": "1"}
    if body is not None:
        hdrs["Content-Type"] = "application/json"
    if headers:
        hdrs.update(headers)
    req = urllib.request.Request(url, data=data, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            return resp.status, json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as err:
        return err.code, json.loads(err.read().decode("utf-8"))


def verify_clip_write_token_isolation(
    tmp_desktop: Path,
    base_url: str,
    env_extra: dict[str, str],
) -> None:
    rc, pair_out = run_pty_cmd(
        tmp_desktop,
        ["device", "add", "--name", "ShortcutsTest", "--scope", "clip-write"],
        [],
        env_extra=env_extra,
    )
    assert rc == 0, f"clip-write device add failed ({rc}): {pair_out}"
    m = re.search(r"(mynote-pair:v1:[A-Za-z0-9_-]+)", pair_out)
    assert m, f"could not extract clip-write pairing code from:\n{pair_out}"
    pair_code = m.group(1)

    node_script = """
    const clipPush = require(process.argv[1]);
    const pairCode = process.argv[2];
    const canary = process.argv[3];
    (async () => {
      const parsed = clipPush.parsePairingCode(pairCode);
      const claimResp = await fetch(parsed.sync_url + '/v1/devices/pair-claim', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-Mynote-Protocol': '1' },
        body: JSON.stringify({ pair_id: parsed.pair_id }),
      });
      const claimJson = await claimResp.json();
      if (!claimResp.ok || !claimJson.ok) throw new Error('pair-claim failed: ' + JSON.stringify(claimJson));
      if (claimJson.scope !== 'clip-write') throw new Error('expected clip-write scope, got ' + claimJson.scope);
      const ct = clipPush.base64ToBytes(claimJson.ciphertext_b64);
      const creds = clipPush.decryptPairingTicket(parsed.pair_id, parsed.k_pair_b64u, ct);
      if (!creds.device_token || !creds.clip_kid || !creds.clip_key_b64) {
        throw new Error('missing clip-write ticket fields: ' + JSON.stringify(creds));
      }
      const upload = clipPush.prepareClipUpload({
        clipKey: clipPush.base64ToBytes(creds.clip_key_b64),
        clipKid: creds.clip_kid,
        deviceId: creds.device_id,
        kind: 'text',
        mime: 'text/plain',
        text: canary,
        ephemeral: false,
      });
      console.log(JSON.stringify({
        device_id: creds.device_id,
        device_token: creds.device_token,
        upload_body: upload.jsonBody,
      }));
    })().catch((e) => { console.error(e); process.exit(1); });
    """
    shortcuts_canary = "SHORTCUTS_CLIP_WRITE_CANARY_555"
    res = subprocess.run(
        ["node", "-e", node_script, str(SCRIPTABLE_JS), pair_code, shortcuts_canary],
        text=True,
        capture_output=True,
        check=True,
        timeout=20,
    )
    claimed = json.loads(res.stdout)
    auth_hdr = {"Authorization": f"Bearer {claimed['device_token']}"}

    st_clip_get, body_clip_get = http_json_request("GET", f"{base_url}/v1/clip", headers=auth_hdr)
    assert st_clip_get == 403 and body_clip_get.get("error", {}).get("code") == "TOKEN_SCOPE_FORBIDDEN", (
        f"Expected 403 TOKEN_SCOPE_FORBIDDEN on GET /v1/clip, got {st_clip_get}: {body_clip_get}"
    )

    st_pull_get, body_pull_get = http_json_request("GET", f"{base_url}/v1/sync/pull?since_seq=0", headers=auth_hdr)
    assert st_pull_get == 403 and body_pull_get.get("error", {}).get("code") == "TOKEN_SCOPE_FORBIDDEN", (
        f"Expected 403 TOKEN_SCOPE_FORBIDDEN on GET /v1/sync/pull, got {st_pull_get}: {body_pull_get}"
    )

    st_clip_post, body_clip_post = http_json_request(
        "POST",
        f"{base_url}/v1/clip",
        headers=auth_hdr,
        body=claimed["upload_body"],
    )
    assert st_clip_post == 200 and body_clip_post.get("ok") is True, (
        f"Expected 200 ok for clip-write POST /v1/clip, got {st_clip_post}: {body_clip_post}"
    )

    wait_for_desktop_clip_history(
        tmp_desktop,
        env_extra,
        lambda items: any(
            it.get("device_id") == claimed["device_id"]
            and shortcuts_canary in (it.get("text_preview") or "")
            for it in items
        ),
        "Desktop receives & decrypts Shortcuts clip-write item",
    )
    print("[m4-pwa] clip-write token isolation (GET -> 403 TOKEN_SCOPE_FORBIDDEN, POST -> 200 + Desktop decrypt): PASS")


def main() -> None:
    assert BIN.exists(), f"mynote binary missing at {BIN}"
    assert (ROOT / "web" / "dist-pwa" / "index.html").exists(), "web/dist-pwa missing; run `pnpm --dir web build:pwa`"
    assert SCRIPTABLE_JS.exists(), f"Scriptable script missing at {SCRIPTABLE_JS}"
    wrangler_bin = CLOUD_DIR / "node_modules" / ".bin" / "wrangler"
    assert wrangler_bin.exists(), f"wrangler missing at {wrangler_bin}"

    port = pick_free_port()
    base_url = f"http://127.0.0.1:{port}"
    boot_token = "e2e-m4-pwa-bootstrap-token"
    tmp_desktop = Path(tempfile.mkdtemp(prefix="mynote-m4-pwa-desk-"))
    tmp_wrangler = Path(tempfile.mkdtemp(prefix="mynote-m4-pwa-cf-"))
    env_extra = {
        "MYNOTE_KEYCHAIN": "file",
        "MYNOTE_NO_NOTIFY": "1",
        "MYNOTE_DISABLE_CLIP_WATCH": "1",
    }

    note_seed_canary = "M4_PWA_NOTE_SEED_CANARY_101"
    desktop_clip_text = "DESKTOP_CLIP_TEXT_CANARY_202"
    pwa_clip_text = "PWA_CLIP_TEXT_CANARY_999"
    share_handoff_canary = "SHARE_HANDOFF_CANARY_777"
    desktop_png = make_valid_png(16, 16, 20, 120, 220)
    pwa_png = make_valid_png(20, 20, 220, 60, 100)
    evil_svg = b'<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"></svg>'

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
            env_extra={**env_extra, "MYNOTE_BOOTSTRAP_TOKEN": boot_token},
        )
        assert rc == 0, f"desktop bootstrap failed ({rc}): {out}"

        png_path = tmp_desktop / "seed.png"
        png_path.write_bytes(desktop_png)
        run_cli(tmp_desktop, ["add", note_seed_canary], env_extra=env_extra)
        run_cli(tmp_desktop, ["clip", "push", "--text", desktop_clip_text], env_extra=env_extra)
        run_cli(tmp_desktop, ["clip", "push", "--file", str(png_path)], env_extra=env_extra)
        run_cli(tmp_desktop, ["sync", "push"], env_extra=env_extra)

        rc, pair_out = run_pty_cmd(
            tmp_desktop,
            ["device", "add", "--name", "iPhoneClip", "--scope", "read+clip"],
            [],
            env_extra=env_extra,
        )
        assert rc == 0, f"read+clip device add failed ({rc}): {pair_out}"
        m = re.search(r"(mynote-pair:v1:[A-Za-z0-9_-]+)", pair_out)
        assert m, f"could not extract read+clip pairing code from:\n{pair_out}"
        pwa_pair_code = m.group(1)

        with sync_playwright() as p:
            webkit = p.webkit.launch()
            m_ctx = webkit.new_context(viewport={"width": 390, "height": 844}, locale="en-US")
            m_page = m_ctx.new_page()
            m_errors: list[str] = []
            m_page.on("pageerror", lambda err: m_errors.append(f"pageerror: {err}"))
            m_page.on(
                "console",
                lambda msg: m_errors.append(f"console.error: {msg.text}")
                if msg.type == "error" and "status of 404" not in msg.text and "Failed to load resource" not in msg.text
                else None,
            )
            m_page.add_init_script(INIT_AUDIT_HOOKS_JS)

            res = m_page.goto(base_url, wait_until="networkidle")
            assert res is not None and res.status == 200
            csp = res.headers.get("content-security-policy", "")
            assert "default-src 'none'" in csp and "script-src 'self' 'wasm-unsafe-eval'" in csp

            m_page.wait_for_selector('[data-testid="pwa-pair-input"]', timeout=15000)
            m_page.fill('[data-testid="pwa-pair-input"]', pwa_pair_code)
            m_page.click('[data-testid="pwa-pair-submit"]')

            m_page.wait_for_function(
                f"() => document.body.innerText.includes('{note_seed_canary}')",
                timeout=20000,
            )
            editable_notes = m_page.evaluate(
                "() => document.querySelectorAll('.ro-block textarea, .ro-block [contenteditable]').length"
            )
            assert editable_notes == 0, f"PWA Notes tab must be strictly read-only, found {editable_notes}"
            assert_geometry(m_page, "pwa-390-notes-en")
            m_page.click('[data-testid="pwa-lang-opt-zh-CN"]')
            assert_geometry(m_page, "pwa-390-notes-zh")
            m_page.click('[data-testid="pwa-lang-opt-en"]')

            m_page.click('[data-testid="pwa-tab-clip"]')
            m_page.wait_for_selector('[data-testid="pwa-clip-view"]', timeout=10000)
            m_page.wait_for_function(
                f"""() => {{
                    const list = document.querySelector('[data-testid="pwa-clip-list"]');
                    const img = list?.querySelector('img.pwa-clip-thumb-img');
                    return Boolean(list && list.innerText.includes('{desktop_clip_text}') && img && img.src.startsWith('data:image/'));
                }}""",
                timeout=20000,
            )
            assert_geometry(m_page, "pwa-390-clip-en")
            m_page.click('[data-testid="pwa-lang-opt-zh-CN"]')
            assert_geometry(m_page, "pwa-390-clip-zh")
            m_page.click('[data-testid="pwa-lang-opt-en"]')

            m_page.fill('[data-testid="pwa-clip-textarea"]', pwa_clip_text)
            with m_page.expect_response(lambda r: r.url.endswith("/v1/clip") and r.request.method == "POST" and r.status == 200):
                m_page.click('[data-testid="pwa-clip-send"]')
            m_page.wait_for_function(
                f"() => document.querySelector('[data-testid=\"pwa-clip-list\"]')?.innerText?.includes('{pwa_clip_text}')",
                timeout=10000,
            )

            with m_page.expect_response(lambda r: "/v1/clip/blob" in r.url and r.request.method == "PUT" and r.status == 200):
                m_page.set_input_files(
                    '[data-testid="pwa-clip-file"]',
                    {"name": "mobile.png", "mimeType": "image/png", "buffer": pwa_png},
                )
            m_page.wait_for_function(
                "() => document.querySelectorAll('[data-testid=\"pwa-clip-list\"] img.pwa-clip-thumb-img').length >= 2",
                timeout=15000,
            )

            pwa_svg_reqs: list[str] = []
            m_page.on(
                "request",
                lambda req: pwa_svg_reqs.append(req.url) if "/v1/clip/blob" in req.url and req.method == "PUT" else None,
            )
            m_page.set_input_files(
                '[data-testid="pwa-clip-file"]',
                {"name": "evil.svg", "mimeType": "image/svg+xml", "buffer": evil_svg},
            )
            m_page.wait_for_selector('[data-testid="pwa-clip-error"]:not(.hidden)', timeout=5000)
            assert pwa_svg_reqs == [], f"PWA must not upload SVG blob: {pwa_svg_reqs}"

            desk_items = wait_for_desktop_clip_history(
                tmp_desktop,
                env_extra,
                lambda items: (
                    any(pwa_clip_text in (it.get("text_preview") or "") for it in items)
                    and any(it.get("kind") == "image" and it.get("width") == 20 and it.get("height") == 20 for it in items)
                ),
                "Desktop receives PWA text canary and 20x20 PNG image",
            )
            assert len(desk_items) >= 4

            seeded = m_page.evaluate(
                """async (canary) => {
                    if (!('caches' in window)) return { supported: false };
                    const cache = await caches.open('mynote-share-handoff');
                    await cache.put(
                        '/__share-handoff/latest',
                        new Response(JSON.stringify({ kind: 'text', text: canary }), {
                            headers: {
                                'content-type': 'application/json; charset=utf-8',
                                'x-share-kind': 'text',
                            },
                        }),
                    );
                    return { supported: true, seeded: await caches.has('mynote-share-handoff') };
                }""",
                share_handoff_canary,
            )
            assert seeded.get("supported") is True and seeded.get("seeded") is True, (
                f"Expected CacheStorage available to seed share handoff: {seeded}"
            )

            m_page.goto(f"{base_url}/?clip_share=1", wait_until="networkidle")
            m_page.wait_for_function(
                f"() => document.querySelector('[data-testid=\"pwa-clip-list\"]')?.innerText?.includes('{share_handoff_canary}')",
                timeout=20000,
            )
            assert m_page.evaluate("async () => await caches.has('mynote-share-handoff')") is False, (
                "SEC-08 VIOLATION: transient 'mynote-share-handoff' cache still exists after consumption!"
            )

            wait_for_desktop_clip_history(
                tmp_desktop,
                env_extra,
                lambda items: any(share_handoff_canary in (it.get("text_preview") or "") for it in items),
                "Desktop receives Android share_target handoff canary",
            )

            audit = m_page.evaluate(
                """async () => {
                    const ls = Object.entries(localStorage);
                    const ss = Object.entries(sessionStorage);
                    const cacheNames = 'caches' in window ? await caches.keys() : [];
                    const cacheEntries = [];
                    if ('caches' in window) {
                        for (const name of cacheNames) {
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
                        if (v instanceof CryptoKey) {
                            return { __cryptoKey: true, type: v.type, extractable: v.extractable, algorithm: v.algorithm };
                        }
                        if (v instanceof ArrayBuffer) {
                            const u = new Uint8Array(v);
                            return { __bytesUtf8: new TextDecoder('utf-8', { fatal: false }).decode(u), __len: u.length };
                        }
                        if (ArrayBuffer.isView(v)) {
                            const u = new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
                            return { __bytesUtf8: new TextDecoder('utf-8', { fatal: false }).decode(u), __len: u.length };
                        }
                        if (Array.isArray(v)) {
                            const allBytes = v.length > 0 && v.every(x => typeof x === 'number' && x >= 0 && x <= 255);
                            if (allBytes) {
                                return { __numBytesUtf8: new TextDecoder('utf-8', { fatal: false }).decode(new Uint8Array(v)), __len: v.length };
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
                    return { ls, ss, cacheNames, cacheEntries, storeNames, wrapKeyExtractable, stores };
                }"""
            )
            expected_stores = sorted(
                ["block_keys", "blocks", "buffers", "clip_items", "device_keystore", "meta", "vault_header"]
            )
            assert audit["storeNames"] == expected_stores, (
                f"Expected exact 7 IDB stores {expected_stores}, got {audit['storeNames']}"
            )
            assert audit["wrapKeyExtractable"] is False
            allowed_ls_keys = {"mynote.locale", "mynote.theme"}
            unexpected_ls = [(k, v) for k, v in audit["ls"] if k not in allowed_ls_keys]
            assert unexpected_ls == [], f"SEC-08 VIOLATION: unexpected localStorage entries: {unexpected_ls}"
            assert len(audit["ss"]) == 0
            assert "mynote-share-handoff" not in audit["cacheNames"]
            for ce in audit["cacheEntries"]:
                assert "/v1/" not in ce["url"], f"SEC-08 VIOLATION: /v1/ API cached: {ce['url']}"
            assert len(audit["stores"]["clip_items"]) >= 5
            full_dump = json.dumps(audit)
            for canary in (pwa_clip_text, share_handoff_canary, desktop_clip_text, note_seed_canary):
                assert canary not in full_dump, f"SEC-08 FORENSIC VIOLATION: '{canary}' found in WebKit storage!"
            assert m_page.evaluate("() => window.__cspViolations || []") == []
            assert m_errors == [], f"Mobile PWA WebKit errors: {m_errors}"
            m_ctx.close()
            webkit.close()
            print("[m4-pwa] Mobile PWA WebKit audit (read+clip, text+PNG sync, SVG reject, share_target wipe, 7-store SEC-08): PASS")

        verify_clip_write_token_isolation(tmp_desktop, base_url, env_extra)
        print("ALL M4 MOBILE PWA WEBKIT + SEC-08 / SEC-09 E2E AUDITS PASSED!")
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
