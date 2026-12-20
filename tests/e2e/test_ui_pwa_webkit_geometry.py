#!/usr/bin/env python3
"""
Prototype C Mobile WebKit PWA Geometry, Synced Buffer Order & Many-Notebook Picker E2E Gate.

Runs against REAL `wrangler dev --local` (`web/dist-pwa`), headless `mynote` CLI, and Playwright WebKit (390x844):
- Onboarding geometry & Scan QR button bounds in EN & zh-CN
- Long unbroken URL overflow stress test in Paired view (EN & zh-CN)
- Synced reordered buffer tabs (`mob-05` before `mob-01`) & >4 notebooks picker modal filter/switch
- Zero `console.error`, zero `pageerror`, zero `.sr-only` leaks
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
import urllib.request
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target" / "debug" / "mynote"
CLOUD_DIR = ROOT / "cloud-cf"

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


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run_cli(data_dir: Path, args: list[str]) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run([str(BIN), "--data-dir", str(data_dir), *args], text=True, capture_output=True, check=False)
    if proc.returncode != 0:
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


def assert_geometry_invariants(page, label: str) -> None:
    g = page.evaluate(GEOMETRY_AUDIT_JS)
    assert g["overflowPx"] <= 0, f"[{label}] horizontal overflow: {g}"
    assert g["srLeaks"] == [], f"[{label}] .sr-only leaks: {g}"


def main() -> None:
    assert BIN.exists(), f"mynote binary missing at {BIN}; run `cargo build --bin mynote` first"
    assert (ROOT / "web" / "dist-pwa" / "index.html").exists(), "web/dist-pwa missing; run `pnpm --dir web build:pwa`"
    wrangler_bin = CLOUD_DIR / "node_modules" / ".bin" / "wrangler"
    assert wrangler_bin.exists(), f"wrangler missing at {wrangler_bin}"

    port = pick_free_port()
    base_url = f"http://127.0.0.1:{port}"
    boot_token = "cdp-pwa-webkit-bootstrap-token"
    tmp_desk = Path(tempfile.mkdtemp(prefix="mynote-cdp-pwa-desk-"))
    tmp_cf = Path(tempfile.mkdtemp(prefix="mynote-cdp-pwa-cf-"))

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
            str(tmp_cf),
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
            tmp_desk,
            ["device", "bootstrap", "--url", base_url],
            [],
            env_extra={"MYNOTE_BOOTSTRAP_TOKEN": boot_token},
        )
        assert rc == 0, f"bootstrap failed ({rc}): {out}"

        long_unbroken = "https://example.com/" + ("very_long_segment_" * 8)
        run_cli(tmp_desk, ["--json", "add", f"Mobile overflow stress: {long_unbroken}"])
        for i in range(1, 6):
            run_cli(tmp_desk, ["--json", "buf", "create", f"mob-{i:02d}"])
        run_cli(tmp_desk, ["--json", "add", "--buf", "mob-05", "Synced mobile note in mob-05"])
        run_cli(tmp_desk, ["--json", "buf", "move", "mob-05", "--before", "mob-01"])
        assert json.loads(run_cli(tmp_desk, ["--json", "sync", "push"]).stdout)["ok"] is True

        rc, pair_out = run_pty_cmd(tmp_desk, ["device", "add", "--name", "iPhoneCDP", "--scope", "read"], [])
        assert rc == 0, f"device add failed ({rc}): {pair_out}"
        m = re.search(r"(mynote-pair:v1:[A-Za-z0-9_-]+)", pair_out)
        assert m, f"pairing code missing:\n{pair_out}"
        pair_code = m.group(1)

        with sync_playwright() as p:
            browser = p.webkit.launch()
            context = browser.new_context(viewport={"width": 390, "height": 844}, locale="en-US")
            page = context.new_page()

            console_errors: list[str] = []
            page_errors: list[str] = []
            page.on("console", lambda msg: console_errors.append(msg.text) if msg.type == "error" else None)
            page.on("pageerror", lambda err: page_errors.append(str(err)))

            page.goto(base_url, wait_until="networkidle")
            page.wait_for_selector('[data-testid="pwa-pair-input"]', timeout=15000)

            assert_geometry_invariants(page, "pwa-390-onboard-en")
            qr_box = page.locator('[data-testid="pwa-scan-qr-btn"]').bounding_box()
            assert qr_box is not None and qr_box["width"] >= 44 and qr_box["x"] >= 0 and (qr_box["x"] + qr_box["width"]) <= 390, (
                f"PWA Scan QR button clipped or undersized on 390px viewport: {qr_box}"
            )
            page.click('[data-testid="pwa-lang-opt-zh-CN"]')
            assert_geometry_invariants(page, "pwa-390-onboard-zh")
            page.click('[data-testid="pwa-lang-opt-en"]')

            page.fill('[data-testid="pwa-pair-input"]', pair_code)
            page.click('[data-testid="pwa-pair-submit"]')
            page.wait_for_function("() => document.body.innerText.includes('Mobile overflow stress:')", timeout=20000)

            pwa_tab_names = page.evaluate(
                "() => Array.from(document.querySelectorAll('.pwa-tabs .tab-btn')).map(el => el.textContent?.trim() || '')"
            )
            assert pwa_tab_names.index("mob-05") < pwa_tab_names.index("mob-01"), (
                f"Expected synced reordered mob-05 before mob-01 in PWA tabs, got {pwa_tab_names}"
            )
            page.wait_for_selector('[data-testid="pwa-buffers-picker-btn"]', timeout=5000)
            page.click('[data-testid="pwa-buffers-picker-btn"]')
            page.wait_for_selector('[data-testid="pwa-buffers-picker-modal"]', timeout=5000)
            page.fill('[data-testid="pwa-buffers-picker-input"]', "m5")
            page.locator('[data-testid="pwa-buffers-picker-modal"] .pwa-picker-row', has_text="mob-05").click()
            page.wait_for_function("() => document.body.innerText.includes('Synced mobile note in mob-05')", timeout=5000)

            assert_geometry_invariants(page, "pwa-390-paired-en")
            page.click('[data-testid="pwa-lang-opt-zh-CN"]')
            assert_geometry_invariants(page, "pwa-390-paired-zh")

            assert console_errors == [], f"Unexpected console.error in Mobile WebKit PWA: {console_errors}"
            assert page_errors == [], f"Unexpected pageerror in Mobile WebKit PWA: {page_errors}"
            browser.close()
        print("[ui-pwa] PASS (390x844 EN/zh-CN geometry, Scan QR bounds, reordered buffer tabs & >4 notebook picker, 0 console.error)")
    finally:
        wrangler.terminate()
        try:
            wrangler.wait(timeout=5)
        except subprocess.TimeoutExpired:
            wrangler.kill()
        shutil.rmtree(tmp_desk, ignore_errors=True)
        shutil.rmtree(tmp_cf, ignore_errors=True)


if __name__ == "__main__":
    main()
