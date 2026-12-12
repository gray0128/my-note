# my-note

架构边界、跨端线格式、状态机与已否决方案由 `.ael/system.k` 守卫：

- 改动模块依赖、公开符号、线格式、状态流转或测试锚点：按 [AEL 指南](.agents/skills/ael/SKILL.md) 先运行 `ael --no-daemon contract <file>`，改后执行 `ael --no-daemon check --strict --depth`；**未获显式授权禁止运行 `ael lock`**。
- 改动块冲突、删除或快照：从 [materialize_block](crates/mynote-core/src/materialize.rs) 入手（先在完整因果图求叶子再验密钥）；Daemon 与 `exec` 插件禁触 `VKEK` 或 Tier 2 明文。
- 非 `[eval-only]` PR 严禁修改 [evals/](evals/README.md)。改依赖、同步请求或文档后运行 `python3 scripts/check-architecture.py` 与 `python3 scripts/check-context.py`。
- DO 单条 SQL 参数 `<= 100`，`101` WS 升级禁包响应头；云端仅走 [部署流水线](.github/workflows/deploy-cloud.yml)。其余见 [README](README.md) 与 [架构决策](docs/architecture-proposal.md)。
