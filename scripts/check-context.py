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
TOTAL_MARKDOWN_MAX_BYTES = 26624

FROZEN_LEGACY_REVIEW_ALLOWLIST = frozenset({"review/2026-11-24-first-principles-review.md"})

ARTIFACT_DIR_NAMES = re.compile(
    r"^(?:\.audit|plans|planning|proposals|rfcs|drafts|changelogs|reviews|research|"
    r"screenshots|pr[-_]?(?:assets|artifacts|files|screenshots|summaries)|"
    r"work[-_]?(?:logs?|plans?)|task[-_]?plans?|计划|截图|提案|草稿)$",
    re.I,
)
TOP_LEVEL_ARTIFACT_DIRS = {"plan", "proposal", "rfc", "draft", "changelog", "review", "screenshot"}
ARTIFACT_FILE_NAMES = re.compile(
    r"^(?:todo\.md|.+\.todo\.md|changelog\.md|(?:work|task)[-_]?plan.*\.(?:md|mdx|markdown)|"
    r"pr[-_]?summary.*\.(?:md|mdx|markdown))$",
    re.I,
)
AGENT_DOTDIR_PLAN_SUBDIRS = {"plans", "planning", "todos", "drafts", "screenshots"}
AGENT_DOTDIRS = {".claude", ".cursor", ".codex", ".gemini", ".agents"}

NEGATION_LINE_RE = re.compile(
    r"(?:\b(?:never|do\s+not|don't|must\s+not|forbid\w*|prohibit\w*|avoid|ban(?:ned)?)\b|"
    r"严禁|禁止|不得|不要|避免|阻止)",
    re.I,
)
MANDATED_BLOAT_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (
        re.compile(
            r"(?:\b(?:keep|maintain|write|update|commit|track)\b[^\n.。;；]{0,48}\b(?:running\s+plan|plan\s+files?|todo\.md)\b|"
            r"(?:持续更新|维护|提交|编写)[^\n。；]{0,24}(?:计划文件|进度计划))",
            re.I,
        ),
        "agent instruction mandates maintaining running plan files in git",
    ),
    (
        re.compile(
            r"(?:\b(?:add|append|write|update)\b[^\n.。;；]{0,56}\b(?:per[- ]pr|each\s+pr|every\s+pr)\b[^\n.。;；]{0,40}\b(?:summary|summaries|changelog)\b|"
            r"(?:\bper[- ]pr\b|\bon\s+(?:each|every)\s+pr\b)[^\n.。;；]{0,48}\b(?:add|append|update)\b[^\n.。;；]{0,40}\b(?:feature\s+summary|changelog|docs?)\b|"
            r"(?:每次|每个|按)\s*PR[^\n。；]{0,28}(?:添加|追加|更新|编写)[^\n。；]{0,20}(?:功能摘要|变更摘要|文档摘要))",
            re.I,
        ),
        "agent instruction mandates per-PR feature summaries in docs",
    ),
)
FENCED_CODE_RE = re.compile(r"(?ms)^[ \t]*(?:`{3,}|~{3,})[^\n]*\n.*?^[ \t]*(?:`{3,}|~{3,})[ \t]*$")
INLINE_CODE_RE = re.compile(r"`[^`\n]+`")
LINK_RE = re.compile(r"\]\(([^)\s]+)(?:\s+[\"'][^)]*[\"'])?\)")
SCHEME_RE = re.compile(r"^[a-zA-Z][a-zA-Z0-9+.-]*:")
SOURCE_DOC_REF_RE = re.compile(r"\bdocs/[A-Za-z0-9_./-]+\.md\b")
SOURCE_REF_SCAN_PREFIXES = (
    "crates/mynote-core/src/",
    "crates/mynote-core/tests/",
    "crates/mynote-store/src/",
    "crates/mynote-store/tests/",
    "crates/mynote-ipc-client/src/",
    "crates/mynote-ipc-client/tests/",
    "crates/mynote-cli/src/",
    "crates/mynote-cli/tests/",
    "crates/mynote-desktop/src/",
    "crates/mynote-desktop/tests/",
    "crates/mynote-wasm/src/",
    "crates/mynote-wasm/tests/",
    "web/src/",
    "cloud-cf/src/",
    "cloud-share/src/",
)
SOURCE_REF_SUFFIXES = {".rs", ".ts", ".tsx", ".js", ".mjs"}


