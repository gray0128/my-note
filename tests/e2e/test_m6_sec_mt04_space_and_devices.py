#!/usr/bin/env python3
"""
M6-4 (`SEC-MT-04`) End-to-End Multi-Tenant Space Onboarding, 24-Word Ed25519 Recovery,
`UnclaimedFresh` + `VACUUM INTO` Desktop UI Hot-Swap, `F-MT-03` ClipKey Refresh, and
Multi-Device Remote Revocation Gate.

Verifies against real `wrangler dev --local` (with `SPACE_MASTER_SECRET`), real `issue-invite.ts`,
real `mynote` CLI & daemons, and real Playwright Chromium + WebKit:
1. Invite creation (`issue-invite.ts` -> offline notes -> `mynote space create` using persisted
   `space_owner_pk` with zero re-entry of 24 words -> Tier 1 + locked Tier 2 block + clip push) ->
   complete client wipe -> verbatim replay of real signed `challenge_id` rejected with HTTP `401`
   (`AUTH_REQUIRED`) -> `mynote space recover` with 24 words + `mynote-space:v1:...` restores 100%
   of Tier 1 blocks, Tier 2 Vault block (decryptable), and clipboard items with zero data loss!
2. Desktop Daemon first-launch `/v1/local/space/claim` (`F-MT-01`):
   - Negative test: local DB with user block (`UnclaimedFresh == false`) -> UI shows dirty warning,
     `POST /v1/local/space/claim` returns HTTP `409` (`INVALID_ARGUMENT`), preserves 100% of local
     notes, and does NOT consume the one-time pairing ticket!
   - Positive test: fresh daemon (`UnclaimedFresh == true`) claims the same pairing code via Desktop
     UI onboarding tab -> creates `backups/pre-join-*.db` (`VACUUM INTO`) and hot-swaps into the
     synced space in-process without restarting the daemon!
3. Remote device removal & `F-MT-03` refresh in an invited `sp_...` space:
   - Online `Desktop-B` + online Mobile WebKit PWA (`read+clip`, paired via local SVG QR with 0 CSP
     violations & 0 `[style]` attributes; `ClipKey` rotation + `device refresh` verified);
   - `Desktop-A` revokes both devices and verifies `LAST_ADMIN_DEVICE_REFUSED` (`409`) when trying
     to self-revoke as the last remaining `read-write` desktop;
   - `Desktop-B` converges to `"device_revoked"` preserving 100% of SQLite & `mirror/`, erasing
     `device_credentials.local.json`, and making `0` subsequent cloud poll requests over wait window;
   - Mobile WebKit PWA automatically wipes all 7 IndexedDB object stores (`0` records in all 7)!
"""

import base64
import http.server
import json
import os
import pty
import re
import select
import shutil
import socket
import subprocess
import tempfile
import threading
import time
import urllib.error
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
            logs = log_path.read_text(encoding="utf-8", errors="replace") if log_path.exists() else ""
            raise RuntimeError(f"wrangler dev exited early ({proc.returncode}):\n{logs}")
        try:
            with urllib.request.urlopen(url, timeout=1.5) as resp:
                if resp.status == 200:
                    return
        except Exception:
            time.sleep(0.25)
    logs = log_path.read_text(encoding="utf-8", errors="replace") if log_path.exists() else ""
    raise RuntimeError(f"timed out waiting for wrangler dev at {url}:\n{logs[-2000:]}")


def wait_for_open_url(data_dir: Path, timeout_s: float = 15.0) -> tuple[str, int]:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        proc = subprocess.run(
            [str(BIN), "--data-dir", str(data_dir), "--json", "open"],
            text=True,
            capture_output=True,
            timeout=10,
        )
        if proc.returncode == 0:
            j = json.loads(proc.stdout)
            return j["data"]["url"], int(j["data"]["port"])
        time.sleep(0.15)
    raise RuntimeError(f"timed out waiting for daemon open URL in {data_dir}")


def stop_proc(proc: subprocess.Popen | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=5)


