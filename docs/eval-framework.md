# 验证入口

[PR 工作流](../.github/workflows/ci.yml)与[夜间工作流](../.github/workflows/nightly.yml)决定运行范围。同步故障保留原始 `SimSeed`，随机重跑可能掩盖同一输入下的分歧。

## 7. 确定性门禁与黄金测试

[冻结规则](../evals/README.md)把修改判据与修改实现分开，防止两者一起偏移。`ael --no-daemon check --strict --depth` 校验 `.ael/` 组件边界、锁定签名与测试锚点；[判分器](../evals/golden/run_golden.py)、[架构检查](../scripts/check-architecture.py)与[上下文检查](../scripts/check-context.py)均提供 `--selftest` 植错自检，并从 `README.md` 与 `AGENTS.md` 两个根入口校验文档可达性。
