#!/usr/bin/env python3
"""
M6-4 (`SEC-MT-04`) Multi-Tenant Space + Mobile PWA WebKit E2E Gate:
1. Invite creation (`issue-invite.ts`) -> offline note -> `mynote space create` -> Tier 1 + locked Tier 2 + clip push
   -> complete client wipe -> replay of real Ed25519-signed `challenge_id` rejected with HTTP 401 `AUTH_REQUIRED`
   -> `mynote space recover` with 24 words restores Tier 1, Tier 2 (decryptable), and clipboard intact.
2. Mobile WebKit PWA (`read+clip`) in invited `sp_...` space:
   - Confirms `BarcodeDetector` is absent in headless WebKit and `jsqr-*.js` is NOT eagerly fetched on boot.
   - Rasterizes the real terminal QR code emitted by `mynote device add` to PNG, uploads it via
     `[data-testid="pwa-qr-photo-input"]`, verifies `/assets/jsqr-*.js` lazy-loads and pairs cleanly.
   - Pairs and populates all 7 IndexedDB stores, decrypts pre-rotation clip.
   - Tests `clip-write` helper (`0` SMKs, standalone `ClipWriteSecret`).
   - Rotates `ClipKey` (`F-MT-03`), pushes post-rotate clip, refreshes BOTH `Mobile-Invited-PWA` (in WebKit modal)
     AND `Helper-ClipWrite` (via CLI), verifies bidirectional clip flow under rotated key.
   - Revokes `Mobile-Invited-PWA`, `Helper-ClipWrite`, confirms `LAST_ADMIN_DEVICE_REFUSED` on sole admin self-revoke,
     and confirms Mobile WebKit PWA wipes ALL 7 IndexedDB stores to 0 records!
"""

from __future__ import annotations

import base64
import http.server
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
import threading
import time
import urllib.error
import urllib.request
import zlib
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target" / "debug" / "mynote"
CLOUD_DIR = ROOT / "cloud-cf"


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def encode_space_locator_py(sync_url: str, space_id: str) -> str:
    raw = json.dumps({"v": 1, "u": sync_url.rstrip("/"), "space_id": space_id}, separators=(",", ":")).encode("utf-8")
    b64u = base64.urlsafe_b64encode(raw).decode("ascii").rstrip("=")
    return f"mynote-space:v1:{b64u}"


def run_pty_cmd(
    data_dir: Path,
    args: list[str],
    prompts_and_answers: list[tuple[str, str]],
    env_extra: dict[str, str] | None = None,
    timeout_s: float = 30.0,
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


class BootstrapCaptureProxy:
    def __init__(self, target_base: str) -> None:
        self.target_base = target_base.rstrip("/")
        self.captured_bootstrap_bodies: list[bytes] = []
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format: str, *args: object) -> None:
                return

            def _proxy(self) -> None:
                length = int(self.headers.get("Content-Length", "0") or "0")
                body = self.rfile.read(length) if length > 0 else None
                if self.command == "POST" and self.path == "/v1/spaces/recover/bootstrap" and body:
                    outer.captured_bootstrap_bodies.append(body)
                req = urllib.request.Request(f"{outer.target_base}{self.path}", data=body, method=self.command)
                for k, v in self.headers.items():
                    if k.lower() not in ("host", "content-length", "transfer-encoding", "connection"):
                        req.add_header(k, v)
                try:
                    with urllib.request.urlopen(req, timeout=15) as resp:
                        resp_body = resp.read()
                        self.send_response(resp.status)
                        for rk, rv in resp.headers.items():
                            if rk.lower() not in ("transfer-encoding", "connection", "content-length"):
                                self.send_header(rk, rv)
                        self.send_header("Content-Length", str(len(resp_body)))
                        self.end_headers()
                        self.wfile.write(resp_body)
                except urllib.error.HTTPError as he:
                    err_body = he.read()
                    self.send_response(he.code)
                    for rk, rv in he.headers.items():
                        if rk.lower() not in ("transfer-encoding", "connection", "content-length"):
                            self.send_header(rk, rv)
                    self.send_header("Content-Length", str(len(err_body)))
                    self.end_headers()
                    self.wfile.write(err_body)

            do_GET = _proxy
            do_POST = _proxy
            do_PUT = _proxy
            do_DELETE = _proxy

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def start(self) -> None:
        self.thread.start()

    def stop(self) -> None:
        self.server.shutdown()
        self.server.server_close()


