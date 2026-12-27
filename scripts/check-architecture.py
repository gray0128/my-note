#!/usr/bin/env python3
"""Tier 0 static architecture, complexity budget, and security/UX boundary guard for my-note (`ARCH-01`..`ARCH-16`).

Zero external dependencies (Python 3.10+ standard library).
Includes `--selftest` mutant verification (`ARCH-01`..`ARCH-16`) per `eval-harness` Law 3.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

IGNORED_WALK_DIRS = frozenset({
    ".git",
    "__pycache__",
    "target",
    "node_modules",
    "dist",
    "dist-pwa",
    "pkg",
    "pkg-pwa",
    ".wrangler",
    ".vite",
    "coverage",
})

FORBIDDEN_CORE_DEPS = {
    "tokio",
    "rusqlite",
    "reqwest",
    "axum",
    "web-sys",
    "js-sys",
    "wasm-bindgen",
    "fs2",
    "tokio-tungstenite",
}

FORBIDDEN_CORE_STD_PATTERNS = [
    (re.compile(r"\bstd::fs\b"), "std::fs"),
    (re.compile(r"\bstd::net\b"), "std::net"),
    (re.compile(r"\bstd::process\b"), "std::process"),
    (re.compile(r"\bSystemTime::now\b"), "SystemTime::now"),
    (re.compile(r"\bInstant::now\b"), "Instant::now"),
]

FORBIDDEN_UI_EMOJIS = ("🔒", "🔓", "⚡", "⚠", "🖼")
FORBIDDEN_FONT_CDN_RE = re.compile(
    r"https?://(?:fonts\.googleapis\.com|fonts\.gstatic\.com|cdn\.jsdelivr\.net|unpkg\.com)\b",
    re.I,
)

SYNC_CORE_FILES = (
    "sync.rs",
    "materialize.rs",
    "keys.rs",
    "hlc.rs",
    "fractional_index.rs",
)

CLOUD_CF_MAX_LOC = 1250
SYNC_CORE_MAX_LOC = 3000
DO_SQL_MAX_BIND_PARAMS = 100
WASM_PLUGIN_MAX_BYTES = 50 * 1024

# ARCH-16: Monotonic shrink-only production source LOC ratchet (excludes `#[cfg(test)] mod tests`,
# dedicated test files, simulation harnesses, WASM generated bindings, and `i18n` string tables).
SOURCE_LOC_HARD_CAP = 1200
SOURCE_LOC_BASELINES: dict[str, int] = {
    "crates/mynote-cli/src/runner.rs": 3965,
    "crates/mynote-cli/src/daemon.rs": 3831,
    "crates/mynote-store/src/m2_vault_shred.rs": 3391,
    "crates/mynote-cli/src/sync_client.rs": 3352,
    "web/src/pwa/pwaApp.ts": 2957,
    "crates/mynote-cli/src/clipboard.rs": 2830,
    "crates/mynote-cli/src/daemon_clip.rs": 2144,
    "crates/mynote-cli/src/wasm_host.rs": 1985,
    "crates/mynote-desktop/src/platform_shell.rs": 1920,
    "crates/mynote-cli/src/exec_host.rs": 1893,
    "crates/mynote-desktop/src/daemon_workbench/render_cards.rs": 1729,
    "crates/mynote-desktop/src/workbench_overlays/palette.rs": 1546,
    "crates/mynote-desktop/src/daemon_workbench/input_and_capture.rs": 1527,
    "crates/mynote-desktop/src/daemon_workbench/render_chrome.rs": 1515,
    "crates/mynote-core/src/sync.rs": 1506,
    "web/src/render/diagram.ts": 1459,
    "crates/mynote-cli/src/runner_clip.rs": 1429,
    "crates/mynote-desktop/src/macos_shell.rs": 1396,
    "crates/mynote-desktop/src/theme.rs": 1389,
    "crates/mynote-cli/src/daemon_piclist.rs": 1346,
    "crates/mynote-cli/src/daemon_devices.rs": 1321,
    "crates/mynote-desktop/src/workbench_panels/plugins.rs": 1305,
    "crates/mynote-core/src/snapshot.rs": 1270,
    "crates/mynote-desktop/src/main.rs": 1268,
    "crates/mynote-cli/src/clip_watch.rs": 1265,
    "crates/mynote-store/src/credentials.rs": 1239,
    "crates/mynote-desktop/src/ui.rs": 1219,
}

HEADLESS_WORKSPACE_CRATES = (
    "mynote-core",
    "mynote-store",
    "mynote-ipc-client",
    "mynote-cli",
    "mynote-wasm",
)
FORBIDDEN_DESKTOP_DEPS = {"rusqlite", "mynote-store", "mynote-cli"}
R2_KEY_CATEGORY_PREFIXES = {
    "r2OpsKey": "archives/ops/",
    "r2LatestKeysKey": "archives/keys/latest",
    "r2HistoryKeysKey": "archives/keys/history/",
    "r2SnapshotKey": "snapshots/state/",
    "r2ClipBlobKey": "clip/blobs/",
}


def iter_source_files(base: Path) -> list[Path]:
    """Walk `base` deterministically while pruning build/cache directories in-place."""
    if not base.is_dir():
        return []
    found: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = sorted(d for d in dirnames if d not in IGNORED_WALK_DIRS)
        root_path = Path(dirpath)
        for fname in sorted(filenames):
            p = root_path / fname
            if p.is_file():
                found.append(p)
    return found


def strip_rust_cfg_test_tail(source: str) -> str:
    """Return production prefix before a trailing top-level `#[cfg(test)]` / `#[cfg(all(test, ...))]` module."""
    m = re.search(
        r"(?m)^#\[cfg\((?:test|all\([^)]*\btest\b[^)]*\))\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w*tests\b",
        source,
    )
    if m:
        return source[: m.start()]
    return source


def parse_cargo_workspace_version(cargo_toml: str) -> str | None:
    in_ws_pkg = False
    for raw in cargo_toml.splitlines():
        line = raw.strip()
        if line.startswith("["):
            in_ws_pkg = line == "[workspace.package]"
            continue
        if in_ws_pkg:
            m = re.match(r'^version\s*=\s*"([^"]+)"', line)
            if m:
                return m.group(1)
    return None


def parse_cargo_dep_keys(cargo_toml: str) -> set[str]:
    deps: set[str] = set()
    in_deps = False
    subtable_rx = re.compile(r"^\[(?:target\.[^\]]+\.)?(?:build-)?dependencies\.([A-Za-z0-9_-]+)\]$")
    section_rx = re.compile(r"^\[(?:target\.[^\]]+\.)?(?:build-)?dependencies\]$")
    for raw in cargo_toml.splitlines():
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("["):
            m_sub = subtable_rx.match(line)
            if m_sub:
                deps.add(m_sub.group(1))
                in_deps = False
            else:
                in_deps = bool(section_rx.match(line))
            continue
        if in_deps and "=" in line:
            key = line.split("=", 1)[0].strip().strip('"')
            if key:
                deps.add(key)
    return deps


def iter_sql_exec_calls(ts_source: str) -> list[str]:
    calls: list[str] = []
    needle = ".sql.exec("
    idx = 0
    n = len(ts_source)
    while True:
        pos = ts_source.find(needle, idx)
        if pos == -1:
            break
        start = pos + len(needle)
        depth = 1
        i = start
        quote: str | None = None
        while i < n and depth > 0:
            ch = ts_source[i]
            if quote is not None:
                if ch == "\\":
                    i += 2
                    continue
                if ch == quote:
                    quote = None
            else:
                if ch in ("'", '"', "`"):
                    quote = ch
                elif ch == "/" and i + 1 < n and ts_source[i + 1] == "/":
                    nl = ts_source.find("\n", i + 2)
                    i = n if nl == -1 else nl + 1
                    continue
                elif ch == "/" and i + 1 < n and ts_source[i + 1] == "*":
                    end_c = ts_source.find("*/", i + 2)
                    i = n if end_c == -1 else end_c + 2
                    continue
                elif ch == "(":
                    depth += 1
                elif ch == ")":
                    depth -= 1
                    if depth == 0:
                        calls.append(ts_source[start:i])
                        break
            i += 1
        idx = start
    return calls


def split_first_js_arg(call_args: str) -> tuple[str, str]:
    depth = 0
    quote: str | None = None
    i = 0
    n = len(call_args)
    while i < n:
        ch = call_args[i]
        if quote is not None:
            if ch == "\\":
                i += 2
                continue
            if ch == quote:
                quote = None
        else:
            if ch in ("'", '"', "`"):
                quote = ch
            elif ch in ("(", "[", "{"):
                depth += 1
            elif ch in (")", "]", "}"):
                depth = max(0, depth - 1)
            elif ch == "," and depth == 0:
                return call_args[:i].strip(), call_args[i + 1 :].strip()
        i += 1
    return call_args.strip(), ""


def read_uleb128(buf: bytes, offset: int) -> tuple[int, int]:
    result = 0
    shift = 0
    while True:
        if offset >= len(buf):
            raise ValueError("truncated ULEB128 in WASM binary")
        byte = buf[offset]
        offset += 1
        result |= (byte & 0x7F) << shift
        if (byte & 0x80) == 0:
            return result, offset
        shift += 7
        if shift > 35:
            raise ValueError("ULEB128 overflow in WASM binary")


def count_wasm_imports(wasm_bytes: bytes) -> int:
    if len(wasm_bytes) < 8 or wasm_bytes[:8] != b"\x00asm\x01\x00\x00\x00":
        raise ValueError("invalid WASM v1 magic header")
    offset = 8
    while offset < len(wasm_bytes):
        sec_id = wasm_bytes[offset]
        offset += 1
        sec_len, offset = read_uleb128(wasm_bytes, offset)
        sec_end = offset + sec_len
        if sec_end > len(wasm_bytes):
            raise ValueError(f"truncated WASM section {sec_id}")
        if sec_id == 2:
            import_count, _ = read_uleb128(wasm_bytes, offset)
            return import_count
        offset = sec_end
    return 0


def parse_simple_toml_kv(toml_text: str) -> dict[str, str]:
    kv: dict[str, str] = {}
    for raw in toml_text.splitlines():
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("["):
            break
        if "=" in line:
            k, v = line.split("=", 1)
            kv[k.strip()] = v.strip()
    return kv


def audit_repo(repo: Path) -> list[tuple[str, str]]:
    """Run ARCH-01..ARCH-15 checks against `repo`; return list of `(code, detail)` failures."""
    failures: list[tuple[str, str]] = []

    # ARCH-01: mynote-core Cargo.toml zero I/O or host runtime dependencies
    core_toml_path = repo / "crates" / "mynote-core" / "Cargo.toml"
    if not core_toml_path.exists():
        failures.append(("ARCH-01", f"missing {core_toml_path}"))
    else:
        dep_keys = parse_cargo_dep_keys(core_toml_path.read_text(encoding="utf-8"))
        bad = sorted(dep_keys & FORBIDDEN_CORE_DEPS)
        if bad:
            failures.append(("ARCH-01", f"mynote-core/Cargo.toml contains forbidden I/O deps: {bad}"))

    # ARCH-02: mynote-core non-test, non-sim production code is strictly Sans-I/O & deterministic
    core_src = repo / "crates" / "mynote-core" / "src"
    if core_src.is_dir():
        for rs in (p for p in iter_source_files(core_src) if p.suffix == ".rs"):
            rel = rs.relative_to(repo).as_posix()
            if "/sim/" in rel:
                continue
            prod = strip_rust_cfg_test_tail(rs.read_text(encoding="utf-8"))
            for rx, label in FORBIDDEN_CORE_STD_PATTERNS:
                if rx.search(prod):
                    failures.append(("ARCH-02", f"{rel} uses forbidden non-deterministic/I/O API `{label}`"))

    # ARCH-03: Spike isolation (root `spikes/` never imported or referenced; `docs/spikes/` reports allowed)
    spike_rx = re.compile(r"(?<!docs)(?:^|[\"'/\\])spikes/")
    for sub in ("crates", "web/src", "cloud-cf/src", "evals", "tests"):
        base = repo / sub
        if not base.exists():
            continue
        for p in iter_source_files(base):
            if p.suffix in {".md", ".png", ".wasm"}:
                continue
            rel = p.relative_to(repo).as_posix()
            if rel.startswith("evals/archive/"):
                continue
            txt = p.read_text(encoding="utf-8", errors="ignore")
            if spike_rx.search(txt):
                failures.append(("ARCH-03", f"{rel} references isolated `spikes/` directory"))

    # ARCH-04: Complexity LOC budgets
    cf_src = repo / "cloud-cf" / "src"
    cf_ts_files: list[Path] = []
    if cf_src.is_dir():
        cf_ts_files = [p for p in iter_source_files(cf_src) if p.suffix in {".ts", ".mts", ".js", ".mjs"}]
        cf_loc = sum(len(p.read_text(encoding="utf-8").splitlines()) for p in cf_ts_files)
        if cf_loc > CLOUD_CF_MAX_LOC:
            failures.append(("ARCH-04", f"cloud-cf/src/ LOC={cf_loc} exceeds <= {CLOUD_CF_MAX_LOC} budget"))

    if core_src.is_dir():
        sync_loc = 0
        for fname in SYNC_CORE_FILES:
            fp = core_src / fname
            if fp.is_file():
                sync_loc += len(strip_rust_cfg_test_tail(fp.read_text(encoding="utf-8")).splitlines())
        if sync_loc >= SYNC_CORE_MAX_LOC:
            failures.append(
                ("ARCH-04", f"mynote-core sync core non-test LOC={sync_loc} exceeds < {SYNC_CORE_MAX_LOC} budget")
            )

    # ARCH-05: Anti-302 captive-portal / CF-Access silent-drop guard
    rust_sync_client = repo / "crates" / "mynote-cli" / "src" / "sync_client.rs"
    pwa_cloud_api = repo / "web" / "src" / "pwa" / "cloudApi.ts"
    if not rust_sync_client.is_file() or "Policy::none()" not in rust_sync_client.read_text(encoding="utf-8"):
        failures.append(("ARCH-05", "crates/mynote-cli/src/sync_client.rs missing reqwest redirect::Policy::none()"))
    if not pwa_cloud_api.is_file():
        failures.append(("ARCH-05", "web/src/pwa/cloudApi.ts missing"))
    else:
        api_txt = pwa_cloud_api.read_text(encoding="utf-8")
        fetch_calls = len(re.findall(r"\bfetch\s*\(", api_txt))
        manual_redirects = len(re.findall(r'redirect\s*:\s*["\']manual["\']', api_txt))
        if fetch_calls == 0 or manual_redirects < fetch_calls:
            failures.append(
                (
                    "ARCH-05",
                    f"web/src/pwa/cloudApi.ts has {fetch_calls} fetch() calls but only {manual_redirects} `redirect: \"manual\"` guards",
                )
            )

    # ARCH-06: Web CSP (zero inline <script> body, synchronous PWA anti-FOUC bootstrap) & zero forbidden UI emojis
    for html_name in ("pwa.html",):
        hp = repo / "web" / html_name
        if not hp.is_file():
            failures.append(("ARCH-06", f"missing web/{html_name}"))
            continue
        htxt = hp.read_text(encoding="utf-8")
        if '<script src="/theme-init.js"></script>' not in htxt:
            failures.append(("ARCH-06", f"web/{html_name} missing external `/theme-init.js` anti-FOUC bootstrap"))
        for m in re.finditer(r"<script\b([^>]*)>([\s\S]*?)</script>", htxt, re.I):
            attrs, body = m.group(1), m.group(2)
            if "src=" not in attrs.lower() or body.strip():
                failures.append(("ARCH-06", f"web/{html_name} contains inline <script> violating CSP"))
    t_pwa = repo / "web" / "public-pwa" / "theme-init.js"
    if not t_pwa.is_file():
        failures.append(("ARCH-06", "missing web/public-pwa/theme-init.js"))
    else:
        t_pwa_txt = t_pwa.read_text(encoding="utf-8")
        for req_tok in ("mynote.palette", "quartz_cool", "#FAF8F4", "#171614", "#FAFBFD", "#15181E"):
            if req_tok not in t_pwa_txt:
                failures.append(("ARCH-06", f"web/public-pwa/theme-init.js missing anti-FOUC token `{req_tok}`"))

    web_src = repo / "web" / "src"
    if web_src.is_dir():
        for wp in iter_source_files(web_src):
            if wp.suffix in {".ts", ".tsx", ".css"}:
                wtxt = wp.read_text(encoding="utf-8")
                for emo in FORBIDDEN_UI_EMOJIS:
                    if emo in wtxt:
                        failures.append(
                            ("ARCH-06", f"{wp.relative_to(repo).as_posix()} contains forbidden UI emoji {emo}")
                        )

    # ARCH-07: Version parity across Cargo.toml, web/package.json, cloud-cf/package.json, cloud-share/package.json & D13 client constants
    root_toml = repo / "Cargo.toml"
    web_pkg = repo / "web" / "package.json"
    cf_pkg = repo / "cloud-cf" / "package.json"
    share_pkg = repo / "cloud-share" / "package.json"
    if root_toml.is_file() and web_pkg.is_file() and cf_pkg.is_file() and share_pkg.is_file():
        v_cargo = parse_cargo_workspace_version(root_toml.read_text(encoding="utf-8"))
        v_web = json.loads(web_pkg.read_text(encoding="utf-8")).get("version")
        v_cf = json.loads(cf_pkg.read_text(encoding="utf-8")).get("version")
        v_share = json.loads(share_pkg.read_text(encoding="utf-8")).get("version")
        seen_versions: dict[str, str | None] = {
            "Cargo": v_cargo,
            "web": v_web,
            "cloud-cf": v_cf,
            "cloud-share": v_share,
        }
        web_ver_ts = repo / "web" / "src" / "version.ts"
        if web_ver_ts.is_file():
            m = re.search(r'CLIENT_VERSION\s*=\s*"([^"]+)"', web_ver_ts.read_text(encoding="utf-8"))
            seen_versions["web/src/version.ts"] = m.group(1) if m else None
        ios_js = repo / "deploy" / "ios-shortcuts" / "mynote-clip-push.js"
        if ios_js.is_file():
            m = re.search(r'CLIENT_VERSION\s*=\s*"([^"]+)"', ios_js.read_text(encoding="utf-8"))
            seen_versions["mynote-clip-push.js"] = m.group(1) if m else None
        wrangler_cfg = repo / "cloud-cf" / "wrangler.jsonc"
        if wrangler_cfg.is_file():
            m = re.search(r'"LATEST_CLIENT_VERSION"\s*:\s*"([^"]+)"', wrangler_cfg.read_text(encoding="utf-8"))
            seen_versions["wrangler.LATEST_CLIENT_VERSION"] = m.group(1) if m else None
        if not v_cargo or len(set(seen_versions.values())) != 1:
            failures.append(("ARCH-07", f"version drift across manifests/constants: {seen_versions}"))
    else:
        failures.append(("ARCH-07", "missing root Cargo.toml, web/package.json, cloud-cf/package.json, or cloud-share/package.json"))

    # ARCH-08: CI Immutable Verifier Guard gates downstream jobs and pins evals/
    ci_yml = repo / ".github" / "workflows" / "ci.yml"
    ci_txt = ""
    if not ci_yml.is_file():
        failures.append(("ARCH-08", "missing .github/workflows/ci.yml"))
    else:
        ci_txt = ci_yml.read_text(encoding="utf-8")
        if "immutable-verifier-guard:" not in ci_txt:
            failures.append(("ARCH-08", "ci.yml missing immutable-verifier-guard job"))
        if not re.search(r"web-checks:[\s\S]{0,260}?needs:\s*\[[^\]]*immutable-verifier-guard", ci_txt):
            failures.append(("ARCH-08", "ci.yml web-checks must declare `needs: [immutable-verifier-guard]`"))
        if "rm -rf evals/ && git checkout" not in ci_txt:
            failures.append(("ARCH-08", "ci.yml missing `rm -rf evals/ && git checkout ... -- evals/` pin"))

    # ARCH-09: Cloudflare DO SQL <= 100 static bind params, raw 101 WS upgrade, and category-first R2 keys
    if cf_src.is_dir():
        for ts in cf_ts_files:
            rel = ts.relative_to(repo).as_posix()
            txt = ts.read_text(encoding="utf-8")
            for call_args in iter_sql_exec_calls(txt):
                sql_lit, rest_args = split_first_js_arg(call_args)
                if "${" in sql_lit:
                    failures.append(
                        (
                            "ARCH-09",
                            f"{rel} uses dynamic `${{...}}` interpolation inside sql.exec(); "
                            "use a single-row loop inside ctx.storage.transactionSync(...) with static `?` placeholders",
                        )
                    )
                if re.search(r"(?:^|,)\s*\.\.\.", rest_args):
                    failures.append(
                        (
                            "ARCH-09",
                            f"{rel} spreads `...args` into sql.exec(); DO SQL forbids > {DO_SQL_MAX_BIND_PARAMS} bind params "
                            "(use a single-row transactionSync loop)",
                        )
                    )
                q_count = sql_lit.count("?")
                if q_count > DO_SQL_MAX_BIND_PARAMS:
                    failures.append(
                        (
                            "ARCH-09",
                            f"{rel} sql.exec() binds {q_count} `?` placeholders (> {DO_SQL_MAX_BIND_PARAMS} DO limit)",
                        )
                    )

        cf_index = cf_src / "index.ts"
        if not cf_index.is_file():
            failures.append(("ARCH-09", "missing cloud-cf/src/index.ts"))
        else:
            idx_txt = cf_index.read_text(encoding="utf-8")
            if not re.search(r"if\s*\(\s*res\.status\s*===\s*101\b[^\n]*?\)\s*return\s+res\s*;", idx_txt):
                failures.append(
                    (
                        "ARCH-09",
                        "cloud-cf/src/index.ts must return `res` verbatim when `res.status === 101` "
                        "so Cloudflare WebSocket Hibernation upgrades are never wrapped in new Response()",
                    )
                )

        cf_space = cf_src / "space.ts"
        if not cf_space.is_file():
            failures.append(("ARCH-09", "missing cloud-cf/src/space.ts"))
        else:
            sp_txt = cf_space.read_text(encoding="utf-8")
            for fn_name, cat_prefix in R2_KEY_CATEGORY_PREFIXES.items():
                m_fn = re.search(rf"export\s+const\s+{fn_name}\b[^\n]+", sp_txt)
                if not m_fn:
                    failures.append(("ARCH-09", f"cloud-cf/src/space.ts missing `{fn_name}` R2 key builder"))
                    continue
                fn_line = m_fn.group(0)
                rhs = fn_line.split("?", 1)[1] if "?" in fn_line else fn_line.split("=>", 1)[-1]
                lits = re.findall(r'`([^`]+)`|"([^"]+)"', rhs)
                key_templates = [a or b for a, b in lits]
                if len(key_templates) < 2 or not all(lit.startswith(cat_prefix) for lit in key_templates):
                    failures.append(
                        (
                            "ARCH-09",
                            f"cloud-cf/src/space.ts `{fn_name}` must put category prefix `{cat_prefix}` before space_id "
                            f"so R2 lifecycle rules match invited spaces: {fn_line}",
                        )
                    )
    else:
        failures.append(("ARCH-09", "missing cloud-cf/src"))

    # ARCH-10: GPUI `mynote-desktop` two-process isolation, SEC-05 localhost transport, and in-memory Tier 2 format
    if not root_toml.is_file():
        failures.append(("ARCH-10", "missing root Cargo.toml"))
    else:
        rt_txt = root_toml.read_text(encoding="utf-8")
        if '"crates/mynote-desktop"' not in rt_txt:
            failures.append(
                (
                    "ARCH-10",
                    'root Cargo.toml [workspace] must exclude "crates/mynote-desktop" to keep headless CLI zero-GUI',
                )
            )
    for crate_name in HEADLESS_WORKSPACE_CRATES:
        ct = repo / "crates" / crate_name / "Cargo.toml"
        if ct.is_file():
            deps = parse_cargo_dep_keys(ct.read_text(encoding="utf-8"))
            gui_deps = sorted(d for d in deps if d.startswith("gpui"))
            if gui_deps:
                failures.append(
                    ("ARCH-10", f"headless crate crates/{crate_name}/Cargo.toml must not depend on GUI crates: {gui_deps}")
                )

    desk_dir = repo / "crates" / "mynote-desktop"
    desk_toml = desk_dir / "Cargo.toml"
    if not desk_toml.is_file():
        failures.append(("ARCH-10", "missing crates/mynote-desktop/Cargo.toml"))
    else:
        for req_meta in ("Cargo.lock", "rust-toolchain.toml"):
            if not (desk_dir / req_meta).is_file():
                failures.append(("ARCH-10", f"missing crates/mynote-desktop/{req_meta}"))
        desk_deps = parse_cargo_dep_keys(desk_toml.read_text(encoding="utf-8"))
        bad_desk = sorted(desk_deps & FORBIDDEN_DESKTOP_DEPS)
        if bad_desk:
            failures.append(
                (
                    "ARCH-10",
                    f"crates/mynote-desktop/Cargo.toml must stay process-isolated from storage/daemon crates: {bad_desk}",
                )
            )

    desk_transport = desk_dir / "src" / "transport.rs"
    if not desk_transport.is_file():
        failures.append(("ARCH-10", "missing crates/mynote-desktop/src/transport.rs"))
    else:
        tr_prod = strip_rust_cfg_test_tail(desk_transport.read_text(encoding="utf-8"))
        if "Policy::none()" not in tr_prod:
            failures.append(
                ("ARCH-10", "crates/mynote-desktop/src/transport.rs must enforce reqwest redirect::Policy::none()")
            )
        if re.search(r"(?:http|ws)://(?:127\.0\.0\.1|\[::1\])", tr_prod):
            failures.append(
                (
                    "ARCH-10",
                    "crates/mynote-desktop/src/transport.rs must target `localhost:<port>` only (never 127.0.0.1 or [::1]) per SEC-05",
                )
            )

    desk_src = desk_dir / "src"
    if desk_src.is_dir():
        for rs in (p for p in iter_source_files(desk_src) if p.suffix == ".rs"):
            prod = re.sub(r"(?m)^\s*//.*$", "", strip_rust_cfg_test_tail(rs.read_text(encoding="utf-8")))
            if re.search(r'"[^"\n]*/v1/local/format\b', prod):
                failures.append(
                    (
                        "ARCH-10",
                        f"{rs.relative_to(repo).as_posix()} calls `/v1/local/format`; format unlocked blocks in-memory via mynote_core::format::format_snippet",
                    )
                )

    # ARCH-11: Native WASM plugin guard (`wasmi` portable-dispatch, desktop Tier 2 zero-import & 16 MiB cap, official manifests & release parity, no `vault exec`)
    for toml_p in (root_toml, *(repo / "crates").glob("*/Cargo.toml")):
        if not toml_p.is_file():
            continue
        ttxt = toml_p.read_text(encoding="utf-8")
        for m_w in re.finditer(r"(?m)^\s*wasmi\s*=\s*(\{[^\n]+\})", ttxt):
            spec = m_w.group(1)
            if '"portable-dispatch"' not in spec:
                failures.append(
                    (
                        "ARCH-11",
                        f'{toml_p.relative_to(repo).as_posix()} `wasmi` dependency must include feature "portable-dispatch" to prevent thin-LTO stack overflow',
                    )
                )

    tier2_host_rs = repo / "crates" / "mynote-desktop" / "src" / "tier2_plugin_host.rs"
    if not tier2_host_rs.is_file():
        failures.append(("ARCH-11", "missing crates/mynote-desktop/src/tier2_plugin_host.rs"))
    else:
        t2_prod = re.sub(
            r"(?m)^\s*//.*$",
            "",
            strip_rust_cfg_test_tail(tier2_host_rs.read_text(encoding="utf-8")),
        )
        if "module.imports().next()" not in t2_prod or "TIER2_MAX_MEMORY_BYTES" not in t2_prod:
            failures.append(
                (
                    "ARCH-11",
                    "crates/mynote-desktop/src/tier2_plugin_host.rs must reject WASM imports (`module.imports().next()`) and enforce `TIER2_MAX_MEMORY_BYTES`",
                )
            )

    cli_rs = repo / "crates" / "mynote-cli" / "src" / "cli.rs"
    if cli_rs.is_file():
        cli_txt = cli_rs.read_text(encoding="utf-8")
        m_vault_enum = re.search(r"pub enum VaultCommand\s*\{([\s\S]*?)\n\}", cli_txt)
        if m_vault_enum and re.search(r"\bExec\b", m_vault_enum.group(1)):
            failures.append(("ARCH-11", "crates/mynote-cli/src/cli.rs must not expose unapproved `vault exec` subcommand"))

    plugins_dir = repo / "plugins"
    if plugins_dir.is_dir():
        plugin_ids: set[str] = set()
        for pdir in sorted(p for p in plugins_dir.iterdir() if p.is_dir()):
            manifest = pdir / "plugin.toml"
            if not manifest.is_file():
                failures.append(("ARCH-11", f"plugins/{pdir.name} missing plugin.toml"))
                continue
            mtxt = manifest.read_text(encoding="utf-8")
            kv = parse_simple_toml_kv(mtxt)
            pid = kv.get("id", "").strip('"')
            runtime = kv.get("runtime", "").strip('"')
            tier2 = kv.get("tier2_capable", "")
            if pid != pdir.name:
                failures.append(("ARCH-11", f"{manifest.relative_to(repo).as_posix()} id={pid!r} != folder {pdir.name!r}"))
            plugin_ids.add(pdir.name)
            if runtime == "wasm":
                mod_rel = kv.get("module_rel_path", "").strip('"')
                wasm_p = pdir / mod_rel
                if not mod_rel or not wasm_p.is_file():
                    failures.append(("ARCH-11", f"plugins/{pdir.name} missing compiled WASM `{mod_rel}`"))
                else:
                    wbytes = wasm_p.read_bytes()
                    if len(wbytes) >= WASM_PLUGIN_MAX_BYTES:
                        failures.append(
                            ("ARCH-11", f"plugins/{pdir.name}/{mod_rel} ({len(wbytes)} B) exceeds < 50 KiB cap")
                        )
                    try:
                        imp_cnt = count_wasm_imports(wbytes)
                        if imp_cnt != 0:
                            failures.append(
                                ("ARCH-11", f"plugins/{pdir.name}/{mod_rel} declares {imp_cnt} WASM imports (must be 0)")
                            )
                    except ValueError as exc:
                        failures.append(("ARCH-11", f"plugins/{pdir.name}/{mod_rel} invalid WASM binary: {exc}"))
            elif runtime == "exec":
                if tier2.lower() == "true":
                    failures.append(
                        ("ARCH-11", f"plugins/{pdir.name}/plugin.toml exec plugin must never set tier2_capable = true")
                    )
                if re.search(r"\.(?:bat|cmd)\b", mtxt, re.I):
                    failures.append(("ARCH-11", f"plugins/{pdir.name}/plugin.toml forbids .bat/.cmd launchers"))
            else:
                failures.append(("ARCH-11", f"plugins/{pdir.name}/plugin.toml has unknown runtime={runtime!r}"))

        release_yml = repo / ".github" / "workflows" / "release.yml"
        if release_yml.is_file() and plugin_ids:
            rel_txt = release_yml.read_text(encoding="utf-8")
            m_sh = re.search(r"for plugin_id in ([^;]+);", rel_txt)
            if not m_sh or set(m_sh.group(1).split()) != plugin_ids:
                failures.append(
                    ("ARCH-11", ".github/workflows/release.yml Unix plugin staging list drifted from `plugins/*/`")
                )
        win_ps1 = repo / "scripts" / "verify-windows-release.ps1"
        if win_ps1.is_file() and plugin_ids:
            ps_txt = win_ps1.read_text(encoding="utf-8")
            m_ps = re.search(r"\$officialPlugins\s*=\s*@\(([\s\S]*?)\)", ps_txt)
            if not m_ps or set(re.findall(r"'([^']+)'", m_ps.group(1))) != plugin_ids:
                failures.append(
                    ("ARCH-11", "scripts/verify-windows-release.ps1 `$officialPlugins` drifted from `plugins/*/`")
                )
    else:
        failures.append(("ARCH-11", "missing plugins/ directory"))

    # ARCH-12: AEL 0.3 `.ael/ael.pins` verifier integrity & legacy `.ael/ael.lock` / `@0xff-ai/ael@0.2` ban
    legacy_ael_lock = repo / ".ael" / "ael.lock"
    if legacy_ael_lock.exists():
        failures.append(
            ("ARCH-12", "legacy `.ael/ael.lock` present; AEL 0.3 uses `.ael/ael.pins` (`git mv .ael/ael.lock .ael/ael.pins`)")
        )
    if "@0xff-ai/ael@0.2" in ci_txt:
        failures.append(("ARCH-12", "ci.yml still references legacy `@0xff-ai/ael@0.2`; must use AEL v0.3.0"))

    ael_pins = repo / ".ael" / "ael.pins"
    if not ael_pins.is_file():
        failures.append(("ARCH-12", "missing .ael/ael.pins"))
    else:
        try:
            pins_obj = json.loads(ael_pins.read_text(encoding="utf-8"))
        except json.JSONDecodeError as exc:
            failures.append(("ARCH-12", f"malformed .ael/ael.pins JSON: {exc}"))
            pins_obj = {}
        checked_vfiles: set[str] = set()
        for ent in (pins_obj.get("entities") or {}).values():
            for vpath in (ent.get("verifier_files") or {}):
                checked_vfiles.add(vpath)
        for vpath in sorted(checked_vfiles):
            if not (repo / vpath).is_file():
                failures.append(("ARCH-12", f"pinned AEL verifier file `{vpath}` is missing"))
        if (repo / ".git").exists() and checked_vfiles:
            dirty_out = subprocess.check_output(
                ["git", "-C", str(repo), "status", "--porcelain", "--", ".ael/ael.pins", *sorted(checked_vfiles)],
                text=True,
            ).splitlines()
            dirty_paths = {ln[3:].split(" -> ")[-1].strip() for ln in dirty_out if len(ln) > 3}
            if ".ael/ael.pins" not in dirty_paths:
                for mod_vf in sorted(dirty_paths & checked_vfiles):
                    failures.append(
                        (
                            "ARCH-12",
                            f"pinned AEL verifier file `{mod_vf}` was modified without updating `.ael/ael.pins`; "
                            f"restore `{mod_vf}` and place new tests in a separate test file (or ask a reviewer to run `ael pin`)",
                        )
                    )

    # ARCH-13: Forbid silent `.json().catch(...)` parse-error swallowing inside `cloud-cf/src/`
    if cf_src.is_dir():
        for ts in cf_ts_files:
            rel = ts.relative_to(repo).as_posix()
            txt = ts.read_text(encoding="utf-8")
            if re.search(r"\.json\s*\(\s*\)\s*\.catch\s*\(", txt):
                failures.append(
                    (
                        "ARCH-13",
                        f"{rel} swallows JSON parse errors via `.json().catch(...)`; let SyncJournalDO::fetch's "
                        "top-level SyntaxError -> 400 INVALID_ARGUMENT boundary handle malformed JSON (or use readEdgeJson at edge)",
                    )
                )

    # ARCH-14: `#[cfg(feature = ...)]` attachment guard in `crates/*/src/lib.rs`
    for lib_rs in sorted((repo / "crates").glob("*/src/lib.rs")):
        rel = lib_rs.relative_to(repo).as_posix()
        lines = strip_rust_cfg_test_tail(lib_rs.read_text(encoding="utf-8")).splitlines()
        for idx, raw_ln in enumerate(lines):
            stripped = raw_ln.strip()
            if stripped.startswith("#[cfg(") and "feature" in stripped:
                m_feat = re.search(r'feature\s*=\s*"([^"]+)"', stripped)
                nxt = lines[idx + 1].strip() if idx + 1 < len(lines) else ""
                if not nxt or nxt.startswith("//"):
                    failures.append(
                        ("ARCH-14", f"{rel}:{idx + 1} `#[cfg(...)]` followed by blank/comment line instead of target item")
                    )
                elif m_feat and nxt.startswith("pub use "):
                    feat_ident = m_feat.group(1).replace("-", "_")
                    after_nxt = lines[idx + 2].strip() if idx + 2 < len(lines) else ""
                    if after_nxt.startswith(f"pub use {feat_ident}::") or (
                        feat_ident == "space" and after_nxt.startswith("pub use version::")
                    ):
                        failures.append(
                            (
                                "ARCH-14",
                                f"{rel}:{idx + 1} `{stripped}` was detached from `{after_nxt}` by inserting `{nxt}` underneath it",
                            )
                        )

    # ARCH-15: Desktop & Web UX Design-System Guard (`D15`: single control primitive, single palette,
    # halved-sigma GPUI shadows, zero desktop UI emojis, unified keycaps, pointer/titlebar invariants, zero font CDNs)
    if desk_src.is_dir():
        ui_rs = desk_src / "ui.rs"
        if not ui_rs.is_file():
            failures.append(("ARCH-15", "missing crates/mynote-desktop/src/ui.rs unified UI primitives module"))
        else:
            ui_prod = re.sub(r"(?m)^\s*//.*$", "", strip_rust_cfg_test_tail(ui_rs.read_text(encoding="utf-8")))
            for req_tok, why in (
                (".cursor_pointer()", "enabled interactive controls must enforce pointer cursor"),
                (".cursor_not_allowed()", "disabled interactive controls must enforce not-allowed cursor"),
                ("window.prevent_default()", "titlebar controls must prevent window-drag interception"),
                (".inset()", "optical surfaces and controls must use native inset specular rims"),
            ):
                if req_tok not in ui_prod:
                    failures.append(("ARCH-15", f"crates/mynote-desktop/src/ui.rs missing `{req_tok}` ({why})"))

        for rs in (p for p in iter_source_files(desk_src) if p.suffix == ".rs"):
            rel = rs.relative_to(repo).as_posix()
            prod = re.sub(r"(?m)^\s*//.*$", "", strip_rust_cfg_test_tail(rs.read_text(encoding="utf-8")))
            if re.search(r"(?<![A-Za-z0-9_])Button::new\s*\(", prod):
                failures.append(
                    ("ARCH-15", f"{rel} uses legacy `Button::new(...)`; migrate to `UiButton` / `ui_close_button`")
                )
            if re.search(r"\.\s*shadow_(?:sm|md|lg|xl|2xl)\s*\(", prod):
                failures.append(
                    (
                        "ARCH-15",
                        f"{rel} uses raw Tailwind `.shadow_*(...)`; GPUI blur_radius is Gaussian sigma (CSS/2), "
                        "use optical shadow helpers in `ui.rs`",
                    )
                )
            if rel not in {"crates/mynote-desktop/src/theme.rs", "crates/mynote-desktop/src/prefs.rs"}:
                if re.search(r"\bstruct\s+(?!CommandPalette)[A-Za-z0-9_]*Palette\b", prod):
                    failures.append(
                        ("ARCH-15", f"{rel} defines a rogue local `*Palette` struct; use `EditorialPalette` from `theme.rs`")
                    )
            if rel != "crates/mynote-desktop/src/ui.rs" and re.search(r"\bKbd::label\s*\(", prod):
                failures.append(
                    ("ARCH-15", f"{rel} calls `Kbd::label(...)` directly; use `ui_keycap` from `ui.rs`")
                )
            for emo in FORBIDDEN_UI_EMOJIS:
                if emo in prod:
                    failures.append(("ARCH-15", f"{rel} contains forbidden UI emoji {emo}; use vector `IconName`"))

    for web_asset in (
        repo / "web" / "pwa.html",
        *(p for p in iter_source_files(repo / "web" / "src") if p.suffix == ".css"),
    ):
        if web_asset.is_file():
            txt = web_asset.read_text(encoding="utf-8", errors="ignore")
            if FORBIDDEN_FONT_CDN_RE.search(txt):
                failures.append(
                    (
                        "ARCH-15",
                        f"{web_asset.relative_to(repo).as_posix()} references external font/style CDN; keep typography offline-first",
                    )
                )

    share_ts_dir = repo / "cloud-share" / "src"
    if share_ts_dir.is_dir():
        for sp in iter_source_files(share_ts_dir):
            if sp.suffix == ".ts":
                rel = sp.relative_to(repo).as_posix()
                txt = sp.read_text(encoding="utf-8", errors="ignore")
                for emo in FORBIDDEN_UI_EMOJIS:
                    if emo in txt:
                        failures.append(("ARCH-15", f"{rel} contains forbidden UI emoji {emo}; use vector icons"))
                if FORBIDDEN_FONT_CDN_RE.search(txt):
                    failures.append(("ARCH-15", f"{rel} references external font/style CDN; keep typography offline-first"))

    core_share_dir = repo / "crates" / "mynote-core" / "src" / "share"
    if core_share_dir.is_dir():
        for rs in iter_source_files(core_share_dir):
            if rs.suffix == ".rs":
                rel = rs.relative_to(repo).as_posix()
                prod = re.sub(r"(?m)^\s*//.*$", "", strip_rust_cfg_test_tail(rs.read_text(encoding="utf-8", errors="ignore")))
                for emo in FORBIDDEN_UI_EMOJIS:
                    if emo in prod:
                        failures.append(("ARCH-15", f"{rel} contains forbidden UI emoji {emo}; use vector icons"))
                if FORBIDDEN_FONT_CDN_RE.search(prod):
                    failures.append(("ARCH-15", f"{rel} references external font/style CDN; keep typography offline-first"))

    # ARCH-16: Monotonic shrink-only production source LOC ratchet (hard cap for new files, baseline ceiling for legacy)
    for base_rel in ("crates", "web/src", "cloud-cf/src", "cloud-share/src"):
        base_dir = repo / base_rel
        if not base_dir.is_dir():
            continue
        for sp in iter_source_files(base_dir):
            if sp.suffix not in {".rs", ".ts", ".tsx"}:
                continue
            rel = sp.relative_to(repo).as_posix()
            if (
                rel.endswith("/tests.rs")
                or "/tests/" in rel
                or rel.endswith(".test.ts")
                or rel.endswith("/i18n.rs")
                or rel.endswith("/i18n.ts")
                or "/sim/" in rel
                or "/pkg/" in rel
                or "/pkg-pwa/" in rel
            ):
                continue
            raw_txt = sp.read_text(encoding="utf-8", errors="ignore")
            prod_txt = strip_rust_cfg_test_tail(raw_txt) if sp.suffix == ".rs" else raw_txt
            loc = len(prod_txt.splitlines())
            cap = SOURCE_LOC_BASELINES.get(rel, SOURCE_LOC_HARD_CAP)
            if loc > cap:
                kind = "legacy baseline ceiling" if rel in SOURCE_LOC_BASELINES else "new-file hard cap"
                failures.append(
                    ("ARCH-16", f"{rel} production LOC={loc} exceeds {kind} {cap}; split into cohesive submodules")
                )

    return failures


def copy_minimal_fixture(src_repo: Path, dst: Path) -> None:
    rel_files = [
        "Cargo.toml",
        "crates/mynote-core/Cargo.toml",
        "crates/mynote-core/src/lib.rs",
        "crates/mynote-core/src/sync.rs",
        "crates/mynote-core/src/materialize.rs",
        "crates/mynote-core/src/keys.rs",
        "crates/mynote-core/src/hlc.rs",
        "crates/mynote-core/src/fractional_index.rs",
        "crates/mynote-store/Cargo.toml",
        "crates/mynote-store/src/lib.rs",
        "crates/mynote-ipc-client/Cargo.toml",
        "crates/mynote-ipc-client/src/lib.rs",
        "crates/mynote-cli/Cargo.toml",
        "crates/mynote-cli/src/cli.rs",
        "crates/mynote-cli/src/lib.rs",
        "crates/mynote-cli/src/sync_client.rs",
        "crates/mynote-wasm/Cargo.toml",
        "crates/mynote-wasm/src/lib.rs",
        "crates/mynote-desktop/Cargo.toml",
        "crates/mynote-desktop/Cargo.lock",
        "crates/mynote-desktop/rust-toolchain.toml",
        "crates/mynote-desktop/src/lib.rs",
        "crates/mynote-desktop/src/theme.rs",
        "crates/mynote-desktop/src/tier2_plugin_host.rs",
        "crates/mynote-desktop/src/transport.rs",
        "crates/mynote-desktop/src/ui.rs",
        "cloud-cf/package.json",
        "cloud-cf/wrangler.jsonc",
        "cloud-share/package.json",
        "crates/mynote-core/src/share/showcase.rs",
        "deploy/ios-shortcuts/mynote-clip-push.js",
        "web/package.json",
        "web/pwa.html",
        "web/public-pwa/theme-init.js",
        "web/src/pwa/cloudApi.ts",
        "web/src/tokens.css",
        "web/src/version.ts",
        "web/src/i18n.ts",
        ".github/workflows/ci.yml",
        ".github/workflows/release.yml",
        "scripts/verify-windows-release.ps1",
        ".ael/ael.pins",
    ]
    for rel in rel_files:
        sp = src_repo / rel
        if sp.is_file():
            dp = dst / rel
            dp.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(sp, dp)
    ael_pins = src_repo / ".ael" / "ael.pins"
    if ael_pins.is_file():
        pins_obj = json.loads(ael_pins.read_text(encoding="utf-8"))
        for ent in (pins_obj.get("entities") or {}).values():
            for vpath in (ent.get("verifier_files") or {}):
                sp = src_repo / vpath
                if sp.is_file():
                    dp = dst / vpath
                    dp.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(sp, dp)
    cf_src = src_repo / "cloud-cf" / "src"
    if cf_src.is_dir():
        for sp in iter_source_files(cf_src):
            if sp.suffix in {".ts", ".mts", ".js", ".mjs"}:
                dp = dst / sp.relative_to(src_repo)
                dp.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(sp, dp)
    share_src = src_repo / "cloud-share" / "src"
    if share_src.is_dir():
        for sp in iter_source_files(share_src):
            if sp.suffix == ".ts":
                dp = dst / sp.relative_to(src_repo)
                dp.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(sp, dp)
    plugins_src = src_repo / "plugins"
    if plugins_src.is_dir():
        for pdir in sorted(p for p in plugins_src.iterdir() if p.is_dir()):
            for f in pdir.iterdir():
                if f.is_file() and (f.name == "plugin.toml" or f.suffix in {".wasm", ".py"}):
                    dp = dst / f.relative_to(src_repo)
                    dp.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(f, dp)


def run_selftest(src_repo: Path) -> int:
    """Mutant-first verification: construct broken repo states and prove ARCH-01..ARCH-16 all fail."""
    base_tmp = Path(tempfile.mkdtemp(prefix="mynote-arch-selftest-"))
    try:
        clean = base_tmp / "clean"
        copy_minimal_fixture(src_repo, clean)
        fake_target = clean / "crates/mynote-desktop/target/debug/fake.d"
        fake_target.parent.mkdir(parents=True, exist_ok=True)
        fake_target.write_text("spikes/s0-1\n", encoding="utf-8")
        clean_failures = audit_repo(clean)
        if clean_failures:
            print(f"[arch-selftest] FAIL: baseline fixture unexpectedly failed: {clean_failures}", file=sys.stderr)
            return 1

        mutants = [
            (
                "ARCH-01",
                lambda r: (r / "crates/mynote-core/Cargo.toml").write_text(
                    (r / "crates/mynote-core/Cargo.toml")
                    .read_text(encoding="utf-8")
                    .replace("[dependencies]", '[dependencies]\ntokio = "1"', 1),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-02",
                lambda r: (r / "crates/mynote-core/src/lib.rs").write_text(
                    "pub fn bad() { let _ = std::time::SystemTime::now(); }\n",
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-03",
                lambda r: (r / "web/src/i18n.ts").write_text(
                    'import "../../spikes/s0-1";\n',
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-04",
                lambda r: (r / "cloud-cf/src/bloat.ts").write_text("export const x = 1;\n" * 1300, encoding="utf-8"),
            ),
            (
                "ARCH-05",
                lambda r: (r / "web/src/pwa/cloudApi.ts").write_text(
                    "export async function bad(u: string) { return fetch(u); }\n",
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-06",
                lambda r: (r / "web/pwa.html").write_text(
                    "<html><body><script>window.evil=1;</script></body></html>",
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-07",
                lambda r: (r / "web/package.json").write_text('{"name":"x","version":"9.9.9"}\n', encoding="utf-8"),
            ),
            (
                "ARCH-08",
                lambda r: (r / ".github/workflows/ci.yml").write_text(
                    "jobs:\n  web-checks:\n    runs-on: ubuntu-latest\n",
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-09",
                lambda r: (r / "cloud-cf/src/bad_sql.ts").write_text(
                    "export function bad(s: any, ids: string[]) { s.sql.exec(`DELETE FROM ops WHERE op_id IN (${ids.map(() => '?')})`, ...ids); }\n",
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-09",
                lambda r: (r / "cloud-cf/src/index.ts").write_text(
                    (r / "cloud-cf/src/index.ts")
                    .read_text(encoding="utf-8")
                    .replace("res.status === 101", "res.status === 204", 1),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-09",
                lambda r: (r / "cloud-cf/src/space.ts").write_text(
                    (r / "cloud-cf/src/space.ts")
                    .read_text(encoding="utf-8")
                    .replace("`clip/blobs/${sid}/${clipId}.mnc1`", "`${sid}/clip/blobs/${clipId}.mnc1`", 1),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-10",
                lambda r: (r / "crates/mynote-desktop/Cargo.toml").write_text(
                    (r / "crates/mynote-desktop/Cargo.toml")
                    .read_text(encoding="utf-8")
                    .replace("[dependencies]", '[dependencies]\nrusqlite = "0.32"', 1),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-10",
                lambda r: (r / "crates/mynote-desktop/src/transport.rs").write_text(
                    'pub fn bad() -> &\'static str { "http://127.0.0.1:19876/v1/local/format" }\n',
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-11",
                lambda r: (r / "Cargo.toml").write_text(
                    (r / "Cargo.toml").read_text(encoding="utf-8").replace(', "portable-dispatch"', "", 1),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-11",
                lambda r: (r / "crates/mynote-desktop/src/tier2_plugin_host.rs").write_text(
                    (r / "crates/mynote-desktop/src/tier2_plugin_host.rs")
                    .read_text(encoding="utf-8")
                    .replace("module.imports().next()", "None::<wasmi::ImportType>"),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-11",
                lambda r: (r / "plugins/bi-translate/plugin.toml").write_text(
                    (r / "plugins/bi-translate/plugin.toml")
                    .read_text(encoding="utf-8")
                    .replace("tier2_capable = false", "tier2_capable = true", 1),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-12",
                lambda r: (r / "cloud-cf/test/clip.test.ts").unlink(),
            ),
            (
                "ARCH-12",
                lambda r: (r / ".ael/ael.lock").write_text("{}\n", encoding="utf-8"),
            ),
            (
                "ARCH-13",
                lambda r: (r / "cloud-cf/src/index.ts").write_text(
                    (r / "cloud-cf/src/index.ts").read_text(encoding="utf-8")
                    + "\nasync function badJson(req: Request) { return await req.json().catch(() => null); }\n",
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-14",
                lambda r: (r / "crates/mynote-core/src/lib.rs").write_text(
                    (r / "crates/mynote-core/src/lib.rs")
                    .read_text(encoding="utf-8")
                    .replace(
                        '#[cfg(feature = "space")]\npub use version::',
                        '#[cfg(feature = "space")]\npub use materialize::materialize_block;\npub use version::',
                        1,
                    ),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-15",
                lambda r: (r / "crates/mynote-desktop/src/bad_ux.rs").write_text(
                    'struct PanelPalette;\npub fn bad() { let _ = Button::new("x").shadow_md(); let _ = "🔒"; }\n',
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-15",
                lambda r: (r / "crates/mynote-desktop/src/ui.rs").write_text(
                    (r / "crates/mynote-desktop/src/ui.rs")
                    .read_text(encoding="utf-8")
                    .replace(".cursor_pointer()", ".cursor_default()"),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-15",
                lambda r: (r / "web/src/tokens.css").write_text(
                    '@import url("https://fonts.googleapis.com/css2?family=Inter");\n',
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-15",
                lambda r: (r / "cloud-share/src/viewer.ts").write_text(
                    (r / "cloud-share/src/viewer.ts").read_text(encoding="utf-8")
                    + '\n// https://fonts.googleapis.com/css2?family=Inter\n',
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-16",
                lambda r: (r / "crates/mynote-core/src/bloat_new.rs").write_text(
                    "pub fn x() {}\n" * (SOURCE_LOC_HARD_CAP + 1),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-16",
                lambda r: (r / "cloud-share/src/bloat.ts").write_text(
                    "export const x = 1;\n" * (SOURCE_LOC_HARD_CAP + 1),
                    encoding="utf-8",
                ),
            ),
            (
                "ARCH-16",
                lambda r: (r / "crates/mynote-core/src/sync.rs").write_text(
                    "pub fn x() {}\n" * (SOURCE_LOC_BASELINES["crates/mynote-core/src/sync.rs"] + 1),
                    encoding="utf-8",
                ),
            ),
        ]

        for idx, (expected_code, mutate) in enumerate(mutants, start=1):
            mdir = base_tmp / f"mutant_{idx}_{expected_code}"
            shutil.copytree(clean, mdir)
            mutate(mdir)
            got = [code for code, _ in audit_repo(mdir)]
            if expected_code not in got:
                print(
                    f"[arch-selftest] FAIL: mutant #{idx} ({expected_code}) escaped! got={got}",
                    file=sys.stderr,
                )
                return 1

        print("[arch] selftest: ARCH-01..ARCH-16 planted mutants 100% caught PASS")
        return 0
    finally:
        shutil.rmtree(base_tmp, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description="Run Tier 0 static architecture & boundary checks (ARCH-01..ARCH-15).")
    parser.add_argument("--repo", default=str(ROOT), help="Path to repository root")
    parser.add_argument("--selftest", action="store_true", help="Run ARCH-01..ARCH-15 mutant self-tests")
    args = parser.parse_args()

    repo = Path(args.repo).resolve()
    if args.selftest:
        return run_selftest(repo)

    failures = audit_repo(repo)
    if failures:
        for code, msg in failures:
            print(f"[arch] FAIL {code}: {msg}", file=sys.stderr)
        return 1

    cf_loc = sum(
        len(p.read_text(encoding="utf-8").splitlines())
        for p in iter_source_files(repo / "cloud-cf" / "src")
        if p.suffix in {".ts", ".mts", ".js", ".mjs"}
    )
    sync_loc = sum(
        len(strip_rust_cfg_test_tail((repo / "crates" / "mynote-core" / "src" / f).read_text(encoding="utf-8")).splitlines())
        for f in SYNC_CORE_FILES
    )
    plugin_cnt = sum(1 for p in (repo / "plugins").iterdir() if p.is_dir() and (p / "plugin.toml").is_file())
    print(
        f"[arch] PASS ARCH-01..ARCH-16 (cloud-cf/src={cf_loc}/{CLOUD_CF_MAX_LOC} LOC, "
        f"mynote-core sync={sync_loc}/{SYNC_CORE_MAX_LOC} non-test LOC, {plugin_cnt} plugins, "
        f"LOC ratchet cap={SOURCE_LOC_HARD_CAP}, {len(SOURCE_LOC_BASELINES)} legacy baselines)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
