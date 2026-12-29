# my-note

边界、线格式、状态机与否决方案见 `.ael/system.k`：

- 改代码或符号前按 [AEL 指南](.agents/skills/ael/SKILL.md) 跑 `ael --no-daemon contract <file>`，改后跑 `ael --no-daemon check --strict`；**未获授权禁改 `.ael/`、禁跑 `ael pin` 或 `--allow-spec-edit`**。
- 块冲突、删除与快照走 [materialize_block](crates/mynote-core/src/materialize.rs) 及 `MobileReadState::materialize_block`（先在完整因果图求叶子再验密钥）；Tier 2 仅在客户端 `VaultSession` 处理，Daemon 与 `exec` 插件禁触 `VKEK`。
- 非 `[eval-only]` PR 禁改 [evals/](evals/README.md)；改依赖、路由或文档后跑 `python3 scripts/check-architecture.py` 与 `python3 scripts/check-context.py`。
- 禁本机跑生产 `wrangler deploy` / `cf deploy`，见 [同步运维](cloud-cf/README.md)、[分享运维](cloud-share/README.md)、[信任边界](docs/threat-model.md) 与 [安装接入](README.md)。