def is_planning_or_screenshot_artifact(rel_path: Path) -> bool:
    posix = rel_path.as_posix()
    if posix in FROZEN_LEGACY_REVIEW_ALLOWLIST:
        return False
    parts = rel_path.parts
    if len(parts) >= 2 and parts[0].lower() in TOP_LEVEL_ARTIFACT_DIRS:
        return True
    if len(parts) >= 2 and parts[0].lower() in AGENT_DOTDIRS and parts[1].lower() in AGENT_DOTDIR_PLAN_SUBDIRS:
        return True
    if any(ARTIFACT_DIR_NAMES.fullmatch(part) for part in parts[:-1]):
        return True
    return bool(ARTIFACT_FILE_NAMES.fullmatch(rel_path.name))


def is_agent_instruction_file(rel_path: Path) -> bool:
    return (
        rel_path.name in {"AGENTS.md", "CLAUDE.md", "GEMINI.md", "SKILL.md", ".cursorrules", ".windsurfrules", ".clinerules"}
        or rel_path.parts[:1] in {(".agents",), (".claude",), (".cursor",), ("skill",)}
    )


def find_bloat_instruction_errors(rel_path: Path, text: str) -> list[str]:
    errors: list[str] = []
    prose = strip_markdown_code(text)
    for lineno, line in enumerate(prose.splitlines(), start=1):
        if NEGATION_LINE_RE.search(line):
            continue
        for rx, reason in MANDATED_BLOAT_PATTERNS:
            if rx.search(line):
                errors.append(f"{rel_path.as_posix()}:{lineno}: forbidden prose rule ({reason})")
    return errors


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

    for doc_rel in sorted(docs):
        if doc_rel.name == "SKILL.md":
            skill_size = (repo / doc_rel).stat().st_size
            if skill_size > SKILL_MAX_BYTES:
                errors.append(f"{doc_rel.as_posix()} size {skill_size} B exceeds {SKILL_MAX_BYTES} B budget")
        if is_agent_instruction_file(doc_rel):
            errors.extend(find_bloat_instruction_errors(doc_rel, (repo / doc_rel).read_text(encoding="utf-8")))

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

    allowlisted_docs = {Path(p) for p in FROZEN_LEGACY_REVIEW_ALLOWLIST}
    for orphan in sorted(docs - seen - allowlisted_docs):
        errors.append(f"Unreachable document: {orphan.as_posix()}")

    for rel in sorted(paths):
        posix = rel.as_posix()
        if rel.suffix in SOURCE_REF_SUFFIXES and posix.startswith(SOURCE_REF_SCAN_PREFIXES):
            src_txt = (repo / rel).read_text(encoding="utf-8", errors="ignore")
            for doc_ref in sorted(set(SOURCE_DOC_REF_RE.findall(src_txt))):
                if Path(doc_ref) not in docs:
                    errors.append(f"{posix}: references deleted or missing document `{doc_ref}`")

    return errors


IGNORED_NOGIT_DIRS = frozenset({
    ".git",
    "__pycache__",
    "target",
    "node_modules",
    "dist",
    "dist-pwa",
    "pkg",
    "pkg-pwa",
    ".wrangler",
    ".cloudflare",
    ".vite",
    "coverage",
})


