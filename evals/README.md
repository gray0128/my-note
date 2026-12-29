# `my-note` Evaluation & Verification Harness (`evals/`)

> **IMMUTABLE VERIFIER RULE**: Feature/bugfix PRs **MUST NOT** touch `evals/`.
> [`ci.yml`](../.github/workflows/ci.yml) (`immutable-verifier-guard`) blocks violations and resets `evals/` to `<base-sha>` per job; [`pr-eval-guard.yml`](../.github/workflows/pr-eval-guard.yml) guards PR title `edited`.
> Updates require an **`[eval-only]`** PR touching only `evals/`, [`docs/eval-framework.md`](../docs/eval-framework.md), and `evals/` hashes in [`.ael/ael.pins`](../.ael/ael.pins).

## 现行资产（Plane A，冻结进 CI）

- [`seeds/regression_seeds.txt`](./seeds/regression_seeds.txt) — Rust `SimCluster` 确定性回归 `u64` 种子（Tier 0/1 每次提交回放）；已淘汰项（`INV-SYNC-4`/`5`）以 `# RETIRED` 保留、不回放。
- [`golden/`](./golden/) — 11 个 CLI 黄金场景（`G01`–`G11`）、[`snapshots/`](./golden/snapshots/)、自检 `MG-01`–`MG-07` 与 [`run_golden.sh`](./golden/run_golden.sh)：隔离校验 `--json`、退出码、错误码、SQLite 终态、L1–L3 `--help` 与 `skill/SKILL.md < 250 tokens`。运行：`./evals/golden/run_golden.sh --selftest` 或 `cargo build --bin mynote && ./evals/golden/run_golden.sh`。
- [`ux/`](./ux/) — [`ux_principles.json`](./ux/ux_principles.json)（`P1`–`P5`、按需盲审 `VR-01`–`VR-09`）与 [`run_ux_eval.sh`](./ux/run_ux_eval.sh)（`UX-01`–`UX-07`：64 色值、100 WCAG、GPUI 光学、封闭控件、IME/Tier 2/加密外壳零泄漏、三端排版；`--selftest` `MUX-01`–`MUX-12`）。运行：`./evals/ux/run_ux_eval.sh --selftest && ./evals/ux/run_ux_eval.sh`。

### 仓内共享测试语料（非冻结）

- [`tests/fixtures/`](../tests/fixtures/) — `heynote_dirty.txt`、`xss_vectors.json`（导入差分、格式化幂等、XSS 测试）。
- [`tests/scenarios/`](../tests/scenarios/) — F-12 跨语言契约场景（`m1_relay_contract.json`、`m2_shred_and_snapshot_contract.json`），由 Rust `SimCluster` 与 `cloud-cf` `@cloudflare/vitest-pool-workers` 共同回放。

## 全量门禁对齐

完整门禁与 `Makefile` 入口以 [`docs/eval-framework.md`](../docs/eval-framework.md) 为准：CI 覆盖 `[ubuntu-latest, macos-26, windows-latest]`（含 `SEC-WIN-PIPE`/`SEC-WIN-CLIP`、`verify-windows-release.ps1`），静态层含 AEL v0.3.0、`ARCH-01..16`、`check-context.py`，契约与 UI 含 `web-checks`、`cloud-cf-checks`、`cloud-share-checks`、`mynote-desktop` + `ux_contract.rs`、CLI 黄金与 Playwright PWA E2E。

## 归档资产（[`archive/`](./archive/)，不进 CI）

依 [`.ael/system.k`](../.ael/system.k) D6，Plane B LLM 评委、统计评测与自动爬山（`climb-spec.toml`、`schemas/`、`cases/dev/`）非确定且不可守卫线格式/持久性，已归档且不进 CI；CLI 契约改由确定性黄金测试保障，仅在全过仍现系统性误用时重评。
