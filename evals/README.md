# `my-note` Evaluation & Verification Harness (`evals/`)

> 2026-11-24 修订：依据 [第一性原理审查 §9](../review/2026-11-24-first-principles-review.md) 的决策 D1–D7 更新。评测只为保障实现质量（D6）：保留 Plane A 确定性门禁，Plane B 统计评测与自动爬山资产已移入 [`archive/`](./archive/)。

> **IMMUTABLE VERIFIER RULE (MANDATORY)**:
> Feature and bugfix PRs **MUST NOT** modify any file inside `evals/`.
> During CI, `immutable-verifier-guard` blocks downstream jobs if a non-`[eval-only]` PR touches `evals/`, and every job resets `evals/` to the PR base commit before running checks (`rm -rf evals/ && git checkout <base-sha> -- evals/`).
> To add or revise evaluation cases, snapshots, or regression seeds, open a dedicated **`[eval-only]`** PR touching only `evals/` and [`docs/eval-framework.md`](../docs/eval-framework.md) (on `[eval-only]` PRs, CI verifies the diff touches no other paths and runs the PR's `evals/`).

## Directory Layout

### 现行资产（Plane A，进 CI 门禁）

- [`seeds/regression_seeds.txt`](./seeds/regression_seeds.txt) — Shrunk deterministic `SimCluster` `u64` seeds replayed on every commit (Tier 0/1)。同步核心 DST 与针对 workerd / miniflare 真实 Worker 的契约测试共用场景语料（F-12）；依赖已移除机制的种子以 `# RETIRED` 注释保留、不再回放。
- `fixtures/` — Dirty Heynote `∞∞∞` migration samples and XSS / `<foreignObject>` payload vectors（供导入差分、格式化幂等与渲染安全测试使用）。
- [`golden/`](./golden/) — 11 个 CLI 黄金测试场景（`G01`–`G11`）、植错自检门禁（`--selftest`，`MG-01`–`MG-07`）及冻结规范化快照（[`snapshots/`](./golden/snapshots/)）与统一运行脚本 [`run_golden.sh`](./golden/run_golden.sh)：在隔离 `HOME`/`XDG_*`/`MYNOTE_DATA_DIR` 环境中断言 `--json` 输出结构、退出码、错误码、数据库终态、L1–L3 `--help` 非空与 `skill/SKILL.md < 250 tokens` 预算；取代 Plane B「Agent 能否正确使用 CLI」的目标。运行方式：`./evals/golden/run_golden.sh --selftest`（毫秒级判分器自检）或 `cargo build --bin mynote && ./evals/golden/run_golden.sh`。
- [`ux/`](./ux/) — 冻结的 UX 与三端排版门禁（[`ux_principles.json`](./ux/ux_principles.json) 定义 `P1`–`P5` 与按需盲审 `VR-01`–`VR-09`；[`run_ux_eval.sh`](./ux/run_ux_eval.sh) 校验 `UX-01`–`UX-07`：64 项跨端色值、100 组 WCAG 对比度、GPUI 光学物理、封闭控件层级、IME/Tier 2/加密外壳零泄漏与三端排版/等边引用框/移动端无重叠，附 `--selftest` `MUX-01`–`MUX-12`）。运行：`./evals/ux/run_ux_eval.sh --selftest && ./evals/ux/run_ux_eval.sh`。
- `reports/` — Archived milestone gate results.

门禁的完整清单（属性测试、DST、真实 Worker 契约测试、INV-RECOVERY、INV-KEY-LIVENESS / INV-SHRED-BOUND / INV-GRACE、SEC 取证、格式化幂等、CLI 黄金测试、可选信封 fuzz、macOS + Linux CI）以 [`docs/eval-framework.md`](../docs/eval-framework.md) 为单一事实来源，此处不重复定义。

### 归档资产（[`archive/`](./archive/)，不进 CI）

仅作参考，CI 不读取、不回放：

- [`archive/climb-spec.toml`](./archive/climb-spec.toml) — 自动爬山历史配置。
- [`archive/schemas/eval-case.v1.schema.json`](./archive/schemas/eval-case.v1.schema.json) — Plane B 用例 Schema。
- [`archive/schemas/scorecard.v1.schema.json`](./archive/schemas/scorecard.v1.schema.json) — 四数计分卡 Schema。
- [`archive/cases/dev/`](./archive/cases/dev/) — Plane B 开发集用例。

**恢复条件**：仅在 CLI 黄金测试全过仍观察到 Agent 系统性用错 CLI 时重评统计评测（[review §9.9](../review/2026-11-24-first-principles-review.md)）。

## 已移除 / 推迟（2026-11-24）

- Plane B 统计评测（`pass^3`、Kappa、McNemar）：由 CLI 黄金测试替代。
- 自动爬山、跨模型评委与 LLM 评分门禁：移除。
- 种子 `INV-SYNC-4` / `INV-SYNC-5`：依赖机制已删（[review §9.3 / §9.7](../review/2026-11-24-first-principles-review.md)）。
