#!/usr/bin/env python3
"""Tier 0 context hygiene, link reachability, and always-on prompt budget guard.

Zero external dependencies (Python 3.10+ standard library).
Checks both tracked and untracked non-ignored workspace files (`git ls-files --cached --others --exclude-standard`).
Includes `--selftest` positive mutant and negative-control checks.
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parents[1]

AGENTS_MAX_BYTES = 1024
SKILL_MAX_BYTES = 1024
TOTAL_MARKDOWN_MAX_BYTES = 65536

ARTIFACT_DIR_NAMES = re.compile(
    r"^(?:\.audit|plans|planning|screenshots|pr[-_]?(?:assets|artifacts|files|screenshots)|"
    r"work[-_]?(?:logs?|plans?)|task[-_]?plans?|计划|截图)$",
    re.I,
)
ARTIFACT_FILE_NAMES = re.compile(
    r"^(?:todo\.md|.+\.todo\.md|(?:work|task)[-_]?plan.*\.(?:md|mdx|markdown))$",
    re.I,
)
FENCED_CODE_RE = re.compile(r"(?ms)^[ \t]*(?:`{3,}|~{3,})[^\n]*\n.*?^[ \t]*(?:`{3,}|~{3,})[ \t]*$")
INLINE_CODE_RE = re.compile(r"`[^`\n]+`")
LINK_RE = re.compile(r"\]\(([^)\s]+)(?:\s+[\"'][^)]*[\"'])?\)")
SCHEME_RE = re.compile(r"^[a-zA-Z][a-zA-Z0-9+.-]*:")


def is_planning_or_screenshot_artifact(rel_path: Path) -> bool:
    parts = rel_path.parts
    if len(parts) >= 2 and parts[0].lower() in {".claude", ".cursor", ".codex"} and parts[1].lower() in {"plans", "planning"}:
        return True
    if any(ARTIFACT_DIR_NAMES.fullmatch(part) for part in parts[:-1]):
        return True
    return bool(ARTIFACT_FILE_NAMES.fullmatch(rel_path.name))


def strip_markdown_code(text: str) -> str:
    without_fences = FENCED_CODE_RE.sub("", text)
    return INLINE_CODE_RE.sub("", without_fences)


def is_doc_file(rel_path: Path) -> bool:
    return (
        rel_path.suffix.lower() in {".md", ".markdown", ".mdx", ".mdc"}
        or rel_path.name in {".cursorrules", ".windsurfrules", ".clinerules"}
        or rel_path.parts[:2] == (".cursor", "rules")
    )


def check_repo(repo: Path, paths: set[Path]) -> list[str]:
    errors: list[str] = []
    for rel in sorted(paths):
        if is_planning_or_screenshot_artifact(rel):
            errors.append(f"Remove tracked or workspace planning/screenshot artifact: {rel.as_posix()}")

    docs = {p for p in paths if is_doc_file(p)}
    for rel in sorted(docs):
        full = repo / rel
        if full.is_symlink():
            errors.append(f"Cannot verify symlinked instruction file: {rel.as_posix()}")
            return errors

    agents_md = Path("AGENTS.md")
    if agents_md not in docs:
        errors.append("Missing root AGENTS.md")
        return errors
    readme_md = Path("README.md")
    if readme_md not in docs:
        errors.append("Missing root README.md")
        return errors

    agents_size = (repo / agents_md).stat().st_size
    if agents_size > AGENTS_MAX_BYTES:
        errors.append(f"AGENTS.md size {agents_size} B exceeds {AGENTS_MAX_BYTES} B budget")

    skill_md = Path("skill/SKILL.md")
    if skill_md in docs:
        skill_size = (repo / skill_md).stat().st_size
        if skill_size > SKILL_MAX_BYTES:
            errors.append(f"skill/SKILL.md size {skill_size} B exceeds {SKILL_MAX_BYTES} B budget")

    total_md = sum((repo / p).stat().st_size for p in docs)
    if total_md > TOTAL_MARKDOWN_MAX_BYTES:
        errors.append(f"Total Markdown size {total_md} B exceeds {TOTAL_MARKDOWN_MAX_BYTES} B budget")

    pending = [readme_md, agents_md]
    seen: set[Path] = set()

    while pending:
        src = pending.pop()
        if src in seen or src not in docs:
            continue
        seen.add(src)
        body = strip_markdown_code((repo / src).read_text(encoding="utf-8"))
        for raw_link in LINK_RE.findall(body):
            target = unquote(raw_link.split("#", 1)[0]).strip()
            if not target or SCHEME_RE.match(target):
                continue
            if target.startswith("/"):
                errors.append(f"{src.as_posix()}: root-leading link forbidden `{raw_link}` (use relative path)")
                continue
            norm = os.path.normpath((src.parent / target).as_posix()).replace("\\", "/")
            if norm == ".." or norm.startswith("../"):
                errors.append(f"{src.as_posix()}: link escapes repository `{raw_link}`")
                continue
            dest = Path(norm)
            if dest in docs:
                pending.append(dest)
            elif dest in paths or any(p.is_relative_to(dest) for p in paths):
                dir_readme = dest / "README.md"
                if dir_readme in docs:
                    pending.append(dir_readme)
            else:
                errors.append(f"{src.as_posix()}: missing link target `{raw_link}`")

    for orphan in sorted(docs - seen):
        errors.append(f"Unreachable document: {orphan.as_posix()}")

    return errors


def list_workspace_paths(repo: Path) -> set[Path]:
    out = subprocess.check_output(
        ["git", "-C", str(repo), "ls-files", "-z", "--cached", "--others", "--exclude-standard"]
    ).decode("utf-8")
    result: set[Path] = set()
    for name in out.split("\0"):
        if not name:
            continue
        if os.path.lexists(repo / name):
            result.add(Path(name))
    return result


def run_selftest() -> int:
    with tempfile.TemporaryDirectory(prefix="mynote-context-selftest-") as tmp:
        root = Path(tmp)
        agents = Path("AGENTS.md")
        readme = Path("README.md")
        (root / agents).write_text("# Root\n\nSee [Home](README.md) — 中文 UTF-8 检查。\n", encoding="utf-8")
        (root / readme).write_text(
            "# Readme\n\n```markdown\n[ignored-in-code-fence](nonexistent.md)\n```\nInline `[also-ignored](nope.md)`.\n",
            encoding="utf-8",
        )
        base_paths = {agents, readme}
        assert check_repo(root, base_paths) == [], f"clean baseline failed: {check_repo(root, base_paths)}"

        # Negative controls: legitimate module and doc names must NOT be flagged as planning artifacts
        legit_paths = base_paths | {
            Path("crates/core/src/files/mod.rs"),
            Path("web/src/plan/scheduler.ts"),
            Path("tests/artifacts_helper.rs"),
        }
        for lp in legit_paths - base_paths:
            (root / lp).parent.mkdir(parents=True, exist_ok=True)
            (root / lp).write_text("// ok\n", encoding="utf-8")
        qplan = Path("docs/query-plan.md")
        (root / qplan).parent.mkdir(parents=True, exist_ok=True)
        (root / qplan).write_text("# Query Plan\n", encoding="utf-8")
        (root / readme).write_text("[Plan](docs/query-plan.md)\n", encoding="utf-8")
        assert check_repo(root, legit_paths | {qplan}) == [], "legitimate paths falsely flagged"

        # Positive mutants: planning/screenshot artifacts
        for bad in (
            "plans/roadmap.md",
            ".claude/Plans/draft.md",
            ".audit/run.todo.md",
            "PR-screenshots/1.png",
            "todo.md",
            "work-plan-v2.md",
        ):
            bp = Path(bad)
            (root / bp).parent.mkdir(parents=True, exist_ok=True)
            (root / bp).write_text("x", encoding="utf-8")
            errs = check_repo(root, base_paths | {bp})
            assert any("planning/screenshot artifact" in e for e in errs), f"mutant {bad} escaped: {errs}"

        # Directory link reaches nested README.md; unlinked extra.md is caught as orphan
        sub_readme = Path("sub/README.md")
        (root / sub_readme).parent.mkdir(parents=True, exist_ok=True)
        (root / sub_readme).write_text("# Sub\n", encoding="utf-8")
        (root / readme).write_text("[Subdir](./sub/)\n", encoding="utf-8")
        assert check_repo(root, base_paths | {sub_readme}) == []

        orphan = Path("orphan.md")
        (root / orphan).write_text("# Orphan\n", encoding="utf-8")
        assert any("Unreachable document: orphan.md" in e for e in check_repo(root, base_paths | {sub_readme, orphan}))

        # Missing target & root-leading link
        (root / readme).write_text("[Missing](missing.md)\n", encoding="utf-8")
        assert any("missing link target" in e for e in check_repo(root, base_paths))
        (root / readme).write_text("[RootAbs](/README.md)\n", encoding="utf-8")
        assert any("root-leading link forbidden" in e for e in check_repo(root, base_paths))
        (root / readme).write_text("# Clean\n", encoding="utf-8")

        # Budget guards
        (root / agents).write_text("x" * (AGENTS_MAX_BYTES + 1), encoding="utf-8")
        assert any("AGENTS.md size" in e for e in check_repo(root, base_paths))
        (root / agents).write_text("[Home](README.md)\n", encoding="utf-8")
        (root / readme).write_text("x" * (TOTAL_MARKDOWN_MAX_BYTES + 1), encoding="utf-8")
        assert any("Total Markdown size" in e for e in check_repo(root, base_paths))

    print("[context] selftest: positive mutants & negative controls PASS")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Run Tier 0 context hygiene & link reachability checks.")
    parser.add_argument("--repo", default=str(ROOT), help="Path to repository root")
    parser.add_argument("--selftest", action="store_true", help="Run mutant and negative-control self-tests")
    args = parser.parse_args()

    if args.selftest:
        return run_selftest()

    repo = Path(args.repo).resolve()
    paths = list_workspace_paths(repo)
    errors = check_repo(repo, paths)
    if errors:
        for err in errors:
            print(f"[context] FAIL: {err}", file=sys.stderr)
        return 1

    docs = [p for p in paths if is_doc_file(p)]
    agents_b = (repo / "AGENTS.md").stat().st_size
    total_b = sum((repo / p).stat().st_size for p in docs)
    print(
        f"[context] PASS ({len(docs)} docs, AGENTS.md={agents_b}/{AGENTS_MAX_BYTES} B, "
        f"total={total_b}/{TOTAL_MARKDOWN_MAX_BYTES} B)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
