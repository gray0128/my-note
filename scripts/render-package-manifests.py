#!/usr/bin/env python3
"""Deterministic Homebrew Formula, Homebrew Cask, and Arch Linux AUR manifest generator (D13 / ADR-09).

Zero external dependencies (Python 3.10+ standard library).
Generates:
  - `mynote.rb`     (Homebrew Formula for macOS arm64 + Linux x86_64/arm64)
  - `mynote-app.rb` (Homebrew Cask for `MyNote-aarch64-apple-darwin.zip`)
  - `PKGBUILD`      (Arch Linux AUR `mynote-bin` installing `/usr/bin/mynote` & `/usr/lib/systemd/user/mynote-daemon.service`)
  - `.SRCINFO`      (Arch Linux AUR `.SRCINFO` metadata)

Includes `--selftest` with mutant validation checks and an end-to-end local `ThreadingHTTPServer`
harness testing `deploy/install.sh` across tampered SHA-256, fresh install (`mynote.db` absent),
and initialized upgrade (`mynote.prev` backup + installed plugin refresh + `plugin_options.json` preservation).
"""

from __future__ import annotations

import argparse
import hashlib
import http.server
import io
import os
import platform
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

SEMVER_RX = re.compile(
    r"^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$"
)
SHA256_RX = re.compile(r"^[0-9a-f]{64}$")
REPO_RX = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")

ASSET_DARWIN_ARM64 = "mynote-aarch64-apple-darwin.tar.gz"
ASSET_LINUX_X64 = "mynote-x86_64-unknown-linux-gnu.tar.gz"
ASSET_LINUX_ARM64 = "mynote-aarch64-unknown-linux-gnu.tar.gz"
ASSET_MACOS_APP = "MyNote-aarch64-apple-darwin.zip"

REQUIRED_MANIFEST_ASSETS = (
    ASSET_DARWIN_ARM64,
    ASSET_LINUX_X64,
    ASSET_LINUX_ARM64,
    ASSET_MACOS_APP,
)


def parse_cargo_workspace_version(cargo_toml_path: Path) -> str:
    in_ws_pkg = False
    for raw in cargo_toml_path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if line.startswith("["):
            in_ws_pkg = line == "[workspace.package]"
            continue
        if in_ws_pkg:
            m = re.match(r'^version\s*=\s*"([^"]+)"', line)
            if m:
                return m.group(1)
    raise ValueError(f"failed to locate [workspace.package] version in {cargo_toml_path}")


def normalize_version(raw_version: str) -> tuple[str, str]:
    """Return `(bare_version, v_tag)` after strict SemVer validation."""
    trimmed = raw_version.strip()
    m = SEMVER_RX.match(trimmed)
    if not m:
        raise ValueError(f"invalid SemVer version: {raw_version!r}")
    bare = trimmed[1:] if trimmed.startswith("v") else trimmed
    bare_no_build = bare.split("+", 1)[0]
    return bare_no_build, f"v{bare_no_build}"


def parse_sha256sums(sums_text: str) -> dict[str, str]:
    """Parse standard `SHA256SUMS.txt` lines into `{asset_name: sha256_hex}`."""
    mapping: dict[str, str] = {}
    for lineno, raw_line in enumerate(sums_text.splitlines(), start=1):
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split(None, 1)
        if len(parts) != 2:
            raise ValueError(f"malformed SHA256SUMS line {lineno}: {raw_line!r}")
        digest = parts[0].lower()
        if not SHA256_RX.match(digest):
            raise ValueError(f"invalid SHA-256 digest on line {lineno}: {parts[0]!r}")
        name = parts[1].strip()
        if name.startswith("*"):
            name = name[1:]
        if name.startswith("./"):
            name = name[2:]
        if not name or "/" in name or "\\" in name:
            raise ValueError(f"invalid asset filename on line {lineno}: {parts[1]!r}")
        if name in mapping:
            raise ValueError(f"duplicate checksum entry for {name!r} on line {lineno}")
        mapping[name] = digest

    missing = [asset for asset in REQUIRED_MANIFEST_ASSETS if asset not in mapping]
    if missing:
        raise ValueError(f"SHA256SUMS.txt is missing required release assets: {missing}")
    return mapping


