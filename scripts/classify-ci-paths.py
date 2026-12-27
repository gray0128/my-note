#!/usr/bin/env python3
"""Native reverse-dependency-closure CI path classifier for my-note.

Zero external dependencies (Python 3.10+ standard library).
Includes `--selftest` mutant/routing verification.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

DOMAIN_KEYS = ("run_web", "run_cloud", "run_share", "run_rust", "run_desktop", "run_e2e")

GLOBAL_ALL_PREFIXES = (
    ".github/",
    ".config/",
    ".ael/",
    "evals/",
    "scripts/",
    "plugins/",
    "tests/fixtures/",
)
GLOBAL_ALL_FILES = frozenset({
    "Cargo.toml",
    "Cargo.lock",
    "Makefile",
})

PURE_DOC_PREFIXES = (
    "docs/",
    "review/",
    "skill/",
)
PURE_DOC_FILES = frozenset({
    "README.md",
    "AGENTS.md",
    "LICENSE",
    ".gitignore",
    ".editorconfig",
})


def _all_flags(value: bool) -> dict[str, bool]:
    out = {"run_all": value}
    for k in DOMAIN_KEYS:
        out[k] = value
    return out


def classify_paths(
    changed_files: list[str],
    *,
    event: str = "pull_request",
    pr_title: str = "",
) -> dict[str, bool]:
    """Classify changed paths into CI execution flags using reverse-dependency closure."""
    if event != "pull_request":
        return _all_flags(True)
    if pr_title.startswith("[eval-only]"):
        return _all_flags(True)

    normalized = [p.strip().replace("\\", "/").lstrip("./") for p in changed_files if p.strip()]
    if not normalized:
        return _all_flags(True)

    flags = _all_flags(False)
    for path in normalized:
        if path in GLOBAL_ALL_FILES or path.startswith(GLOBAL_ALL_PREFIXES):
            return _all_flags(True)

        if path.startswith("crates/mynote-core/"):
            return _all_flags(True)
        elif path.startswith("crates/mynote-wasm/"):
            flags["run_web"] = True
            flags["run_cloud"] = True
            flags["run_rust"] = True
            flags["run_e2e"] = True
        elif path.startswith((
            "crates/mynote-store/",
            "crates/mynote-ipc-client/",
            "crates/mynote-cli/",
        )):
            flags["run_rust"] = True
            flags["run_desktop"] = True
            flags["run_e2e"] = True
        elif path.startswith(("crates/mynote-desktop/", "apps/macos/")):
            flags["run_rust"] = True
            flags["run_desktop"] = True
        elif path.startswith("deploy/ios-shortcuts/"):
            flags["run_web"] = True
            flags["run_rust"] = True
        elif path.startswith("deploy/"):
            flags["run_rust"] = True
        elif path.startswith(("web/", "cloud-cf/")):
            flags["run_web"] = True
            flags["run_cloud"] = True
            flags["run_e2e"] = True
        elif path.startswith("cloud-share/"):
            flags["run_share"] = True
        elif path.startswith("tests/e2e/"):
            flags["run_web"] = True
            flags["run_e2e"] = True
        elif path.startswith("tests/plugins/"):
            flags["run_rust"] = True
        elif path in PURE_DOC_FILES or path.startswith(PURE_DOC_PREFIXES):
            continue
        else:
            # Fail safe on unrecognized paths so new top-level directories never bypass CI.
            return _all_flags(True)

    return flags


def run_selftest() -> int:
    cases: list[tuple[str, list[str], str, str, dict[str, bool]]] = [
        (
            "docs-only PR skips heavy jobs",
            ["README.md", "docs/threat-model.md", "skill/SKILL.md"],
            "pull_request",
            "docs: update readme",
            {"run_all": False, "run_web": False, "run_cloud": False, "run_share": False, "run_rust": False, "run_desktop": False, "run_e2e": False},
        ),
        (
            "web-only PR runs web, cloud, e2e",
            ["web/src/pwa/pwaApp.ts"],
            "pull_request",
            "fix(web): button style",
            {"run_all": False, "run_web": True, "run_cloud": True, "run_share": False, "run_rust": False, "run_desktop": False, "run_e2e": True},
        ),
        (
            "cloud-cf PR runs web (dist-pwa), cloud, e2e",
            ["cloud-cf/src/index.ts"],
            "pull_request",
            "fix(cloud): handle header",
            {"run_all": False, "run_web": True, "run_cloud": True, "run_share": False, "run_rust": False, "run_desktop": False, "run_e2e": True},
        ),
        (
            "cloud-share-only PR runs cloud-share",
            ["cloud-share/src/viewer.ts"],
            "pull_request",
            "fix(share): viewer shell",
            {"run_all": False, "run_web": False, "run_cloud": False, "run_share": True, "run_rust": False, "run_desktop": False, "run_e2e": False},
        ),
        (
            "desktop-only PR runs rust + desktop",
            ["crates/mynote-desktop/src/ui.rs"],
            "pull_request",
            "feat(desktop): tweak button",
            {"run_all": False, "run_web": False, "run_cloud": False, "run_share": False, "run_rust": True, "run_desktop": True, "run_e2e": False},
        ),
        (
            "cli PR fans out to rust + desktop + e2e",
            ["crates/mynote-cli/src/daemon.rs"],
            "pull_request",
            "fix(daemon): retry logic",
            {"run_all": False, "run_web": False, "run_cloud": False, "run_share": False, "run_rust": True, "run_desktop": True, "run_e2e": True},
        ),
        (
            "core PR fans out to all domains",
            ["crates/mynote-core/src/sync.rs"],
            "pull_request",
            "fix(core): dag merge",
            _all_flags(True),
        ),
        (
            "Cargo.toml forces run_all",
            ["Cargo.toml"],
            "pull_request",
            "chore: deps",
            _all_flags(True),
        ),
        (
            "workflow change forces run_all",
            [".github/workflows/ci.yml"],
            "pull_request",
            "ci: tweak",
            _all_flags(True),
        ),
        (
            "unknown path fails safe to run_all",
            ["new-top-dir/file.txt"],
            "pull_request",
            "feat: new dir",
            _all_flags(True),
        ),
        (
            "push to main forces run_all",
            ["README.md"],
            "push",
            "",
            _all_flags(True),
        ),
        (
            "[eval-only] PR forces run_all",
            ["evals/ux/run_ux_eval.py"],
            "pull_request",
            "[eval-only] test(ux): tighten check",
            _all_flags(True),
        ),
        (
            "ios-shortcuts PR runs web + rust",
            ["deploy/ios-shortcuts/mynote-clip-push.js"],
            "pull_request",
            "fix(ios): payload",
            {"run_all": False, "run_web": True, "run_cloud": False, "run_share": False, "run_rust": True, "run_desktop": False, "run_e2e": False},
        ),
    ]

    for label, paths, event, title, expected in cases:
        got = classify_paths(paths, event=event, pr_title=title)
        if got != expected:
            print(
                f"[ci-paths] selftest FAIL: {label}\n  expected={expected}\n  got     ={got}",
                file=sys.stderr,
            )
            return 1

    print(f"[ci-paths] selftest: {len(cases)} routing cases PASS")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Classify changed paths for selective CI execution.")
    parser.add_argument("--selftest", action="store_true", help="Run built-in routing self-tests")
    parser.add_argument("--event", default="pull_request", help="GitHub event name")
    parser.add_argument("--pr-title", default="", help="Pull request title (used for [eval-only])")
    parser.add_argument("--changed-file", action="append", default=[], help="Changed repo-relative path (repeatable)")
    parser.add_argument("--github-output", default="", help="Optional path to GITHUB_OUTPUT file")
    args = parser.parse_args()

    if args.selftest:
        return run_selftest()

    changed = list(args.changed_file)
    if not changed and not sys.stdin.isatty():
        changed = [ln for ln in sys.stdin.read().splitlines() if ln.strip()]

    result = classify_paths(changed, event=args.event, pr_title=args.pr_title)
    if args.github_output:
        out_path = Path(args.github_output)
        with out_path.open("a", encoding="utf-8") as fh:
            for key, val in result.items():
                fh.write(f"{key}={'true' if val else 'false'}\n")

    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