def extract_pair_code(output: str) -> str:
    m = re.search(r"(mynote-pair:v1:[A-Za-z0-9_-]+)", output)
    assert m, f"pairing code missing:\n{output}"
    return m.group(1)


def rasterize_terminal_qr_to_png(output: str, scale: int = 8) -> bytes:
    """Rasterize the Dense1x2 Unicode QR block printed by `mynote device add` into a PNG."""
    ansi_re = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
    cleaned_lines = [ansi_re.sub("", ln).rstrip("\r") for ln in output.splitlines()]
    qr_chars = {" ", "▀", "▄", "█"}
    # Keep the longest contiguous block of lines containing Unicode block elements.
    best_block: list[str] = []
    cur: list[str] = []
    for ln in cleaned_lines:
        if ln and set(ln).issubset(qr_chars) and any(ch != " " for ch in ln):
            cur.append(ln)
        elif ln and set(ln).issubset(qr_chars) and cur:
            cur.append(ln)
        else:
            if len(cur) > len(best_block):
                best_block = cur
            cur = []
    if len(cur) > len(best_block):
        best_block = cur
    # Trim trailing all-space lines
    while best_block and all(ch == " " for ch in best_block[-1]):
        best_block.pop()
    assert len(best_block) >= 10, f"failed to locate terminal QR block in CLI output:\n{output}"

    width_mods = max(len(ln) for ln in best_block)
    # Verify polarity directly from corner quiet zone: top-left pixel is always light (255).
    block_is_light = best_block[0][0] in ("█", "▀")
    block_px = 255 if block_is_light else 0
    space_px = 0 if block_is_light else 255
    mod_rows: list[list[int]] = []
    for ln in best_block:
        padded = ln.ljust(width_mods, "█" if block_is_light else " ")
        top_row: list[int] = []
        bot_row: list[int] = []
        for ch in padded:
            top_block = ch in ("█", "▀")
            bot_block = ch in ("█", "▄")
            top_row.append(block_px if top_block else space_px)
            bot_row.append(block_px if bot_block else space_px)
        mod_rows.append(top_row)
        mod_rows.append(bot_row)
    # Add generous white quiet zone around the rasterized QR
    qz = 4
    total_w = (width_mods + qz * 2) * scale
    total_h = (len(mod_rows) + qz * 2) * scale
    white_row = bytes([255]) * total_w
    raw = bytearray()
    for _ in range(qz * scale):
        raw.append(0)
        raw.extend(white_row)
    for row in mod_rows:
        expanded = bytearray()
        expanded.extend(bytes([255]) * (qz * scale))
        for px_val in row:
            expanded.extend(bytes([px_val]) * scale)
        expanded.extend(bytes([255]) * (qz * scale))
        for _ in range(scale):
            raw.append(0)
            raw.extend(expanded)
    for _ in range(qz * scale):
        raw.append(0)
        raw.extend(white_row)

    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", total_w, total_h, 8, 0, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw))) + chunk(b"IEND", b"")