def list_workspace_paths(repo: Path) -> set[Path]:
    if (repo / ".git").exists():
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

    result = set()
    for dirpath, dirnames, filenames in os.walk(repo):
        dirnames[:] = sorted(d for d in dirnames if d not in IGNORED_NOGIT_DIRS)
        rel_dir = Path(dirpath).relative_to(repo)
        for fname in sorted(filenames):
            if fname in {".DS_Store", "Thumbs.db"} or fname.endswith((".pyc", ".pyo", ".db", ".db-wal", ".db-shm", ".sock")):
                continue
            rel = fname if rel_dir == Path(".") else (rel_dir / fname).as_posix()
            result.add(Path(rel))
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

        # Negative controls: legitimate module and doc names (plus frozen legacy review target and negation rules)
        legit_paths = base_paths | {
            Path("crates/core/src/files/mod.rs"),
            Path("web/src/plan/scheduler.ts"),
            Path("tests/artifacts_helper.rs"),
            Path("review/2026-11-24-first-principles-review.md"),
        }
        for lp in legit_paths - base_paths:
            (root / lp).parent.mkdir(parents=True, exist_ok=True)
            (root / lp).write_text("# Ok\n", encoding="utf-8")
        qplan = Path("docs/query-plan.md")
        (root / qplan).parent.mkdir(parents=True, exist_ok=True)
        (root / qplan).write_text("# Query Plan\n", encoding="utf-8")
        (root / agents).write_text(
            "# Root\n\nDo not maintain running plan files in git. 非 `[eval-only]` PR 严禁修改文档摘要。\n"
            "See [Home](README.md).\n",
            encoding="utf-8",
        )
        (root / readme).write_text("[Plan](docs/query-plan.md)\n", encoding="utf-8")
        assert check_repo(root, legit_paths | {qplan}) == [], f"legitimate paths falsely flagged: {check_repo(root, legit_paths | {qplan})}"
        (root / agents).write_text("# Root\n\nSee [Home](README.md).\n", encoding="utf-8")

        # Positive mutants: planning/review/research/proposal/screenshot artifacts
        for bad in (
            "plans/roadmap.md",
            "plan/m7.md",
            "proposals/gpui-v2.md",
            "rfcs/0001-sync.md",
            "drafts/notes.md",
            "review/2026-12-19-new-review.md",
            "reviews/pending/a.md",
            "research/pending/b.md",
            ".claude/Plans/draft.md",
            ".agents/plans/next.md",
            ".audit/run.todo.md",
            "PR-screenshots/1.png",
            "todo.md",
            "CHANGELOG.md",
            "pr-summary-12.md",
            "work-plan-v2.md",
        ):
            bp = Path(bad)
            (root / bp).parent.mkdir(parents=True, exist_ok=True)
            (root / bp).write_text("x", encoding="utf-8")
            errs = check_repo(root, base_paths | {bp})
            assert any("planning/screenshot artifact" in e for e in errs), f"mutant {bad} escaped: {errs}"

        # Positive mutants: instructions telling agents to keep running plans in git or per-PR feature summaries
        for bad_instr in (
            "Always maintain a running plan file in git under docs/.\n[Home](README.md)\n",
            "On every PR, append a feature summary to docs/overview.md.\n[Home](README.md)\n",
            "请持续更新计划文件并提交到仓库。\n[Home](README.md)\n",
            "每次 PR 在文档中添加功能摘要。\n[Home](README.md)\n",
        ):
            (root / agents).write_text(bad_instr, encoding="utf-8")
            errs = check_repo(root, base_paths)
            assert any("forbidden prose rule" in e for e in errs), f"bloat instruction escaped: {bad_instr!r} -> {errs}"
        (root / agents).write_text("# Root\n\nSee [Home](README.md).\n", encoding="utf-8")

        # Positive mutant: oversized `.agents/skills/*/SKILL.md`
        oversized_skill = Path(".agents/skills/demo/SKILL.md")
        (root / oversized_skill).parent.mkdir(parents=True, exist_ok=True)
        (root / oversized_skill).write_text("x" * (SKILL_MAX_BYTES + 1), encoding="utf-8")
        (root / agents).write_text("[Home](README.md) [Skill](.agents/skills/demo/SKILL.md)\n", encoding="utf-8")
        assert any(".agents/skills/demo/SKILL.md size" in e for e in check_repo(root, base_paths | {oversized_skill}))
        (root / agents).write_text("# Root\n\nSee [Home](README.md).\n", encoding="utf-8")

        # Positive mutant: source and Rust test files referencing a deleted `docs/*.md` path
        for stale_rel in ("crates/mynote-core/src/stale_comment.rs", "crates/mynote-cli/tests/stale_test.rs"):
            stale_src = Path(stale_rel)
            (root / stale_src).parent.mkdir(parents=True, exist_ok=True)
            (root / stale_src).write_text("// See docs/deleted-spec.md for old details\n", encoding="utf-8")
            assert any(
                "references deleted or missing document `docs/deleted-spec.md`" in e
                for e in check_repo(root, base_paths | {stale_src})
            ), f"stale ref in {stale_rel} escaped"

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