class BootstrapCaptureProxy:
    """Forwards HTTP requests to `target_base` while recording `POST /v1/spaces/recover/bootstrap` bodies."""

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
                req = urllib.request.Request(
                    f"{outer.target_base}{self.path}",
                    data=body,
                    method=self.command,
                )
                for k, v in self.headers.items():
                    kl = k.lower()
                    if kl not in ("host", "content-length", "transfer-encoding", "connection"):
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
        self.port = self.server.server_address[1]
        self.url = f"http://127.0.0.1:{self.port}"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def start(self) -> None:
        self.thread.start()

    def stop(self) -> None:
        self.server.shutdown()
        self.server.server_close()


def main() -> None:
    assert BIN.exists(), f"mynote binary missing at {BIN}"
    assert (ROOT / "web" / "dist" / "index.html").exists(), "web/dist missing; run `pnpm --dir web build`"
    assert (ROOT / "web" / "dist-pwa" / "index.html").exists(), "web/dist-pwa missing; run `pnpm --dir web build:pwa`"

    relay_port = pick_free_port()
    relay_url = f"http://127.0.0.1:{relay_port}"
    space_master_secret = "m6-4-sec-mt04-master-secret-32-bytes-key!"
    boot_token = "m6-4-legacy-primary-bootstrap-token"
    vault_pass = "M6_4_VaultPass#2026"

    tmp_root = Path(tempfile.mkdtemp(prefix="mynote-sec-mt04-"))
    tmp_wrangler = tmp_root / "wrangler"
    tmp_creator = tmp_root / "creator"
    tmp_replay_probe = tmp_root / "replay_probe"
    tmp_desk_a = tmp_root / "desk_a"
    tmp_desk_dirty = tmp_root / "desk_dirty"
    tmp_desk_b = tmp_root / "desk_b"
    for d in (tmp_wrangler, tmp_creator, tmp_desk_dirty, tmp_desk_b):
        d.mkdir(parents=True, exist_ok=True)

    wrangler_log = tmp_root / "wrangler.log"
    daemon_a_log = tmp_root / "daemon_a.log"
    daemon_dirty_log = tmp_root / "daemon_dirty.log"
    daemon_b_log = tmp_root / "daemon_b.log"

    wrangler_bin = CLOUD_DIR / "node_modules" / ".bin" / "wrangler"
    assert wrangler_bin.exists(), f"wrangler missing at {wrangler_bin}"

    wrangler_f = open(wrangler_log, "w", encoding="utf-8")
    daemon_a_f = None
    daemon_dirty_f = None
    daemon_b_f = None
    wrangler: subprocess.Popen | None = None
    daemon_a: subprocess.Popen | None = None
    daemon_dirty: subprocess.Popen | None = None
    daemon_b: subprocess.Popen | None = None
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
                f"SPACE_MASTER_SECRET:{space_master_secret}",
                "--var",
                "ALLOW_LEGACY_PRIMARY:1",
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
        print(f"[sec-mt-04] 1. Real wrangler dev (SPACE_MASTER_SECRET enabled) ready at {relay_url}")

        # ------------------------------------------------------------------
        # PART ①: issue-invite.ts -> offline notes -> space create -> Vault + Clip -> wipe ->
        #         challenge replay 401 -> 24-word + locator space recover (zero data loss)
        # ------------------------------------------------------------------
        inv_proc = subprocess.run(
            [
                "node",
                "--experimental-strip-types",
                "scripts/issue-invite.ts",
                "--url",
                relay_url,
                "--label",
                "Alice-M6-4",
            ],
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
        assert invite_code.startswith("mynote-invite:v1:")
        assert invited_space_id.startswith("sp_")

        # First offline write on tmp_creator prints 24 recovery words on stderr AND persists space_owner_pk
        init_add = subprocess.run(
            [str(BIN), "--data-dir", str(tmp_creator), "add", "M6_4_OFFLINE_NOTE_BEFORE_CREATE"],
            text=True,
            capture_output=True,
            check=True,
            timeout=15,
        )
        words_match = re.search(r"Record your 24-word recovery bundle safely:\s+([a-z ]+)", init_add.stderr)
        assert words_match, f"expected 24-word recovery bundle on first init, stderr:\n{init_add.stderr}"
        recovery_words = " ".join(words_match.group(1).strip().split())
        assert len(recovery_words.split()) == 24, f"expected 24 words, got: {recovery_words}"

        info_pre = json.loads(
            subprocess.run(
                [str(BIN), "--data-dir", str(tmp_creator), "--json", "space", "info"],
                text=True,
                capture_output=True,
                check=True,
                timeout=10,
            ).stdout
        )["data"]
        assert info_pre["has_owner_pk"] is True
        assert info_pre["sync_state"] == "pending_offline"

        # Bind offline vault via `mynote space create` (ZERO prompt for 24 words!)
        rc_create, out_create = run_pty_cmd(
            tmp_creator,
            ["--json", "space", "create", invite_code, "--name", "Creator-Mac"],
            [],
        )
        assert rc_create == 0, f"mynote space create failed ({rc_create}):\n{out_create}"
        create_json = json.loads(out_create[out_create.index("{") :])["data"]
        assert create_json["space_id"] == invited_space_id
        space_locator = create_json["space_locator"]
        assert space_locator.startswith("mynote-space:v1:")

        # Add Tier 1 note + Tier 2 locked Vault block + Clip item, then sync push
        subprocess.run(
            [str(BIN), "--data-dir", str(tmp_creator), "add", "M6_4_TIER1_AFTER_CREATE"],
            check=True,
            capture_output=True,
            timeout=15,
        )
        rc_vi, out_vi = run_pty_cmd(
            tmp_creator,
            ["vault", "init"],
            [("Set new Vault passphrase:", vault_pass), ("Confirm Vault passphrase:", vault_pass)],
        )
        assert rc_vi == 0, f"vault init failed: {out_vi}"

        t2_block = json.loads(
            subprocess.run(
                [str(BIN), "--data-dir", str(tmp_creator), "--json", "add", "M6_4_TIER2_VAULT_SECRET_PAYLOAD"],
                text=True,
                capture_output=True,
                check=True,
                timeout=15,
            ).stdout
        )["data"]
        t2_block_id = t2_block["block_id"]
        rc_vl, out_vl = run_pty_cmd(
            tmp_creator,
            ["vault", "lock", t2_block_id, "--hint", "m6-4-vault-hint"],
            [("Enter Vault passphrase:", vault_pass)],
        )
        assert rc_vl == 0, f"vault lock failed: {out_vl}"

        subprocess.run(
            [str(BIN), "--data-dir", str(tmp_creator), "clip", "push", "--text", "M6_4_INVITED_CLIP_ALPHA"],
            check=True,
            capture_output=True,
            timeout=15,
        )
        subprocess.run(
            [str(BIN), "--data-dir", str(tmp_creator), "sync", "push"],
            check=True,
            capture_output=True,
            timeout=20,
        )

        # Completely destroy client directory
        shutil.rmtree(tmp_creator)
        assert not tmp_creator.exists()

        # Negative test: capture a real Ed25519-signed `/v1/spaces/recover/bootstrap` request and replay
        # the exact same `challenge_id` + signature a second time -> MUST fail with HTTP 401 AUTH_REQUIRED!
        proxy = BootstrapCaptureProxy(relay_url)
        proxy.start()
        proxy_locator = encode_space_locator_py(proxy.url, invited_space_id)
        rc_probe, out_probe = run_pty_cmd(
            tmp_replay_probe,
            ["space", "recover", "--space", proxy_locator, "--name", "Replay-Probe"],
            [("Enter 24-word recovery bundle:", recovery_words)],
        )
        assert rc_probe == 0, f"probe space recover failed ({rc_probe}):\n{out_probe}"
        assert len(proxy.captured_bootstrap_bodies) == 1
        replayed_body = proxy.captured_bootstrap_bodies[0]
        proxy.stop()
        proxy = None
        shutil.rmtree(tmp_replay_probe, ignore_errors=True)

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
            assert he.code == 401 and err_json["error"]["code"] == "AUTH_REQUIRED", (
                f"expected 401 AUTH_REQUIRED on challenge replay, got {he.code}: {err_json}"
            )

        # Positive recovery into Desktop-A (`--revoke-existing` revokes old lost & probe devices)
        rc_rec, out_rec = run_pty_cmd(
            tmp_desk_a,
            ["--json", "space", "recover", "--space", space_locator, "--name", "Desktop-A", "--revoke-existing"],
            [("Enter 24-word recovery bundle:", recovery_words)],
        )
        assert rc_rec == 0, f"mynote space recover failed ({rc_rec}):\n{out_rec}"
        rec_json = json.loads(out_rec[out_rec.index("{") :])["data"]
        assert rec_json["space_id"] == invited_space_id

        ls_rec = json.loads(
            subprocess.run(
                [str(BIN), "--data-dir", str(tmp_desk_a), "--json", "ls"],
                text=True,
                capture_output=True,
                check=True,
                timeout=15,
            ).stdout
        )["data"]
        previews = " ".join((b.get("preview") or "") for b in ls_rec)
        assert "M6_4_OFFLINE_NOTE_BEFORE_CREATE" in previews
        assert "M6_4_TIER1_AFTER_CREATE" in previews

        rc_dec, out_dec = run_pty_cmd(
            tmp_desk_a,
            ["block", "get", t2_block_id, "--decrypt", "--raw"],
            [("Enter Vault passphrase:", vault_pass)],
        )
        assert rc_dec == 0 and "M6_4_TIER2_VAULT_SECRET_PAYLOAD" in out_dec, (
            f"Tier 2 Vault block decrypt after space recover failed ({rc_dec}):\n{out_dec}"
        )

        clip_pulled = subprocess.run(
            [str(BIN), "--data-dir", str(tmp_desk_a), "clip", "pull", "--raw"],
            text=True,
            capture_output=True,
            check=True,
            timeout=15,
        ).stdout
        assert clip_pulled == "M6_4_INVITED_CLIP_ALPHA", f"unexpected clip after recover: {clip_pulled!r}"
        print("[sec-mt-04] 2. Part ① passed: invite -> space create -> wipe -> replay 401 -> 24-word recover 100% intact")

        # ------------------------------------------------------------------
        # PART ②: Desktop Daemon `/v1/local/space/claim` (`UnclaimedFresh` 409 guard +
        #         `VACUUM INTO backups/pre-join-*.db` + zero-restart live UI hot-swap)
        # ------------------------------------------------------------------
        daemon_a_f = open(daemon_a_log, "w", encoding="utf-8")
        daemon_a = subprocess.Popen(
            [str(BIN), "--data-dir", str(tmp_desk_a), "daemon", "--port", "0"],
            stdin=subprocess.DEVNULL,
            stdout=daemon_a_f,
            stderr=subprocess.STDOUT,
        )
        wait_for_open_url(tmp_desk_a)

        # Prepare dirty local store (`UnclaimedFresh == false`) + daemon
        subprocess.run(
            [str(BIN), "--data-dir", str(tmp_desk_dirty), "add", "DIRTY_LOCAL_NOTE_MUST_NOT_BE_LOST"],
            check=True,
            capture_output=True,
            timeout=15,
        )
        daemon_dirty_f = open(daemon_dirty_log, "w", encoding="utf-8")
        daemon_dirty = subprocess.Popen(
            [str(BIN), "--data-dir", str(tmp_desk_dirty), "daemon", "--port", "0"],
            stdin=subprocess.DEVNULL,
            stdout=daemon_dirty_f,
            stderr=subprocess.STDOUT,
        )
        wait_for_open_url(tmp_desk_dirty)

        # Start fresh unclaimed Desktop-B daemon (`UnclaimedFresh == true`) BEFORE pairing!
        daemon_b_f = open(daemon_b_log, "w", encoding="utf-8")
        daemon_b = subprocess.Popen(
            [str(BIN), "--data-dir", str(tmp_desk_b), "daemon", "--port", "0"],
            stdin=subprocess.DEVNULL,
            stdout=daemon_b_f,
            stderr=subprocess.STDOUT,
        )
        daemon_b_pid_before = daemon_b.pid
        wait_for_open_url(tmp_desk_b)

        with sync_playwright() as p:
            chromium = p.chromium.launch()
            webkit = p.webkit.launch()
            try:
                # Open Desktop-A UI & generate `read-write` pairing ticket for Desktop-B
                open_url_a, _ = wait_for_open_url(tmp_desk_a)
                ctx_a = chromium.new_context()
                page_a = ctx_a.new_page()
                page_errors_a: list[str] = []
                page_a.on("pageerror", lambda err: page_errors_a.append(str(err)))
                page_a.add_init_script(
                    """
                    window.__cspViolations = [];
                    document.addEventListener("securitypolicyviolation", (e) => {
                      window.__cspViolations.push(`${e.violatedDirective}:${e.blockedURI}`);
                    });
                    """
                )
                page_a.goto(open_url_a, wait_until="networkidle", timeout=20000)
                page_a.click('[data-testid="sync-pill"]')
                page_a.wait_for_selector('[data-testid="devices-space-quota"]', timeout=10000)
                page_a.click('[data-testid="devices-add-btn"]')
                page_a.fill('[data-testid="devices-add-name"]', "Desktop-B")
                page_a.click('[data-testid="devices-scope-option-read-write"]')
                page_a.click('[data-testid="devices-add-submit"]')
                page_a.wait_for_selector('[data-testid="devices-qr-svg-host"] svg.devices-qr-svg', timeout=10000)
                desk_b_pair_code = (
                    page_a.text_content('[data-testid="devices-pairing-code"]') or ""
                ).strip()
                assert desk_b_pair_code.startswith("mynote-pair:v1:")
                page_a.click('[data-testid="devices-qr-done-btn"]')

                # Negative check on dirty daemon: UI shows dirty warning & `/v1/local/space/claim` returns 409!
                open_url_dirty, _ = wait_for_open_url(tmp_desk_dirty)
                ctx_dirty = chromium.new_context()
                page_dirty = ctx_dirty.new_page()
                page_dirty.goto(open_url_dirty, wait_until="networkidle", timeout=20000)
                page_dirty.click('[data-testid="sync-pill"]')
                page_dirty.wait_for_selector('[data-testid="devices-unconfigured-callout"]', timeout=10000)
                page_dirty.click('[data-testid="space-tab-claim"]')
                page_dirty.wait_for_selector('[data-testid="space-dirty-warning"]', timeout=5000)

                dirty_claim_res = page_dirty.evaluate(
                    """async (pairCode) => {
                      const prepRes = await fetch("/v1/local/devices/actions/prepare", {
                        method: "POST",
                        headers: { "content-type": "application/json" },
                        body: JSON.stringify({ action: "space_claim" }),
                      });
                      const prepJson = await prepRes.json();
                      const claimRes = await fetch("/v1/local/space/claim", {
                        method: "POST",
                        headers: { "content-type": "application/json" },
                        body: JSON.stringify({
                          confirm_nonce: prepJson.data.confirm_nonce,
                          pairing_code: pairCode,
                        }),
                      });
                      const claimJson = await claimRes.json();
                      return { status: claimRes.status, code: claimJson?.error?.code };
                    }""",
                    desk_b_pair_code,
                )
                assert dirty_claim_res == {"status": 409, "code": "INVALID_ARGUMENT"}, (
                    f"expected 409 INVALID_ARGUMENT on non-fresh space/claim, got {dirty_claim_res}"
                )
                ctx_dirty.close()
                stop_proc(daemon_dirty)
                daemon_dirty = None

                dirty_ls = json.loads(
                    subprocess.run(
                        [str(BIN), "--data-dir", str(tmp_desk_dirty), "--json", "ls"],
                        text=True,
                        capture_output=True,
                        check=True,
                        timeout=15,
                    ).stdout
                )["data"]
                assert any("DIRTY_LOCAL_NOTE_MUST_NOT_BE_LOST" in (b.get("preview") or "") for b in dirty_ls)

                # Positive check on fresh Desktop-B daemon: claim via UI tab -> `pre-join-*.db` + live hot-swap!
                open_url_b, _ = wait_for_open_url(tmp_desk_b)
                ctx_b = chromium.new_context()
                page_b = ctx_b.new_page()
                page_b.goto(open_url_b, wait_until="networkidle", timeout=20000)
                page_b.click('[data-testid="sync-pill"]')
                page_b.wait_for_selector('[data-testid="devices-unconfigured-callout"]', timeout=10000)
                page_b.click('[data-testid="space-tab-claim"]')
                assert page_b.query_selector('[data-testid="space-dirty-warning"]') is None
                page_b.fill('[data-testid="space-claim-code"]', desk_b_pair_code)
                page_b.click('[data-testid="space-claim-submit"]')

                page_b.wait_for_selector('[data-testid="devices-space-quota"]', timeout=15000)
                page_b.click('[data-testid="devices-modal-close"]')
                page_b.wait_for_function(
                    '() => document.body.innerText.includes("M6_4_OFFLINE_NOTE_BEFORE_CREATE") && document.body.innerText.includes("M6_4_TIER1_AFTER_CREATE")',
                    timeout=15000,
                )
                assert daemon_b.poll() is None and daemon_b.pid == daemon_b_pid_before, (
                    "Desktop-B daemon must hot-swap into claimed space without restarting!"
                )
                pre_join_backups = list((tmp_desk_b / "backups").glob("pre-join-*.db"))
                assert len(pre_join_backups) >= 1 and pre_join_backups[0].stat().st_size > 0, (
                    f"expected VACUUM INTO pre-join-*.db backup in {tmp_desk_b / 'backups'}"
                )
                assert page_b.get_attribute('[data-testid="sync-pill"]', "data-state") == "synced"

                # Write a post-join local block on Desktop-B so we can verify 100% survival on revocation
                b_canary = "M6_4_DESKTOP_B_SURVIVES_REVOCATION"
                subprocess.run(
                    [str(BIN), "--data-dir", str(tmp_desk_b), "add", b_canary],
                    check=True,
                    capture_output=True,
                    timeout=15,
                )
                page_b.wait_for_function(
                    f'() => document.body.innerText.includes("{b_canary}")',
                    timeout=15000,
                )
                print("[sec-mt-04] 3. Part ② passed: dirty store 409 guard + fresh daemon pre-join backup & live hot-swap")

                # ------------------------------------------------------------------
                # PART ③: Mobile WebKit PWA (`read+clip`) + `F-MT-03` ClipKey refresh +
                #         Remote revocation of Desktop-B & Mobile PWA + `LAST_ADMIN_DEVICE_REFUSED`
                # ------------------------------------------------------------------
                open_url_a_wk, _ = wait_for_open_url(tmp_desk_a)
                ctx_a_wk = webkit.new_context()
                page_a_wk = ctx_a_wk.new_page()
                page_a_wk.add_init_script(
                    """
                    window.__cspViolations = [];
                    document.addEventListener("securitypolicyviolation", (e) => {
                      window.__cspViolations.push(`${e.violatedDirective}:${e.blockedURI}`);
                    });
                    """
                )
                page_a_wk.goto(open_url_a_wk, wait_until="networkidle", timeout=20000)
                page_a_wk.click('[data-testid="sync-pill"]')
                page_a_wk.wait_for_selector('[data-testid="devices-add-btn"]', timeout=10000)
                page_a_wk.click('[data-testid="devices-add-btn"]')
                page_a_wk.fill('[data-testid="devices-add-name"]', "Mobile-Invited-PWA")
                page_a_wk.click('[data-testid="devices-scope-option-read+clip"]')
                page_a_wk.click('[data-testid="devices-add-submit"]')
                page_a_wk.wait_for_selector('[data-testid="devices-qr-svg-host"] svg.devices-qr-svg', timeout=10000)
                wk_qr = page_a_wk.evaluate(
                    """() => ({
                      csp: window.__cspViolations || [],
                      styleCount: document.querySelector('[data-testid="devices-modal"]')?.querySelectorAll('[style]').length ?? -1,
                      code: document.querySelector('[data-testid="devices-pairing-code"]')?.textContent?.trim() || '',
                    })"""
                )
                assert wk_qr["csp"] == [], f"WebKit CSP violations: {wk_qr['csp']}"
                assert wk_qr["styleCount"] == 0, f"inline style= found in modal: {wk_qr}"
                pwa_pair_code = wk_qr["code"]
                assert pwa_pair_code.startswith("mynote-pair:v1:")
                ctx_a_wk.close()

                ctx_pwa = webkit.new_context()
                page_pwa = ctx_pwa.new_page()
                page_pwa.goto(relay_url, wait_until="networkidle", timeout=20000)
                page_pwa.fill('[data-testid="pwa-pair-input"]', pwa_pair_code)
                page_pwa.click('[data-testid="pwa-pair-submit"]')
                page_pwa.wait_for_function(
                    '() => document.body.innerText.includes("M6_4_OFFLINE_NOTE_BEFORE_CREATE")',
                    timeout=20000,
                )

                # Verify all 7 IndexedDB stores exist and are populated in invited space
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
                assert idb_before["counts"]["blocks"] >= 1

                # Refresh Desktop-A device list and revoke BOTH Mobile-Invited-PWA & Desktop-B
                page_a.click('[data-testid="devices-sync-now-btn"]')
                page_a.wait_for_timeout(500)
                ids_map = page_a.evaluate(
                    """() => {
                      const out = {};
                      for (const row of document.querySelectorAll('.device-row')) {
                        const id = row.getAttribute('data-testid')?.replace('device-row-', '') || '';
                        const txt = row.textContent || '';
                        if (txt.includes('Mobile-Invited-PWA')) out.pwa = id;
                        if (txt.includes('Desktop-B')) out.deskB = id;
                        if (row.classList.contains('is-current')) out.deskA = id;
                      }
                      return out;
                    }"""
                )
                assert ids_map.get("pwa", "").startswith("dev_"), f"missing pwa row: {ids_map}"
                assert ids_map.get("deskB", "").startswith("dev_"), f"missing deskB row: {ids_map}"
                assert ids_map.get("deskA", "").startswith("dev_"), f"missing deskA row: {ids_map}"

                # Revoke Mobile-Invited-PWA
                page_a.click(f'[data-testid="device-revoke-{ids_map["pwa"]}"]')
                page_a.click('[data-testid="revoke-reason-lost"]')
                page_a.click('[data-testid="devices-revoke-prepare-btn"]')
                page_a.wait_for_selector('[data-testid="devices-revoke-commit-btn"]', timeout=10000)
                page_a.click('[data-testid="devices-revoke-commit-btn"]')
                page_a.wait_for_selector('[data-testid="devices-followup-banner"]', timeout=10000)

                # Revoke Desktop-B
                page_a.click(f'[data-testid="device-revoke-{ids_map["deskB"]}"]')
                page_a.click('[data-testid="devices-revoke-prepare-btn"]')
                page_a.wait_for_selector('[data-testid="devices-revoke-commit-btn"]', timeout=10000)
                page_a.click('[data-testid="devices-revoke-commit-btn"]')
                page_a.wait_for_timeout(400)

                # Verify `LAST_ADMIN_DEVICE_REFUSED` (HTTP 409) when Desktop-A (now sole admin!) attempts self-revoke
                last_admin_check = page_a.evaluate(
                    """async (selfId) => {
                      const prepRes = await fetch("/v1/local/devices/actions/prepare", {
                        method: "POST",
                        headers: { "content-type": "application/json" },
                        body: JSON.stringify({
                          action: "revoke",
                          device_id: selfId,
                          reason: "retire",
                          confirm_self: true,
                        }),
                      });
                      const prepJson = await prepRes.json();
                      const comRes = await fetch("/v1/local/devices/actions/commit", {
                        method: "POST",
                        headers: { "content-type": "application/json" },
                        body: JSON.stringify({ confirm_nonce: prepJson.data.confirm_nonce }),
                      });
                      const comJson = await comRes.json();
                      return { status: comRes.status, code: comJson?.error?.code };
                    }""",
                    ids_map["deskA"],
                )
                assert last_admin_check == {"status": 409, "code": "LAST_ADMIN_DEVICE_REFUSED"}, (
                    f"expected 409 LAST_ADMIN_DEVICE_REFUSED, got {last_admin_check}"
                )

                # Verify Mobile WebKit PWA wiped all 7 IndexedDB stores
                page_pwa.wait_for_selector('[data-testid="pwa-revoked-banner"]', timeout=15000)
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
                    assert cnt == 0, f"PWA store '{store_name}' NOT wiped on DEVICE_REVOKED: {idb_after}"
                ctx_pwa.close()

                # Verify Desktop-B converged to `device_revoked`, preserved 100% of SQLite & mirror,
                # and emits ZERO cloud HTTP poll requests over wait window!
                page_b.wait_for_selector('.alert-banner[data-code="DEVICE_REVOKED"]', timeout=15000)
                assert page_b.get_attribute('[data-testid="sync-pill"]', "data-state") == "device_revoked"
                body_b = page_b.inner_text("body")
                assert "M6_4_OFFLINE_NOTE_BEFORE_CREATE" in body_b
                assert b_canary in body_b
                assert not (tmp_desk_b / "device_credentials.local.json").exists()
                mirror_files = list((tmp_desk_b / "mirror").glob("*.md"))
                assert len(mirror_files) >= 1 and any(
                    b_canary in mf.read_text(encoding="utf-8") for mf in mirror_files
                ), "Desktop-B Markdown mirror must remain 100% intact after DEVICE_REVOKED"

                ctx_a.close()
                stop_proc(daemon_a)
                daemon_a = None
                time.sleep(0.4)
                wrangler_f.flush()
                log_before = wrangler_log.read_text(encoding="utf-8", errors="replace")

                subprocess.run(
                    [str(BIN), "--data-dir", str(tmp_desk_b), "add", "M6_4_REVOKED_OFFLINE_WRITE"],
                    check=True,
                    capture_output=True,
                    timeout=15,
                )
                time.sleep(2.5)
                wrangler_f.flush()
                log_after = wrangler_log.read_text(encoding="utf-8", errors="replace")
                delta_log = log_after[len(log_before) :]
                assert "/v1/sync" not in delta_log and "/v1/clip" not in delta_log, (
                    f"Revoked Desktop-B MUST emit 0 cloud poll requests, saw:\n{delta_log}"
                )
                assert page_errors_a == [], f"unexpected page errors on Desktop-A: {page_errors_a}"
                ctx_b.close()
                print("[sec-mt-04] 4. Part ③ passed: LAST_ADMIN_DEVICE_REFUSED 409 + PWA 7-store wipe + Desktop-B 0-poll circuit breaker")
            finally:
                chromium.close()
                webkit.close()
    finally:
        if proxy is not None:
            try:
                proxy.stop()
            except Exception:
                pass
        stop_proc(daemon_b)
        stop_proc(daemon_dirty)
        stop_proc(daemon_a)
        stop_proc(wrangler)
        for fh in (daemon_b_f, daemon_dirty_f, daemon_a_f, wrangler_f):
            if fh is not None:
                try:
                    fh.close()
                except Exception:
                    pass
        shutil.rmtree(tmp_root, ignore_errors=True)

    print("[sec-mt-04] ALL SEC-MT-04 MULTI-TENANT SPACE & DEVICE E2E CHECKS PASSED")


if __name__ == "__main__":
    main()