def main() -> None:
    assert BIN.exists(), f"mynote binary missing at {BIN}"
    assert (ROOT / "web" / "dist-pwa" / "index.html").exists(), "web/dist-pwa missing; run `pnpm --dir web build:pwa`"
    wrangler_bin = CLOUD_DIR / "node_modules" / ".bin" / "wrangler"
    assert wrangler_bin.exists(), f"wrangler missing at {wrangler_bin}"

    relay_port = pick_free_port()
    relay_url = f"http://127.0.0.1:{relay_port}"
    boot_token = "e2e-sec-mt-04-pwa-boot-token"
    space_master_secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    vault_pass = "InvitedSpaceVault#2026"

    tmp_root = Path(tempfile.mkdtemp(prefix="mynote-sec-mt-04-pwa-"))
    tmp_wrangler = tmp_root / "wrangler"
    tmp_creator = tmp_root / "creator"
    tmp_replay_probe = tmp_root / "replay_probe"
    tmp_desk_a = tmp_root / "desk_a"
    tmp_clip_write = tmp_root / "clip_write"
    for d in (tmp_wrangler, tmp_creator, tmp_replay_probe, tmp_desk_a, tmp_clip_write):
        d.mkdir(parents=True, exist_ok=True)
    wrangler_log = tmp_root / "wrangler.log"
    wrangler_f = open(wrangler_log, "w", encoding="utf-8")
    wrangler: subprocess.Popen | None = None
    proxy: BootstrapCaptureProxy | None = None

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
                "--var",
                f"SPACE_MASTER_SECRET:{space_master_secret}",
                "--show-interactive-dev-session=false",
            ],
            cwd=str(CLOUD_DIR),
            stdin=subprocess.DEVNULL,
            stdout=wrangler_f,
            stderr=subprocess.STDOUT,
            env={**os.environ, "CI": "1"},
        )
        wait_for_wrangler(relay_url, wrangler, wrangler_log)

        inv_proc = subprocess.run(
            ["node", "--experimental-strip-types", "scripts/issue-invite.ts", "--url", relay_url, "--label", "Alice-PWA"],
            cwd=str(CLOUD_DIR),
            env={**os.environ, "SPACE_MASTER_SECRET": space_master_secret},
            text=True,
            capture_output=True,
            check=True,
            timeout=15,
        )
        inv_json = json.loads(inv_proc.stdout)
        invite_code = inv_json["invite_code"]
        invited_space_id = inv_json["space_id"]
        assert invite_code.startswith("mynote-invite:v1:") and invited_space_id.startswith("sp_")

        init_add = subprocess.run(
            [str(BIN), "--data-dir", str(tmp_creator), "add", "M6_4_OFFLINE_NOTE_BEFORE_CREATE"],
            text=True,
            capture_output=True,
            check=True,
            timeout=15,
        )
        words_match = re.search(r"Record your 24-word recovery bundle safely:\s+([a-z ]+)", init_add.stderr)
        assert words_match, f"expected 24-word recovery bundle, stderr:\n{init_add.stderr}"
        recovery_words = " ".join(words_match.group(1).strip().split())
        assert len(recovery_words.split()) == 24

        rc_create, out_create = run_pty_cmd(
            tmp_creator,
            ["--json", "space", "create", invite_code, "--name", "Creator-Mac"],
            [],
        )
        assert rc_create == 0, f"space create failed ({rc_create}):\n{out_create}"
        space_locator = json.loads(out_create[out_create.index("{") :])["data"]["space_locator"]

        subprocess.run([str(BIN), "--data-dir", str(tmp_creator), "add", "M6_4_TIER1_AFTER_CREATE"], check=True, capture_output=True)
        rc_vi, out_vi = run_pty_cmd(
            tmp_creator,
            ["vault", "init"],
            [("Set new Vault passphrase:", vault_pass), ("Confirm Vault passphrase:", vault_pass)],
        )
        assert rc_vi == 0, f"vault init failed: {out_vi}"
        t2_block_id = json.loads(
            subprocess.run(
                [str(BIN), "--data-dir", str(tmp_creator), "--json", "add", "M6_4_TIER2_VAULT_SECRET_PAYLOAD"],
                text=True,
                capture_output=True,
                check=True,
            ).stdout
        )["data"]["block_id"]
        rc_vl, out_vl = run_pty_cmd(
            tmp_creator,
            ["vault", "lock", t2_block_id, "--hint", "m6-4-vault-hint"],
            [("Enter Vault passphrase:", vault_pass)],
        )
        assert rc_vl == 0, f"vault lock failed: {out_vl}"
        subprocess.run([str(BIN), "--data-dir", str(tmp_creator), "clip", "push", "--text", "M6_4_INVITED_CLIP_ALPHA"], check=True, capture_output=True)
        subprocess.run([str(BIN), "--data-dir", str(tmp_creator), "sync", "push"], check=True, capture_output=True)

        shutil.rmtree(tmp_creator)

        proxy = BootstrapCaptureProxy(relay_url)
        proxy.start()
        proxy_locator = encode_space_locator_py(proxy.url, invited_space_id)
        rc_probe, out_probe = run_pty_cmd(
            tmp_replay_probe,
            ["space", "recover", "--space", proxy_locator, "--name", "Replay-Probe"],
            [("Enter 24-word recovery bundle:", recovery_words)],
        )
        assert rc_probe == 0, f"probe recover failed ({rc_probe}):\n{out_probe}"
        replayed_body = proxy.captured_bootstrap_bodies[0]
        proxy.stop()
        proxy = None

        replay_req = urllib.request.Request(
            f"{relay_url}/v1/spaces/recover/bootstrap",
            data=replayed_body,
            headers={"Content-Type": "application/json", "X-Mynote-Protocol": "1"},
            method="POST",
        )
        try:
            with urllib.request.urlopen(replay_req, timeout=10) as unexpected_resp:
                raise AssertionError(f"expected 401 on replayed challenge_id, got {unexpected_resp.status}")
        except urllib.error.HTTPError as he:
            err_json = json.loads(he.read().decode("utf-8"))
            assert he.code == 401 and err_json["error"]["code"] == "AUTH_REQUIRED"

        rc_rec, out_rec = run_pty_cmd(
            tmp_desk_a,
            ["--json", "space", "recover", "--space", space_locator, "--name", "Desktop-A", "--revoke-existing"],
            [("Enter 24-word recovery bundle:", recovery_words)],
        )
        assert rc_rec == 0, f"space recover failed ({rc_rec}):\n{out_rec}"
        ls_rec = json.loads(
            subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "--json", "ls"], text=True, capture_output=True, check=True).stdout
        )["data"]
        previews = " ".join((b.get("preview") or "") for b in ls_rec)
        assert "M6_4_OFFLINE_NOTE_BEFORE_CREATE" in previews and "M6_4_TIER1_AFTER_CREATE" in previews
        rc_dec, out_dec = run_pty_cmd(
            tmp_desk_a,
            ["block", "get", t2_block_id, "--decrypt", "--raw"],
            [("Enter Vault passphrase:", vault_pass)],
        )
        assert rc_dec == 0 and "M6_4_TIER2_VAULT_SECRET_PAYLOAD" in out_dec
        clip_pulled = subprocess.run(
            [str(BIN), "--data-dir", str(tmp_desk_a), "clip", "pull", "--raw"],
            text=True,
            capture_output=True,
            check=True,
        ).stdout
        assert clip_pulled == "M6_4_INVITED_CLIP_ALPHA"
        print("[sec-mt-04-pwa] 1. invite -> space create -> wipe -> replay 401 -> 24-word recover OK")

        # Pair Mobile WebKit PWA (`read+clip`) in invited space
        rc_pa, out_pa = run_pty_cmd(tmp_desk_a, ["device", "add", "--name", "Mobile-Invited-PWA", "--scope", "read+clip"], [])
        assert rc_pa == 0, f"PWA device add failed: {out_pa}"
        pwa_pair_code = extract_pair_code(out_pa)
        pwa_qr_png = rasterize_terminal_qr_to_png(out_pa)
        assert pwa_pair_code.startswith("mynote-pair:v1:")

        with sync_playwright() as p:
            webkit = p.webkit.launch()
            try:
                ctx_pwa = webkit.new_context(viewport={"width": 390, "height": 844})
                page_pwa = ctx_pwa.new_page()
                pwa_script_urls: list[str] = []
                page_pwa.on(
                    "response",
                    lambda r: pwa_script_urls.append(r.url) if "/assets/" in r.url and r.url.endswith(".js") else None,
                )
                page_pwa.add_init_script(
                    """
                    window.__cspViolations = [];
                    document.addEventListener("securitypolicyviolation", (e) => {
                      window.__cspViolations.push(`${e.violatedDirective}:${e.blockedURI}`);
                    });
                    """
                )
                page_pwa.goto(relay_url, wait_until="networkidle", timeout=20000)
                page_pwa.wait_for_selector('[data-testid="pwa-qr-photo-input"]', timeout=15000)
                assert page_pwa.evaluate("() => typeof window.BarcodeDetector") == "undefined"
                assert not any("/assets/jsqr-" in u for u in pwa_script_urls)

                page_pwa.set_input_files(
                    '[data-testid="pwa-qr-photo-input"]',
                    {"name": "cli-pairing-qr.png", "mimeType": "image/png", "buffer": pwa_qr_png},
                )
                page_pwa.wait_for_function('() => document.body.innerText.includes("M6_4_OFFLINE_NOTE_BEFORE_CREATE")', timeout=20000)
                assert any("/assets/jsqr-" in u for u in pwa_script_urls), (
                    f"Expected Mobile WebKit PWA to lazy-load /assets/jsqr-*.js when decoding QR photo, saw: {pwa_script_urls}"
                )
                assert page_pwa.evaluate("() => ({ csp: window.__cspViolations || [], styleCount: document.querySelectorAll('[style]').length })") == {"csp": [], "styleCount": 0}

                idb_before = page_pwa.evaluate(
                    """async () => {
                      const req = indexedDB.open("mynote_pwa_v1", 2);
                      const db = await new Promise((res, rej) => { req.onsuccess = () => res(req.result); req.onerror = () => rej(req.error); });
                      const names = Array.from(db.objectStoreNames).sort();
                      const counts = {};
                      const tx = db.transaction(names, "readonly");
                      for (const n of names) {
                        counts[n] = await new Promise((res, rej) => { const c = tx.objectStore(n).count(); c.onsuccess = () => res(c.result); c.onerror = () => rej(c.error); });
                      }
                      db.close();
                      return { names, counts };
                    }"""
                )
                assert len(idb_before["names"]) == 7 and idb_before["counts"]["blocks"] >= 1

                page_pwa.click('[data-testid="pwa-tab-clip"]')
                page_pwa.wait_for_function(
                    '() => (document.querySelector(\'[data-testid="pwa-clip-list"]\')?.innerText || "").includes("M6_4_INVITED_CLIP_ALPHA")',
                    timeout=15000,
                )

                # Pair clip-write helper (0 SMKs)
                rc_cw, out_cw = run_pty_cmd(tmp_desk_a, ["device", "add", "--name", "Helper-ClipWrite", "--scope", "clip-write"], [])
                assert rc_cw == 0, f"clip-write device add failed: {out_cw}"
                cw_pair_code = extract_pair_code(out_cw)
                rc_cw_claim, out_cw_claim = run_pty_cmd(tmp_clip_write, ["--json", "device", "claim"], [("Paste pairing/refresh code", cw_pair_code)])
                assert rc_cw_claim == 0, f"clip-write claim failed: {out_cw_claim}"
                cw_secret_file = tmp_clip_write / "clip_write_key.local.json"
                initial_cw_kid = json.loads(cw_secret_file.read_text(encoding="utf-8"))["clip_kid"]
                assert json.loads((tmp_clip_write / "smk_keyring.local.json").read_text(encoding="utf-8"))["generations"] == {}

                subprocess.run([str(BIN), "--data-dir", str(tmp_clip_write), "clip", "push", "--text", "M6_4_CLIP_WRITE_PRE_ROTATE"], check=True, capture_output=True)
                assert subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "clip", "pull", "--raw"], text=True, capture_output=True, check=True).stdout == "M6_4_CLIP_WRITE_PRE_ROTATE"

                # Rotate ClipKey (`F-MT-03`) & refresh both Mobile-Invited-PWA and Helper-ClipWrite
                rc_rot, out_rot = run_pty_cmd(tmp_desk_a, ["--json", "clip", "rotate-key"], [])
                assert rc_rot == 0, f"clip rotate-key failed: {out_rot}"
                rotated_clip_kid = json.loads(out_rot[out_rot.index("{") :])["data"]["clip_kid"]
                assert rotated_clip_kid != initial_cw_kid
                subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "clip", "push", "--text", "M6_4_POST_ROTATE_CLIP_BRAVO"], check=True, capture_output=True)

                devs = json.loads(
                    subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "--json", "device", "ls"], text=True, capture_output=True, check=True).stdout
                )["data"]["devices"]
                desk_a_id = next(d["device_id"] for d in devs if d.get("device_name") == "Desktop-A")
                pwa_id = next(d["device_id"] for d in devs if d.get("device_name") == "Mobile-Invited-PWA")
                cw_id = next(d["device_id"] for d in devs if d.get("device_name") == "Helper-ClipWrite")

                rc_pref, out_pref = run_pty_cmd(tmp_desk_a, ["device", "refresh", pwa_id], [])
                assert rc_pref == 0, f"device refresh pwa failed: {out_pref}"
                pwa_refresh_code = extract_pair_code(out_pref)
                page_pwa.click('[data-testid="pwa-keys-btn"]')
                page_pwa.fill(".modal-card .pwa-pair-input", pwa_refresh_code)
                page_pwa.click('.modal-card button[type="submit"]')
                page_pwa.wait_for_function(
                    """() => {
                      const txt = document.querySelector('[data-testid="pwa-clip-list"]')?.innerText || "";
                      return txt.includes("M6_4_POST_ROTATE_CLIP_BRAVO") && !txt.includes("M6_4_INVITED_CLIP_ALPHA");
                    }""",
                    timeout=15000,
                )

                page_pwa.fill('[data-testid="pwa-clip-textarea"]', "M6_4_PWA_SENT_UNDER_ROTATED_KEY")
                page_pwa.click('[data-testid="pwa-clip-send"]')
                page_pwa.wait_for_function(
                    '() => (document.querySelector(\'[data-testid="pwa-clip-list"]\')?.innerText || "").includes("M6_4_PWA_SENT_UNDER_ROTATED_KEY")',
                    timeout=15000,
                )
                assert subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "clip", "pull", "--raw"], text=True, capture_output=True, check=True).stdout == "M6_4_PWA_SENT_UNDER_ROTATED_KEY"

                rc_cref, out_cref = run_pty_cmd(tmp_desk_a, ["device", "refresh", cw_id], [])
                assert rc_cref == 0, f"device refresh clip-write failed: {out_cref}"
                cw_refresh_code = extract_pair_code(out_cref)
                rc_cw_ref, out_cw_ref = run_pty_cmd(tmp_clip_write, ["--json", "device", "claim"], [("Paste pairing/refresh code", cw_refresh_code)])
                assert rc_cw_ref == 0, f"clip-write refresh claim failed: {out_cw_ref}"
                assert json.loads(cw_secret_file.read_text(encoding="utf-8"))["clip_kid"] == rotated_clip_kid
                subprocess.run([str(BIN), "--data-dir", str(tmp_clip_write), "clip", "push", "--text", "M6_4_CLIP_WRITE_AFTER_REFRESH"], check=True, capture_output=True)
                assert subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "clip", "pull", "--raw"], text=True, capture_output=True, check=True).stdout == "M6_4_CLIP_WRITE_AFTER_REFRESH"
                print("[sec-mt-04-pwa] 2. invited PWA + clip-write + F-MT-03 ClipKey rotate/refresh OK")

                # Revoke PWA + clip-write + check sole-admin self-revoke refusal
                subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "--json", "device", "revoke", pwa_id], check=True, capture_output=True)
                subprocess.run([str(BIN), "--data-dir", str(tmp_desk_a), "--json", "device", "revoke", cw_id], check=True, capture_output=True)
                self_rev = subprocess.run(
                    [str(BIN), "--data-dir", str(tmp_desk_a), "--json", "device", "revoke", desk_a_id, "--confirm-self"],
                    text=True,
                    capture_output=True,
                )
                assert self_rev.returncode != 0 and "LAST_ADMIN_DEVICE_REFUSED" in (self_rev.stdout + self_rev.stderr)

                page_pwa.wait_for_selector('[data-testid="pwa-revoked-banner"]', timeout=15000)
                idb_after = page_pwa.evaluate(
                    """async () => {
                      const req = indexedDB.open("mynote_pwa_v1", 2);
                      const db = await new Promise((res, rej) => { req.onsuccess = () => res(req.result); req.onerror = () => rej(req.error); });
                      const names = Array.from(db.objectStoreNames);
                      const counts = {};
                      const tx = db.transaction(names, "readonly");
                      for (const n of names) {
                        counts[n] = await new Promise((res, rej) => { const c = tx.objectStore(n).count(); c.onsuccess = () => res(c.result); c.onerror = () => rej(c.error); });
                      }
                      db.close();
                      return counts;
                    }"""
                )
                assert len(idb_after) == 7 and all(cnt == 0 for cnt in idb_after.values()), f"PWA stores not wiped: {idb_after}"
                ctx_pwa.close()
                print("[sec-mt-04-pwa] 3. LAST_ADMIN_DEVICE_REFUSED + PWA 7-store wipe OK")
            finally:
                webkit.close()

        print("[sec-mt-04-pwa] ALL MULTI-TENANT SPACE + PWA WEBKIT CHECKS PASSED")
    finally:
        if proxy is not None:
            try:
                proxy.stop()
            except Exception:
                pass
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
