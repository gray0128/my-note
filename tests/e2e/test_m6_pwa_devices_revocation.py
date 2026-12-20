#!/usr/bin/env python3
"""
M6-1 Mobile PWA WebKit Device Pairing, Self-Lockout Guard, and Remote Revocation 7-Store Wipe E2E.

Runs against REAL `wrangler dev --local` (`web/dist-pwa`), headless `mynote` CLI, and Playwright WebKit:
1. Desktop bootstraps, seeds note + clip, and syncs.
2. Sole `read-write` desktop self-revoke is rejected (`LAST_ADMIN_DEVICE_REFUSED`).
3. Mobile PWA WebKit pairs with `read+clip` code, populates all 7 `mynote_pwa_v1` IndexedDB stores.
4. Desktop revokes the mobile device via CLI -> WebKit PWA receives WS `device_revoked` (or 401),
   displays `[data-testid="pwa-revoked-banner"]`, returns to onboarding, and wipes ALL 7 IDB stores to 0 records.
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


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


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


def wait_for_wrangler(url: str, proc: subprocess.Popen, log_path: Path, timeout_s: float = 35.0) -> None:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"wrangler dev exited early ({proc.returncode}):\n{log_path.read_text(errors='replace')}")
        try:
            with urllib.request.urlopen(url, timeout=1.5) as resp:
                if resp.status == 200:
                    return
        except Exception:
            time.sleep(0.25)
    raise RuntimeError(f"timed out waiting for wrangler dev at {url}")


def main() -> None:
    assert BIN.exists(), f"mynote binary missing at {BIN}"
    assert (ROOT / "web" / "dist-pwa" / "index.html").exists(), "web/dist-pwa missing; run `pnpm --dir web build:pwa`"
    wrangler_bin = CLOUD_DIR / "node_modules" / ".bin" / "wrangler"
    assert wrangler_bin.exists(), f"wrangler missing at {wrangler_bin}"

    relay_port = pick_free_port()
    relay_url = f"http://127.0.0.1:{relay_port}"
    boot_token = "e2e-m6-pwa-bootstrap-secret-token"

    tmp_root = Path(tempfile.mkdtemp(prefix="mynote-m6-pwa-e2e-"))
    tmp_wrangler = tmp_root / "wrangler"
    tmp_desk_a = tmp_root / "desk_a"
    for d in (tmp_wrangler, tmp_desk_a):
        d.mkdir(parents=True, exist_ok=True)
    wrangler_log = tmp_root / "wrangler.log"
    wrangler_f = open(wrangler_log, "w", encoding="utf-8")
    wrangler: subprocess.Popen | None = None

    try:
        wrangler = subprocess.Popen(
            [
                str(wrangler_bin),
                "dev",
                "--local",
                "--ip",
                "127.0.0.1",
                "--port",
                str(relay_port),
                "--persist-to",
                str(tmp_wrangler),
                "--var",
                f"BOOTSTRAP_TOKEN:{boot_token}",
                "--show-interactive-dev-session=false",
            ],
            cwd=str(CLOUD_DIR),
            stdin=subprocess.DEVNULL,
            stdout=wrangler_f,
            stderr=subprocess.STDOUT,
            env={**os.environ, "CI": "1"},
        )
        wait_for_wrangler(relay_url, wrangler, wrangler_log)

        rc, out = run_pty_cmd(
            tmp_desk_a,
            ["device", "bootstrap", "--url", relay_url],
            [],
            env_extra={"MYNOTE_BOOTSTRAP_TOKEN": boot_token},
        )
        assert rc == 0, f"Desktop-A bootstrap failed ({rc}): {out}"
        subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "add", "M6_1_SHARED_NOTE_ALPHA"], check=True, capture_output=True)
        subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "clip", "push", "--text", "M6_1_CLIP_BETA"], check=True, capture_output=True)
        subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "sync", "push"], check=True, capture_output=True)

        # Sole admin device self-revoke guard (`INV-MT-NO-SELF-LOCKOUT`)
        ls_initial = json.loads(
            subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "--json", "device", "ls"], text=True, capture_output=True, check=True).stdout
        )["data"]["devices"]
        self_dev_id = ls_initial[0]["device_id"]
        self_rev = subprocess.run(
            [str(BIN), "--data-dir", str(tmp_desk_a), "--json", "device", "revoke", self_dev_id, "--confirm-self"],
            text=True,
            capture_output=True,
        )
        assert self_rev.returncode != 0 and "LAST_ADMIN_DEVICE_REFUSED" in (self_rev.stdout + self_rev.stderr), (
            f"Expected LAST_ADMIN_DEVICE_REFUSED on sole admin self-revoke, got rc={self_rev.returncode} out={self_rev.stdout} err={self_rev.stderr}"
        )

        # Issue read+clip pairing code for Mobile WebKit PWA
        rc, pair_out = run_pty_cmd(tmp_desk_a, ["device", "add", "--name", "MobileWebKitPWA", "--scope", "read+clip"], [])
        assert rc == 0, f"device add failed ({rc}): {pair_out}"
        m = re.search(r"(mynote-pair:v1:[A-Za-z0-9_-]+)", pair_out)
        assert m, f"pairing code missing:\n{pair_out}"
        pwa_pair_code = m.group(1)

        with sync_playwright() as p:
            webkit = p.webkit.launch()
            try:
                ctx_pwa = webkit.new_context(viewport={"width": 390, "height": 844})
                page_pwa = ctx_pwa.new_page()
                page_pwa.goto(relay_url, wait_until="networkidle", timeout=20000)
                page_pwa.fill('[data-testid="pwa-pair-input"]', pwa_pair_code)
                page_pwa.click('[data-testid="pwa-pair-submit"]')
                page_pwa.wait_for_function(
                    '() => document.body.innerText.includes("M6_1_SHARED_NOTE_ALPHA")',
                    timeout=20000,
                )

                idb_before = page_pwa.evaluate(
                    """async () => {
                      const req = indexedDB.open("mynote_pwa_v1", 2);
                      const db = await new Promise((res, rej) => {
                        req.onsuccess = () => res(req.result);
                        req.onerror = () => rej(req.error);
                      });
                      const names = Array.from(db.objectStoreNames).sort();
                      const counts = {};
                      const tx = db.transaction(names, "readonly");
                      for (const n of names) {
                        counts[n] = await new Promise((res, rej) => {
                          const c = tx.objectStore(n).count();
                          c.onsuccess = () => res(c.result);
                          c.onerror = () => rej(c.error);
                        });
                      }
                      db.close();
                      return { names, counts };
                    }"""
                )
                assert len(idb_before["names"]) == 7, f"expected 7 PWA stores, got {idb_before}"
                assert idb_before["counts"]["device_keystore"] >= 1
                assert idb_before["counts"]["meta"] >= 1
                assert idb_before["counts"]["blocks"] >= 1

                ls_after_pair = json.loads(
                    subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "--json", "device", "ls"], text=True, capture_output=True, check=True).stdout
                )["data"]["devices"]
                pwa_dev_id = next(d["device_id"] for d in ls_after_pair if d.get("device_name") == "MobileWebKitPWA")

                rev = subprocess.run(
                    [str(BIN), "--data-dir", str(tmp_desk_a), "--json", "device", "revoke", pwa_dev_id],
                    text=True,
                    capture_output=True,
                    check=True,
                )
                assert json.loads(rev.stdout)["ok"] is True

                page_pwa.wait_for_selector('[data-testid="pwa-revoked-banner"]', timeout=15000)
                page_pwa.wait_for_selector('[data-testid="pwa-pair-input"]', timeout=10000)
                idb_after = page_pwa.evaluate(
                    """async () => {
                      const req = indexedDB.open("mynote_pwa_v1", 2);
                      const db = await new Promise((res, rej) => {
                        req.onsuccess = () => res(req.result);
                        req.onerror = () => rej(req.error);
                      });
                      const names = Array.from(db.objectStoreNames);
                      const counts = {};
                      const tx = db.transaction(names, "readonly");
                      for (const n of names) {
                        counts[n] = await new Promise((res, rej) => {
                          const c = tx.objectStore(n).count();
                          c.onsuccess = () => res(c.result);
                          c.onerror = () => rej(c.error);
                        });
                      }
                      db.close();
                      return counts;
                    }"""
                )
                assert len(idb_after) == 7
                for store_name, cnt in idb_after.items():
                    assert cnt == 0, f"PWA store '{store_name}' NOT cleared on DEVICE_REVOKED: {idb_after}"
                ctx_pwa.close()
            finally:
                webkit.close()

        print("[m6-pwa] PASS (LAST_ADMIN_DEVICE_REFUSED + 7-store populate + WS/401 revoke 7-store wipe)")
    finally:
        if wrangler is not None and wrangler.poll() is None:
            wrangler.terminate()
            try:
                wrangler.wait(timeout=5)
            except subprocess.TimeoutExpired:
                wrangler.kill()
        wrangler_f.close()
        shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    main()