def render_manifests(
    *,
    version: str,
    checksums: dict[str, str],
    repo: str = "gray0128/my-note",
    pkgrel: int = 1,
) -> dict[str, str]:
    """Deterministically render `mynote.rb`, `mynote-app.rb`, `PKGBUILD`, and `.SRCINFO`."""
    if not REPO_RX.match(repo):
        raise ValueError(f"invalid GitHub repository slug: {repo!r}")
    if pkgrel < 1:
        raise ValueError(f"pkgrel must be >= 1, got {pkgrel}")

    bare_ver, tag = normalize_version(version)
    for req_asset in REQUIRED_MANIFEST_ASSETS:
        digest = checksums.get(req_asset, "")
        if not SHA256_RX.match(digest):
            raise ValueError(f"missing or invalid 64-hex SHA-256 for {req_asset!r}")

    homepage = f"https://github.com/{repo}"
    dl_base = f"{homepage}/releases/download/{tag}"

    sha_darwin = checksums[ASSET_DARWIN_ARM64]
    sha_linux_x64 = checksums[ASSET_LINUX_X64]
    sha_linux_arm64 = checksums[ASSET_LINUX_ARM64]
    sha_macos_app = checksums[ASSET_MACOS_APP]

    formula_rb = f"""# typed: strict
# frozen_string_literal: true

class Mynote < Formula
  desc "Local-first block scratchpad with E2EE sync and formatting"
  homepage "{homepage}"
  version "{bare_ver}"
  license "MIT"

  on_macos do
    on_arm do
      url "{dl_base}/{ASSET_DARWIN_ARM64}"
      sha256 "{sha_darwin}"
    end
  end

  on_linux do
    on_intel do
      url "{dl_base}/{ASSET_LINUX_X64}"
      sha256 "{sha_linux_x64}"
    end
    on_arm do
      url "{dl_base}/{ASSET_LINUX_ARM64}"
      sha256 "{sha_linux_arm64}"
    end
  end

  def install
    stage_root = File.exist?("mynote") ? "." : (Dir["mynote-*"].first || ".")
    bin.install "#{{stage_root}}/mynote"
    bin.install "#{{stage_root}}/mynote-desktop" if File.exist?("#{{stage_root}}/mynote-desktop")
    pkgshare.install "#{{stage_root}}/skill" if Dir.exist?("#{{stage_root}}/skill")
    pkgshare.install "#{{stage_root}}/deploy" if Dir.exist?("#{{stage_root}}/deploy")
    pkgshare.install "#{{stage_root}}/plugins" if Dir.exist?("#{{stage_root}}/plugins")
  end

  service do
    run [opt_bin/"mynote", "daemon"]
    keep_alive successful_exit: false
    process_type :interactive
    environment_variables RUST_LOG: "info"
    log_path var/"log/mynote/daemon.out.log"
    error_log_path var/"log/mynote/daemon.err.log"
  end

  def caveats
    <<~EOS
      Complete initial setup before starting the background daemon on a new machine:
        mynote device bootstrap --url <your-worker-url>
        # or: mynote space create <mynote-invite:v1:...>
        # or: mynote device claim
      Then start the background daemon and launch the local UI:
        brew services start mynote
        mynote open
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{{bin}}/mynote --version")
  end
end
"""

    cask_rb = f"""cask "mynote-app" do
  version "{bare_ver}"
  sha256 "{sha_macos_app}"

  url "{dl_base}/{ASSET_MACOS_APP}"
  name "MyNote"
  desc "Native GPUI desktop workbench for my-note"
  homepage "{homepage}"

  depends_on arch: :arm64
  depends_on macos: ">= :ventura"

  app "MyNote.app"

  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{{appdir}}/MyNote.app"],
                   must_succeed: false
  end

  caveats <<~EOS
    MyNote.app connects to the local mynote daemon over 0600 daemon.sock.
    Install the CLI and background daemon with:
      brew install gray0128/tap/mynote
  EOS

  zap trash: [
    "~/Library/Application Support/dev.mynote.desktop",
    "~/Library/Preferences/com.mynote.shell.plist",
  ]
end
"""

    arch_pkgver = bare_ver.replace("-", "_")
    url_linux_x64 = f"{dl_base}/{ASSET_LINUX_X64}"
    url_linux_arm64 = f"{dl_base}/{ASSET_LINUX_ARM64}"

    pkgbuild = f"""# Maintainer: gray0128 <https://github.com/{repo}>
pkgname=mynote-bin
_pkgname=mynote
pkgver={arch_pkgver}
_upstream_ver={bare_ver}
pkgrel={pkgrel}
pkgdesc="Local-first block scratchpad with E2EE sync, Vault blocks, and CLI"
arch=('x86_64' 'aarch64')
url="{homepage}"
license=('MIT')
depends=('gcc-libs' 'glibc')
provides=('mynote')
conflicts=('mynote')
options=('!strip')
source_x86_64=("mynote-${{_upstream_ver}}-x86_64.tar.gz::{homepage}/releases/download/v${{_upstream_ver}}/{ASSET_LINUX_X64}")
source_aarch64=("mynote-${{_upstream_ver}}-aarch64.tar.gz::{homepage}/releases/download/v${{_upstream_ver}}/{ASSET_LINUX_ARM64}")
sha256sums_x86_64=('{sha_linux_x64}')
sha256sums_aarch64=('{sha_linux_arm64}')

package() {{
  local _target
  case "${{CARCH}}" in
    x86_64)  _target="x86_64-unknown-linux-gnu" ;;
    aarch64) _target="aarch64-unknown-linux-gnu" ;;
    *)       echo "Unsupported architecture: ${{CARCH}}" >&2; return 1 ;;
  esac

  local _stage="${{srcdir}}/mynote-${{_target}}"
  install -Dm755 "${{_stage}}/mynote" "${{pkgdir}}/usr/bin/mynote"
  if [ -f "${{_stage}}/mynote-desktop" ]; then
    install -Dm755 "${{_stage}}/mynote-desktop" "${{pkgdir}}/usr/bin/mynote-desktop"
  fi
  if [ -f "${{_stage}}/deploy/linux/dev.mynote.desktop.desktop" ]; then
    install -Dm644 "${{_stage}}/deploy/linux/dev.mynote.desktop.desktop" "${{pkgdir}}/usr/share/applications/dev.mynote.desktop.desktop"
  fi
  if [ -f "${{_stage}}/deploy/linux/dev.mynote.desktop.svg" ]; then
    install -Dm644 "${{_stage}}/deploy/linux/dev.mynote.desktop.svg" "${{pkgdir}}/usr/share/icons/hicolor/scalable/apps/dev.mynote.desktop.svg"
  fi
  install -Dm644 "${{_stage}}/deploy/systemd/mynote-daemon.service" "${{pkgdir}}/usr/lib/systemd/user/mynote-daemon.service"
  install -Dm644 "${{_stage}}/deploy/hyprland/mynote.conf" "${{pkgdir}}/usr/share/mynote/hyprland/mynote.conf"
  install -Dm644 "${{_stage}}/skill/SKILL.md" "${{pkgdir}}/usr/share/mynote/skill/SKILL.md"
  install -Dm644 "${{_stage}}/README.md" "${{pkgdir}}/usr/share/doc/${{pkgname}}/README.md"

  if [ -d "${{_stage}}/plugins" ]; then
    install -dm755 "${{pkgdir}}/usr/share/mynote/plugins"
    cp -r "${{_stage}}/plugins/." "${{pkgdir}}/usr/share/mynote/plugins/"
  fi
}}
"""

    srcinfo = (
        "pkgbase = mynote-bin\n"
        "\tpkgdesc = Local-first block scratchpad with E2EE sync, Vault blocks, and CLI\n"
        f"\tpkgver = {arch_pkgver}\n"
        f"\tpkgrel = {pkgrel}\n"
        f"\turl = {homepage}\n"
        "\tarch = x86_64\n"
        "\tarch = aarch64\n"
        "\tlicense = MIT\n"
        "\tdepends = gcc-libs\n"
        "\tdepends = glibc\n"
        "\tprovides = mynote\n"
        "\tconflicts = mynote\n"
        "\toptions = !strip\n"
        f"\tsource_x86_64 = mynote-{bare_ver}-x86_64.tar.gz::{url_linux_x64}\n"
        f"\tsha256sums_x86_64 = {sha_linux_x64}\n"
        f"\tsource_aarch64 = mynote-{bare_ver}-aarch64.tar.gz::{url_linux_arm64}\n"
        f"\tsha256sums_aarch64 = {sha_linux_arm64}\n"
        "\n"
        "pkgname = mynote-bin\n"
    )

    return {
        "mynote.rb": formula_rb,
        "mynote-app.rb": cask_rb,
        "PKGBUILD": pkgbuild,
        ".SRCINFO": srcinfo,
    }


