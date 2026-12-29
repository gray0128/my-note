# 验证与门禁索引

排查同步故障须保留原始 `SimSeed`，避免随机重跑掩盖分歧。`evals/` 冻结规则见 [evals/README.md](../evals/README.md)（非 `[eval-only]` 禁改 `evals/`；`[eval-only]` 仅改 `evals/`、本文件及 `.ael/ael.pins` 的 `evals/` 哈希）。

## 本地入口（[Makefile](../Makefile)）

- `eval-selftest`：判分器植错自检；`eval-fast`：Tier 0（上下文、架构、UX、AEL、fmt、种子）。
- `eval-contract`：Tier 1（`web`/`cloud-cf`/`cloud-share`、`clippy`+DST、桌面 UX、CLI 黄金）。
- `eval-ui` / `eval-all`：Playwright E2E（或全量）。

## CI 与套件

- **CI**：[ci.yml](../.github/workflows/ci.yml) 按 `scripts/classify-ci-paths.py` 分流，覆盖 `[ubuntu, macos-26, windows]`；[pr-eval-guard.yml](../.github/workflows/pr-eval-guard.yml) 守卫标题 `edited`；[nightly.yml](../.github/workflows/nightly.yml) 跑 100k DST。
- **静态**：`ael --no-daemon check --strict` + `.ael/ael.pins`、`scripts/check-architecture.py`（`ARCH-01..16`）、`scripts/check-context.py`。
- **同步/云端**：`SimCluster` + `evals/seeds/regression_seeds.txt`、F-12 `tests/scenarios/*.json`、`cloud-cf`/`cloud-share` vitest-pool-workers。
- **CLI/UX/E2E**：`evals/golden`（G01-G11/MG-01-MG-07/`skill/SKILL.md < 250 tokens`）、`evals/ux`（UX-01-UX-07/MUX-01-MUX-12）+ `crates/mynote-desktop/tests/ux_contract.rs`、Playwright PWA E2E。
