# 验证入口

[PR 工作流](../.github/workflows/ci.yml)与[夜间工作流](../.github/workflows/nightly.yml)决定门禁运行范围。排查同步故障必须保留原始 `SimSeed`，随机重跑会掩盖同一输入下的状态分歧。[冻结规则](../evals/README.md)将修改判据与修改实现物理隔离，防止两者同时偏移。