def write_manifests(out_dir: Path, rendered: dict[str, str]) -> list[Path]:
    out_dir.mkdir(parents=True, exist_ok=True)
    written: list[Path] = []
    for filename in ("mynote.rb", "mynote-app.rb", "PKGBUILD", ".SRCINFO"):
        dst = out_dir / filename
        dst.write_text(rendered[filename], encoding="utf-8", newline="\n")
        written.append(dst)
    return written


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _build_mock_unix_tarball(target: str, version: str) -> bytes:
    """Create an in-memory `mynote-<target>.tar.gz` matching production release layout."""
    buf = io.BytesIO()
    stage_prefix = f"mynote-{target}"

    def add_entry(rel_path: str, payload: bytes, mode: int = 0o644) -> None:
        info = tarfile.TarInfo(name=f"{stage_prefix}/{rel_path}")
        info.size = len(payload)
        info.mode = mode
        info.mtime = 1700000000
        tf.addfile(info, io.BytesIO(payload))

    bin_stub = (
        "#!/bin/sh\n"
        "set -eu\n"
        'if [ "${1:-}" = "--version" ] || [ "${1:-}" = "-V" ]; then\n'
        f'  printf "mynote {version}\\n"\n'
        "  exit 0\n"
        "fi\n"
        'printf "unexpected mock invocation: %s\\n" "$*" >&2\n'
        "exit 2\n"
    ).encode("utf-8")

    plist_template = (ROOT / "deploy" / "launchd" / "com.mynote.daemon.plist").read_bytes()
    systemd_template = (ROOT / "deploy" / "systemd" / "mynote-daemon.service").read_bytes()
    install_script = (ROOT / "deploy" / "install.sh").read_bytes()

    calc_toml = (
        f'schema_version = 1\nid = "calc"\nname = "Calculator"\nversion = "{version}"\n'
        'runtime = "wasm"\nslots = ["transform"]\n[entry]\nwasm = "calc.wasm"\n'
    ).encode("utf-8")
    calc_wasm = f"mock-wasm-calc-{version}\n".encode("utf-8")

    json_toml = (
        f'schema_version = 1\nid = "json-inspect"\nname = "JSON Inspect"\nversion = "{version}"\n'
        'runtime = "wasm"\nslots = ["inspector"]\n[entry]\nwasm = "json_inspect.wasm"\n'
    ).encode("utf-8")
    json_wasm = f"mock-wasm-json-inspect-{version}\n".encode("utf-8")

    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
        add_entry("mynote", bin_stub, mode=0o755)
        add_entry("deploy/install.sh", install_script, mode=0o755)
        add_entry("deploy/launchd/com.mynote.daemon.plist", plist_template, mode=0o644)
        add_entry("deploy/systemd/mynote-daemon.service", systemd_template, mode=0o644)
        add_entry("plugins/calc/plugin.toml", calc_toml, mode=0o644)
        add_entry("plugins/calc/calc.wasm", calc_wasm, mode=0o644)
        add_entry("plugins/json-inspect/plugin.toml", json_toml, mode=0o644)
        add_entry("plugins/json-inspect/json_inspect.wasm", json_wasm, mode=0o644)
        add_entry("skill/SKILL.md", b"# mock skill\n", mode=0o644)
        add_entry("README.md", b"# mock readme\n", mode=0o644)

    return buf.getvalue()


def _build_mock_macos_app_zip(version: str) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, mode="w", compression=zipfile.ZIP_DEFLATED) as zf:
        zf.writestr(
            "MyNote.app/Contents/Info.plist",
            f"<plist><dict><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>\n",
        )
        zf.writestr("MyNote.app/Contents/MacOS/MyNote", f"#!/bin/sh\necho MyNoteApp {version}\n")
    return buf.getvalue()


def run_selftest() -> int:
    install_sh = ROOT / "deploy" / "install.sh"
    if not install_sh.is_file():
        print(f"[manifest-selftest] FAIL: missing {install_sh}", file=sys.stderr)
        return 1

    base_tmp = Path(tempfile.mkdtemp(prefix="mynote-d13-selftest-"))
    try:
        # --- 1. Mutant & boundary checks on SHA256SUMS + SemVer ---
        tar_darwin = _build_mock_unix_tarball("aarch64-apple-darwin", "0.6.0")
        tar_linux_x64 = _build_mock_unix_tarball("x86_64-unknown-linux-gnu", "0.6.0")
        tar_linux_arm64 = _build_mock_unix_tarball("aarch64-unknown-linux-gnu", "0.6.0")
        zip_macos_app = _build_mock_macos_app_zip("0.6.0")
        zip_win_mock = b"PK-mock-windows-bundle"

        valid_sums_lines = [
            f"{_sha256_bytes(tar_darwin)}  {ASSET_DARWIN_ARM64}",
            f"{_sha256_bytes(tar_linux_x64)}  {ASSET_LINUX_X64}",
            f"{_sha256_bytes(tar_linux_arm64)}  {ASSET_LINUX_ARM64}",
            f"{_sha256_bytes(zip_macos_app)}  {ASSET_MACOS_APP}",
            f"{_sha256_bytes(zip_win_mock)}  mynote-x86_64-pc-windows-msvc.zip",
        ]
        valid_sums_text = "\n".join(valid_sums_lines) + "\n"
        parsed = parse_sha256sums(valid_sums_text)

        # Negative controls: missing asset, short hash, bad SemVer
        for label, fn in (
            ("missing-asset", lambda: parse_sha256sums("\n".join(valid_sums_lines[:2]))),
            ("bad-sha256", lambda: parse_sha256sums(f"deadbeef  {ASSET_DARWIN_ARM64}\n")),
            ("bad-semver", lambda: render_manifests(version="not-a-semver", checksums=parsed)),
        ):
            try:
                fn()
                print(f"[manifest-selftest] FAIL: negative control '{label}' unexpectedly succeeded", file=sys.stderr)
                return 1
            except ValueError:
                pass

        # --- 2. Deterministic rendering check ---
        out_a = base_tmp / "manifests_a"
        out_b = base_tmp / "manifests_b"
        write_manifests(out_a, render_manifests(version="v0.6.0", checksums=parsed))
        write_manifests(out_b, render_manifests(version="0.6.0", checksums=parsed))

        for name in ("mynote.rb", "mynote-app.rb", "PKGBUILD", ".SRCINFO"):
            bytes_a = (out_a / name).read_bytes()
            bytes_b = (out_b / name).read_bytes()
            if not bytes_a or bytes_a != bytes_b:
                print(f"[manifest-selftest] FAIL: non-deterministic output for {name}", file=sys.stderr)
                return 1

        pkgbuild_txt = (out_a / "PKGBUILD").read_text(encoding="utf-8")
        if '"/usr/bin/mynote"' not in pkgbuild_txt and "${pkgdir}/usr/bin/mynote" not in pkgbuild_txt:
            print("[manifest-selftest] FAIL: PKGBUILD missing /usr/bin/mynote root target", file=sys.stderr)
            return 1
        if "${pkgdir}/usr/lib/systemd/user/mynote-daemon.service" not in pkgbuild_txt:
            print("[manifest-selftest] FAIL: PKGBUILD missing systemd user service path", file=sys.stderr)
            return 1

        # --- 3. Local HTTP server end-to-end verification of `deploy/install.sh` ---
        tampered_sums_lines = [
            f"{'0' * 64}  {ASSET_DARWIN_ARM64}",
            f"{'0' * 64}  {ASSET_LINUX_X64}",
            f"{'0' * 64}  {ASSET_LINUX_ARM64}",
            f"{'0' * 64}  {ASSET_MACOS_APP}",
        ]
        tampered_sums_text = "\n".join(tampered_sums_lines) + "\n"

        routes: dict[str, bytes] = {
            f"/releases/download/v0.6.0/{ASSET_DARWIN_ARM64}": tar_darwin,
            f"/releases/download/v0.6.0/{ASSET_LINUX_X64}": tar_linux_x64,
            f"/releases/download/v0.6.0/{ASSET_LINUX_ARM64}": tar_linux_arm64,
            f"/releases/download/v0.6.0/{ASSET_MACOS_APP}": zip_macos_app,
            "/releases/download/v0.6.0/SHA256SUMS.txt": valid_sums_text.encode("utf-8"),
            f"/releases/download/v0.6.0-tampered/{ASSET_DARWIN_ARM64}": tar_darwin,
            f"/releases/download/v0.6.0-tampered/{ASSET_LINUX_X64}": tar_linux_x64,
            f"/releases/download/v0.6.0-tampered/{ASSET_LINUX_ARM64}": tar_linux_arm64,
            f"/releases/download/v0.6.0-tampered/{ASSET_MACOS_APP}": zip_macos_app,
            "/releases/download/v0.6.0-tampered/SHA256SUMS.txt": tampered_sums_text.encode("utf-8"),
            f"/releases/download/v0.6.0-empty/{ASSET_DARWIN_ARM64}": b"",
            f"/releases/download/v0.6.0-empty/{ASSET_LINUX_X64}": b"",
            f"/releases/download/v0.6.0-empty/{ASSET_LINUX_ARM64}": b"",
            "/releases/download/v0.6.0-empty/SHA256SUMS.txt": valid_sums_text.encode("utf-8"),
        }

        class ReleaseHandler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format: str, *args: object) -> None:  # noqa: A002
                return

            def _serve(self, head_only: bool) -> None:
                path = self.path.split("?", 1)[0]
                if path == "/releases/latest":
                    self.send_response(302)
                    self.send_header("Location", "/releases/tag/v0.6.0")
                    self.end_headers()
                    return
                if path == "/releases/tag/v0.6.0":
                    body = b"ok\n"
                    self.send_response(200)
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    if not head_only:
                        self.wfile.write(body)
                    return
                payload = routes.get(path)
                if payload is None:
                    self.send_response(404)
                    self.end_headers()
                    return
                self.send_response(200)
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                if not head_only:
                    self.wfile.write(payload)

            def do_HEAD(self) -> None:  # noqa: N802
                self._serve(head_only=True)

            def do_GET(self) -> None:  # noqa: N802
                self._serve(head_only=False)

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), ReleaseHandler)
        port = server.server_address[1]
        base_url = f"http://127.0.0.1:{port}/releases"
        srv_thread = threading.Thread(target=server.serve_forever, daemon=True)
        srv_thread.start()

        try:
            old_bin_bytes = (
                "#!/bin/sh\n"
                'if [ "${1:-}" = "--version" ]; then echo "mynote 0.5.9"; exit 0; fi\n'
                "exit 2\n"
            ).encode("utf-8")

            def run_install(sandbox: Path, extra_args: list[str]) -> subprocess.CompletedProcess[str]:
                home_dir = sandbox / "home"
                home_dir.mkdir(parents=True, exist_ok=True)
                env = os.environ.copy()
                env["HOME"] = str(home_dir)
                env["MYNOTE_LAUNCHD_DIR"] = str(home_dir / "Library" / "LaunchAgents")
                env["MYNOTE_APPLICATIONS_DIR"] = str(sandbox / "Applications")
                env.pop("MYNOTE_DATA_DIR", None)
                env.pop("XDG_DATA_HOME", None)
                env.pop("XDG_CONFIG_HOME", None)
                if platform.system() not in ("Darwin", "Linux"):
                    env["MYNOTE_INSTALL_TARGET"] = "x86_64-unknown-linux-gnu"
                return subprocess.run(
                    ["/bin/sh", str(install_sh), *extra_args],
                    env=env,
                    capture_output=True,
                    text=True,
                    timeout=30,
                    check=False,
                )

            # --- Case A: Tampered SHA-256 & 0-byte archive must fail with zero side effects ---
            sb_a = base_tmp / "case_a"
            bin_a = sb_a / "bin"
            data_a = sb_a / "data"
            cfg_a = sb_a / "config"
            bin_a.mkdir(parents=True, exist_ok=True)
            existing_bin_a = bin_a / "mynote"
            existing_bin_a.write_bytes(old_bin_bytes)
            existing_bin_a.chmod(0o755)

            for bad_tag in ("v0.6.0-tampered", "v0.6.0-empty"):
                res_a = run_install(
                    sb_a,
                    [
                        "--version",
                        bad_tag,
                        "--base-url",
                        base_url,
                        "--bin-dir",
                        str(bin_a),
                        "--data-dir",
                        str(data_a),
                        "--config-dir",
                        str(cfg_a),
                        "--no-service-restart",
                    ],
                )
                if res_a.returncode == 0:
                    print(f"[manifest-selftest] FAIL Case A ({bad_tag}): expected non-zero exit!", file=sys.stderr)
                    return 1
                if existing_bin_a.read_bytes() != old_bin_bytes:
                    print(f"[manifest-selftest] FAIL Case A ({bad_tag}): existing binary modified!", file=sys.stderr)
                    return 1
                if data_a.exists():
                    print(f"[manifest-selftest] FAIL Case A ({bad_tag}): data_dir created on failure!", file=sys.stderr)
                    return 1

            # --- Case B: Fresh machine (`mynote.db` absent) + implicit latest tag resolution ---
            sb_b = base_tmp / "case_b"
            bin_b = sb_b / "bin"
            data_b = sb_b / "data"
            cfg_b = sb_b / "config"
            res_b = run_install(
                sb_b,
                [
                    "--base-url",
                    base_url,
                    "--bin-dir",
                    str(bin_b),
                    "--data-dir",
                    str(data_b),
                    "--config-dir",
                    str(cfg_b),
                    "--no-service-restart",
                ],
            )
            if res_b.returncode != 0:
                print(
                    f"[manifest-selftest] FAIL Case B: rc={res_b.returncode}\nstdout={res_b.stdout}\nstderr={res_b.stderr}",
                    file=sys.stderr,
                )
                return 1
            installed_b = bin_b / "mynote"
            if not installed_b.is_file() or not (installed_b.stat().st_mode & stat.S_IXUSR):
                print("[manifest-selftest] FAIL Case B: binary missing or not executable", file=sys.stderr)
                return 1
            ver_b = subprocess.check_output([str(installed_b), "--version"], text=True).strip()
            if ver_b != "mynote 0.6.0":
                print(f"[manifest-selftest] FAIL Case B: unexpected version {ver_b!r}", file=sys.stderr)
                return 1
            if (data_b / "mynote.db").exists() or data_b.exists():
                print("[manifest-selftest] FAIL Case B: fresh install created data_dir / mynote.db!", file=sys.stderr)
                return 1

            # --- Case C: Initialized machine (`mynote.db` + `calc` plugin + `plugin_options.json`) ---
            sb_c = base_tmp / "case_c"
            bin_c = sb_c / "bin"
            data_c = sb_c / "data"
            cfg_c = sb_c / "config"
            bin_c.mkdir(parents=True, exist_ok=True)
            data_c.mkdir(parents=True, exist_ok=True)
            calc_dir = cfg_c / "mynote" / "plugins" / "calc"
            calc_dir.mkdir(parents=True, exist_ok=True)

            (bin_c / "mynote").write_bytes(old_bin_bytes)
            (bin_c / "mynote").chmod(0o755)
            (data_c / "mynote.db").write_bytes(b"SQLite format 3\x00mock-db")
            options_bytes = b'{"calc":{"precision":4}}\n'
            (data_c / "plugin_options.json").write_bytes(options_bytes)
            (calc_dir / "plugin.toml").write_text('version = "0.5.9"\n', encoding="utf-8")
            (calc_dir / "calc.wasm").write_bytes(b"old-wasm-0.5.9\n")

            extra_c = [
                "--version",
                "v0.6.0",
                "--base-url",
                base_url,
                "--bin-dir",
                str(bin_c),
                "--data-dir",
                str(data_c),
                "--config-dir",
                str(cfg_c),
                "--no-service-restart",
            ]
            if platform.system() == "Darwin" and platform.machine() in ("arm64", "aarch64"):
                extra_c.append("--with-macos-app")

            res_c = run_install(sb_c, extra_c)
            if res_c.returncode != 0:
                print(
                    f"[manifest-selftest] FAIL Case C: rc={res_c.returncode}\nstdout={res_c.stdout}\nstderr={res_c.stderr}",
                    file=sys.stderr,
                )
                return 1

            ver_c = subprocess.check_output([str(bin_c / "mynote"), "--version"], text=True).strip()
            if ver_c != "mynote 0.6.0":
                print(f"[manifest-selftest] FAIL Case C: expected 'mynote 0.6.0', got {ver_c!r}", file=sys.stderr)
                return 1
            prev_backup = data_c / "backups" / "mynote.prev"
            if not prev_backup.is_file() or prev_backup.read_bytes() != old_bin_bytes:
                print("[manifest-selftest] FAIL Case C: backups/mynote.prev missing or content mismatch", file=sys.stderr)
                return 1
            if 'version = "0.6.0"' not in (calc_dir / "plugin.toml").read_text(encoding="utf-8"):
                print("[manifest-selftest] FAIL Case C: installed plugin calc/plugin.toml not refreshed", file=sys.stderr)
                return 1
            if (calc_dir / "calc.wasm").read_bytes() != b"mock-wasm-calc-0.6.0\n":
                print("[manifest-selftest] FAIL Case C: installed plugin calc.wasm not refreshed", file=sys.stderr)
                return 1
            if (cfg_c / "mynote" / "plugins" / "json-inspect").exists():
                print(
                    "[manifest-selftest] FAIL Case C: unchosen official plugin json-inspect was force-installed!",
                    file=sys.stderr,
                )
                return 1
            if (data_c / "plugin_options.json").read_bytes() != options_bytes:
                print("[manifest-selftest] FAIL Case C: plugin_options.json was altered!", file=sys.stderr)
                return 1
            if platform.system() == "Darwin" and platform.machine() in ("arm64", "aarch64"):
                app_info = sb_c / "Applications" / "MyNote.app" / "Contents" / "Info.plist"
                if not app_info.is_file() or "<string>0.6.0</string>" not in app_info.read_text(encoding="utf-8"):
                    print("[manifest-selftest] FAIL Case C: MyNote.app was not unpacked properly", file=sys.stderr)
                    return 1

            # --- Case D: `--dry-run` leaves filesystem completely untouched ---
            sb_d = base_tmp / "case_d"
            res_d = run_install(
                sb_d,
                [
                    "--version",
                    "v0.6.0",
                    "--base-url",
                    base_url,
                    "--bin-dir",
                    str(sb_d / "bin"),
                    "--data-dir",
                    str(sb_d / "data"),
                    "--config-dir",
                    str(sb_d / "config"),
                    "--dry-run",
                ],
            )
            if res_d.returncode != 0 or (sb_d / "bin").exists() or (sb_d / "data").exists():
                print("[manifest-selftest] FAIL Case D: --dry-run failed or mutated target dirs", file=sys.stderr)
                return 1
        finally:
            server.shutdown()
            server.server_close()

        print(
            "[manifest-selftest] PASS: deterministic Formula/Cask/PKGBUILD/.SRCINFO + "
            "install.sh Cases A/B/C/D (SHA-256 reject, fresh no-DB, upgrade backup + plugin refresh)"
        )
        return 0
    finally:
        shutil.rmtree(base_tmp, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Render Homebrew Formula, Homebrew Cask, and Arch AUR PKGBUILD/.SRCINFO manifests."
    )
    parser.add_argument(
        "--version",
        default=None,
        help="Release version or tag (e.g. v0.6.0); defaults to Cargo.toml workspace version",
    )
    parser.add_argument("--sha256sums", default=None, help="Path to SHA256SUMS.txt")
    parser.add_argument("--out-dir", default=None, help="Output directory for rendered manifest files")
    parser.add_argument("--repo", default="gray0128/my-note", help="GitHub owner/repo slug")
    parser.add_argument("--pkgrel", type=int, default=1, help="Arch Linux PKGBUILD pkgrel (default: 1)")
    parser.add_argument("--selftest", action="store_true", help="Run deterministic & end-to-end installer self-tests")
    args = parser.parse_args()

    if args.selftest:
        return run_selftest()

    if not args.sha256sums or not args.out_dir:
        parser.error("--sha256sums and --out-dir are required unless --selftest is passed")

    version = args.version or parse_cargo_workspace_version(ROOT / "Cargo.toml")
    sums_path = Path(args.sha256sums)
    if not sums_path.is_file():
        print(f"render-package-manifests: missing SHA256SUMS file: {sums_path}", file=sys.stderr)
        return 1

    try:
        checksums = parse_sha256sums(sums_path.read_text(encoding="utf-8"))
        rendered = render_manifests(
            version=version,
            checksums=checksums,
            repo=args.repo,
            pkgrel=args.pkgrel,
        )
        written = write_manifests(Path(args.out_dir), rendered)
    except ValueError as exc:
        print(f"render-package-manifests: error: {exc}", file=sys.stderr)
        return 1

    for p in written:
        print(f"Rendered {p}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
