# 官方插件矩阵与宿主支撑规范 (`official-plugins-spec.md`)

> 2026-11-30 制定：依据决策 **D12**（Epic `#108` / Issue `#109`，追溯记录见 [`review/2026-11-24-first-principles-review.md`](../review/2026-11-24-first-principles-review.md) §9.12），将 [`2026-11-28-plugin-architecture-analysis.md`](../research/converted/2026-11-28-plugin-architecture-analysis.md) §4 与 [`2026-11-28-10-directions-infra-analysis.md`](../research/pending/2026-11-28-10-directions-infra-analysis.md) 中全部可插件化方向正式转化为编码级规范。
>
> **单一事实来源（SSOT）划分**：本文档是 **D12 最小宿主支撑增量**与**官方参考插件矩阵（2 个存量插件 + 8 个新增插件）**的唯一权威定义处。插件底层领域类型（`PluginId`、`PluginManifestV1`、`PluginRuntime`、`PluginResult`）与 Core WASM 3-Export ABI v1 以 [`data-structures.md`](./data-structures.md) §2.3 为准；CLI、子进程加固与本地 Daemon API 契约以 [`interface-contracts.md`](./interface-contracts.md) §2.3、§2.4、§3.2 为准；安全边界以 [`threat-model.md`](./threat-model.md) §10.2 为准；质量门禁以 [`eval-framework.md`](./eval-framework.md) §5、§10 为准。

---

## 目录

1. [定位、硬预算与 10 方向完整裁决矩阵](#1-定位硬预算与-10-方向完整裁决矩阵)
2. [最小宿主支撑契约（D12 增量，向后兼容 D10）](#2-最小宿主支撑契约d12-增量向后兼容-d10)
3. [8 个新增官方插件逐项精确契约](#3-8-个新增官方插件逐项精确契约)
4. [构建、跨平台分发打包与质量门禁](#4-构建跨平台分发打包与质量门禁)

---

## 1. 定位、硬预算与 10 方向完整裁决矩阵

### 1.1 全局硬工程预算与不可退让红线

D12 官方插件矩阵与最小宿主支撑在整个设计与实现周期内执行以下硬预算：

- **云端零改动**：`cloud-cf/src/` 业务代码改动量为 `0 LOC` `[保证]`（保持 M6 基线 `1,222 / 1,250 LOC` `[已测]`）。所有插件产出均复用既有笔记 `ops` 日志、`MNC1` 独立剪贴板队列或 `--ephemeral` 零写库纯内存通道。
- **手机 PWA 零膨胀**：手机只读 PWA WASM 包（`web/src/wasm/pkg-pwa/`）体积增量为 `0 B` `[保证]`。手机端不运行插件，插件生成的标准笔记块（Markdown、JSON、Mermaid、纯文本）在手机 PWA 中按既有只读视图直接展示与复制。
- **不可变验证器零触碰**：`evals/` 目录下文件改动数为 `0` `[保证]`，新增测试全部落位于 `crates/` 单元/集成测试与 `tests/e2e/`。
- **单二进制与插件体积预算**：桌面单体 `mynote` Release 剥离二进制保持 `< 15 MiB` `[目标]`（macOS `arm64` 实测 `10.418 MiB` `[已测]`，Windows `x86_64` 实测 `12.99 MiB` `[已测]`）；每个 Core WASM 3-Export ABI v1 零导入 `.wasm` 插件产物严格 `< 50 KiB`（`51,200 B`）`[目标]`，加载期强制断言 `module.imports().is_empty()` `[保证]`（`INV-PLUGIN-ZERO-IMPORT`）。
- **默认零预激活与冷启预算**：无插件安装时 CLI 与 Daemon 启动延迟增量保持 `< 1 ms` `[目标]`（实测 `+0.021 ms` `[已测]`）；随 Release 归档分发的 `plugins/` 目录仅作本地离线参考库，不自动启用。
- **Tier 2 与单写入方红线**：常驻 Daemon 与 `exec` 子进程接触 Tier 2 明文或 `VKEK` 的次数为 `0` `[保证]`（`SEC-03` / `SEC-10`）；插件禁止直连写 `<data_dir>/mynote.db`，一切块新建与块更新必须经单写入方提交并强制标记 `actor = "plugin:<id>"` `[保证]`；严禁经 `my-note` 云同步流自动下发可执行插件代码 `[保证]`。

### 1.2 10 个调研方向的完整转化与裁决矩阵

下表给出 [`2026-11-28-10-directions-infra-analysis.md`](../research/pending/2026-11-28-10-directions-infra-analysis.md) 全部 10 个方向在 D10 / D12 下的最终归属：

| 方向编号与主题 | 最终裁决 | 落位路径与运行时形态 | 核心边界依据 |
| --- | --- | --- | --- |
| **1. 反应式活算纸 `calc`** | **已在 M5-P2 交付** | [`plugins/calc`](../plugins/calc/)（`calc.wasm` `39,906 B` `[已测]`，`wasm`，`#![no_std]`，`tier2_capable = true`） | 按键级低延迟求值且需支持解锁态 Tier 2 块，在 `wasmi` 与桌面独立 `'self'` Web Worker 双宿主零导入执行 |
| **2. 跨机 E2EE Agent 共享白板** | **转化为官方插件（D12）** | `plugins/agent-board`（`exec`，`worker`，`python`） | 基于 `block.saved` 事件与 `expected_heads` 乐观锁实现跨机任务认领与交棒，严格隔离于专属 `target_buffer` |
| **3. `vault exec` 零落盘注入与凭据空投** | **维持留核心 CLI，绝不下放插件域** | 保留为 `mynote-cli` 核心待办候选（非插件） | `VKEK` 与 Tier 2 明文仅允许驻留短生命周期 CLI `/dev/tty`（Windows `CONIN$`）交互进程内存或前端 `WasmVaultSession`，下放插件宿主会违反 `SEC-03` / `SEC-10` |
| **4. `clip-write` 个人盲投递箱** | **转化为官方插件（D12）** | `plugins/dead-drop`（`exec`，`worker`，`python`） | 外部半可信节点持无 `SMK` 的 `clip-write` 令牌推送 `mynote-drop/v1`，桌面 `reactor` 去重归档至 `"drops"` Buffer |
| **5. 排障可视化工作台** | **M5-P2 已交付部分 + 新增官方插件（D12）** | 既有 [`plugins/json-inspect`](../plugins/json-inspect/)（`30,755 B` `[已测]`）+ 新增 [`plugins/dev-toolkit`](../plugins/dev-toolkit/)（`dev_toolkit.wasm` `47,725 B` `[已测]` < `50 KiB` `[目标]`，`wasm`，`#![no_std]`，`tier2_capable = true`） | 递归规范化语义 Diff、JWT/Epoch/URL/CIDR/Cron 检视、行尾 `Gutter` 与编解码均为纯函数计算，零导入 WASM 可同时服务 Tier 1 与解锁态 Tier 2 块（低频 CLI 更新驱动 `Pele` 预览属原生用法，高频秒级写库因污染永久 `sync_ops` 明确禁止） |
| **6. OpLog 排障黑匣子与双机现场恢复** | **转化为官方插件（D12）** | `plugins/oplog-timeline`（`exec`，`oneshot`，`python`） | 纯只读调用 `MYNOTE_BIN` JSON 子命令，按 5 分钟会话窗口聚合跨设备活跃摘要与复盘草稿，兼容碎纸空洞与加锁块脱敏 |
| **7. 移动端捕获 → 常驻桌面自动分拣收件箱** | **转化为官方插件（D12）** | `plugins/clip-inbox`（`exec`，`worker`，`python`） | 守住 D1′ 手机禁写笔记边界，仅在单台显式 opt-in（`auto_promote = true`）的常驻桌面将 `@inbox` 剪贴板提升为正式笔记块 |
| **8. 跨平台 E2EE 瞬时微接力** | **转化为官方插件（D12）** | `plugins/micro-handoff`（`exec`，`worker`，`python`） | 复用 `--ephemeral` 零写库 WS 直推通道，硬禁远程命令执行与自动拉起浏览器/文件，仅允许 `http(s)://` 被动通知 |
| **9. 离线单文件简报与零服务端密码密囊** | **转化为官方插件（D12）** | `plugins/html-capsule`（`exec`，`oneshot`，`python`） | 导出零外部请求的离线 `.html` 简报，以及 `PBKDF2-HMAC-SHA256`（`600,000` 次）+ `AES-256-GCM` 的原生 WebCrypto 自解密单文件密囊 |
| **10. 可执行 HTTP / SQL 调试块** | **安全剥离为可选本地插件（D12）** | `plugins/query-runner`（`exec`，`worker`，`python`） | 严禁内建进 `mynote` 核心；外置为仅处理 Tier 1 块的本地工具插件，默认开启 SSRF 私网拦截并硬拒访问 `MYNOTE_DATA_DIR` / `mynote.db` |

---

## 2. 最小宿主支撑契约（D12 增量，向后兼容 D10）

D12 不修改 `PluginManifestV1` TOML Schema 版本（维持 `schema_version = 1`）、不新增 `PluginSlot` 或 `PluginResult` 变体，仅在本地 CLI 与 Daemon 宿主侧补齐以下 3 项最小支撑能力：

### 2.1 `MYNOTE_BIN`（及只读 `MYNOTE_DEVICE_ID`）环境变量注入

`crates/mynote-cli/src/exec_host.rs` 在构造子进程受控环境变量（`build_injected_plugin_env`）时，除既有 `MYNOTE_EXEC_PLUGIN_ID`、`MYNOTE_ACTOR`（固定 `"plugin:<id>"`）、`MYNOTE_EXEC_SCOPES` 与 `MYNOTE_DATA_DIR` 外，新增注入：

1. **`MYNOTE_BIN`（必填注入）**：指向当前 `mynote`（Windows 为 `mynote.exe`）可执行文件的绝对路径，消除 cargo 集成测试目录、手动解压目录、`launchd`、`apps/macos/MyNote.app` 及 Windows 计划任务等非 `$PATH` 环境差异。解析优先级如下：
   - 若父进程环境变量已显式设置非空 `MYNOTE_BIN`，先调用 `validate_executable_target` 校验合法性（拒绝空路径、控制字符、NUL 字节及 Windows `.bat` / `.cmd` / `cmd.exe`），通过后原样保留（用于隔离测试覆盖）；
   - 否则读取 `std::env::current_exe()`：若当前二进制文件名为 `mynote` / `mynote.exe`，取规范化绝对路径（Windows 剥离 `\\?\` 扩展前缀）；若当前进程为 cargo 测试可执行文件（如 `target/debug/deps/...`），在同级或父级构建输出目录定位已编译的 `mynote` / `mynote.exe`；
   - 所有 `exec` 插件回调宿主 CLI 时，必须使用 `os.environ["MYNOTE_BIN"]` 作为直接程序路径并传入参数数组（严禁经 `/bin/sh -c` 或 `cmd.exe /c` 拼接命令行）。
2. **`MYNOTE_DEVICE_ID`（公开非机密上下文，当 `data_dir` 已建库时注入）**：当 Daemon 或 `mynote ext run` 已持有本地 `LocalStore`（或只读读取到 `sync_meta` 中的本机 `device_id`）时，同步注入 26 位 ULID 字符串 `MYNOTE_DEVICE_ID=<device_id>`（与 `GET /v1/local/bootstrap` 下发的公开 `device_id` 同源，不含任何令牌或密钥），供 `oplog-timeline` 等只读插件在不直接打开 SQLite 的前提下精确执行 `other_device_only` 过滤。

### 2.2 插件受控块插入的命名 Buffer 按需创建

当已通过权限校验的插件写路径向命名目标写入新块时，单写入方统一调用 `resolve_or_create_plugin_buffer` 解析目标 Buffer，覆盖以下两类受控插件块插入入口（且 `exec` 插件在 `runner.rs` 中继续硬禁止直接调用 `mynote buf create / rename / delete`，防止删除、重命名用户 Buffer 或脱离落块空建重复标签）：

- **声明式返回值入口**：插件返回 `PluginResult::InsertBlock { buffer: Some(selector), after_block_id, lang, content }`（`exec` 插件须已通过 `ExecScope::BlockInsert` 校验），涵盖 Daemon 进程内执行（`POST /v1/local/plugins/:id/invoke` 与 `reactor` 的 `apply_plugin_result_mutation`）以及 CLI `mynote ext run`（Daemon 在线时经 `LocalIpc` 发送 `ApplyRequest::AddBlock { ..., create_named_buffer_if_missing: true }`，Daemon 未运行时直写 `LocalStore`）；
- **`exec` 插件子进程回调入口**：仅当子进程环境存在 `exec_host` 注入的非空 `MYNOTE_EXEC_PLUGIN_ID` 且 `enforce_cli_exec_plugin_guard` 已通过 `ExecScope::BlockInsert`（`"block:insert"`）校验时，插件子进程调用 `MYNOTE_BIN add --buf <selector>`（及 `MYNOTE_BIN clip promote <clip_id> --buf <selector>`）自动置 `create_named_buffer_if_missing = true`（Daemon 在线走同一 `LocalIpc` `ApplyRequest::AddBlock`，离线直写 `LocalStore`，`actor` 由 `resolve_actor` 强制锁定为 `"plugin:<id>"`），使单次调用内需写入多块的插件命令（如 `agent-board` `init-board`、`clip-inbox` 多条 `triage-latest`）在冷启动目标 Buffer 尚未存在时同样原子生效。

上述两类入口在同一单写入方锁保护下按以下确定性步骤解析 `selector`：

1. 取 `trimmed = selector.trim()`：若为空串、长度 `> 64` 字符或含控制字符，返回 `INVALID_ARGUMENT`（退出码 `2`，HTTP `400`）。
2. 调用 `store.resolve_buffer_id(trimmed)` 查找 `state = 'ACTIVE'` 的既有 Buffer（支持按 26 位 ULID 或显示名称匹配）：若命中，直接向该 `buffer_id` 插入新块。
3. 若未命中，调用 `BufferId::parse(trimmed)` 判断标识符形态：
   - 若 `trimmed` 是合法的 26 位 ULID 格式（说明插件显式指定了某个已删除或不存在的 `BufferId`），**禁止将其当作名称新建 Buffer**，保持返回 `NOT_FOUND`（退出码 `3`，HTTP `404`）；
   - 若 `trimmed` 不是 26 位 ULID（即人类可读命名 Buffer，如 `"handoff"`、`"drops"`、`"inbox"`、`"postmortem"`），单写入方在同一锁保护下先以 `forced_actor = "plugin:<id>"` 调用 `store.create_buffer(trimmed, None, forced_actor)` 自动创建该 Buffer（生成独立 Tier 1 BDEK、`MNR1` 密钥记录与 `CREATE` op），随即向新 `buffer_id` 插入目标块（同批次后续插入直接命中新建的 `ACTIVE` Buffer，零重复标签）。
4. 若上述步骤在 Daemon 进程内（含 `apply_plugin_result_mutation` 或 `LocalIpc` `ApplyRequest::AddBlock`）新建了 Buffer，Daemon 必须在广播 `blocks_changed` 之前先向 `/v1/local/ws` 广播 `buffers_changed`（包含最新 `BufferDto` 快照），确保桌面 UI 标签栏即时刷新。
5. **非插件 CLI 与 REST 契约零变更**：未携带 `MYNOTE_EXEC_PLUGIN_ID` 的人工或外部 Agent 普通命令 `mynote add --buf <nonexistent>`、`mynote clip promote <id> --buf <nonexistent>`（即便显式传入 `--actor plugin:...`）与 REST `POST /v1/local/blocks` 均保持 `create_named_buffer_if_missing = false`，严格返回 `NOT_FOUND`（退出码 `3`，HTTP `404`），不触发自动建 Buffer。

### 2.3 插件持久化配置与 OS 凭据库 `secret` 选项

为支撑 `html-capsule`（默认口令）、`query-runner`（可选 Bearer Token 与外部只读库路径）、`clip-inbox`（`auto_promote` 开关）等插件的本机持久化配置，建立非敏感配置与敏感凭据物理分离的存储与注入机制：

1. **存储分层与文件权限边界**：
   - **非敏感选项（`PluginOptionKind::String | Number | Boolean`）**：保存于 `<data_dir>/plugin_options.json`，顶层结构固定为 `{"schema_version": 1, "plugins": {"<plugin_id>": {"<key>": <json_value>}}}`。每次写入前必须对照该插件 `PluginManifestV1.options` 校验键名已声明且 JSON 类型精确匹配（`Number` 拒绝 `NaN`/无穷大）；写出时先写入同目录临时文件并设置权限（Unix `0600`；Windows 调用 `mynote-store::credentials` 同款当前用户专属受保护 NTFS DACL `SetNamedSecurityInfoW`），再原子重命名替换。**硬拒绝规则**：任何试图将 `kind = "secret"` 的键写入 `plugin_options.json` 的请求一律拒绝并返回 `INVALID_ARGUMENT`；读取时若遇到磁盘文件被外部手工塞入的 `secret` 键或未知键，忽略该键并在 `stderr`/日志告警。
   - **敏感选项（`PluginOptionKind::Secret`）**：统一复用 `crates/mynote-store/src/credentials.rs` 存入 OS 凭据库（macOS Keychain `/usr/bin/security -i`、Omarchy Linux Secret Service `secret-tool`、Windows Credential Manager `CredWriteW` + 用户态 DPAPI `CryptProtectData`；在临时目录、CI 或显式 `MYNOTE_DATA_DIR` 隔离环境下自动落入同级 `0600` / Windows DPAPI + 受保护 NTFS DACL 私有凭据文件）。凭据命名空间按 `(canonical_data_dir_hash, plugin_id, option_key)` 域分离，宿主内存中全程以 `zeroize::Zeroizing<String>` 持有，用毕即刻擦除。
   - **零明文回显不变量**：`mynote ext ls`、`mynote ext config`、`GET /v1/local/plugins` 与 `GET / PUT /v1/local/plugins/:id/options` **在任何输出模式下均永不返回 `secret` 明文值**，仅通过字符串数组 `configured_secrets: string[]` 告知哪些敏感项已配置。
2. **CLI 接口扩展（`mynote ext config`）**：
   ```text
   mynote ext config <plugin_id> [--set <k=v>...] [--set-secret <key>] [--unset <key>...] [--json]
   ```
   - 不传修改标志时：只读返回 `{ plugin_id, schema: PluginOptionDef[], values: Record<string, Value>, effective_values: Record<string, Value>, configured_secrets: string[] }`。
   - `--set <k=v>`（可重复）：校验 `<k>` 在 `PluginManifestV1.options` 中已声明且 `kind != "secret"`，将 `<v>` 按声明类型解析（`boolean` 仅接受 `"true"` / `"false"`，`number` 解析为 JSON 数值，`string` 原样保留）写入 `plugin_options.json`。若对 `kind == "secret"` 的键使用 `--set`，立即返回 `INVALID_ARGUMENT`（退出码 `2`，`hint` 提示改用 `--set-secret <key>` 以免凭据进入 Shell 历史或进程命令行表）。
   - `--set-secret <key>`：校验 `<key>` 在清单中声明为 `kind = "secret"`（严禁接受 `key=val` 形式或位置明文参数）。若当前处于交互终端且 `stdin` 未重定向，从 `/dev/tty`（Windows `CONIN$`）无回显读取单行秘密；若 `stdin` 为显式管道或重定向输入，从 `stdin` 读取 UTF-8 内容并剥离末尾单个 `\r?\n`；若读入结果为空串，返回 `EMPTY_STDIN_REFUSED`（退出码 `2`）且不覆盖既有凭据。
   - `--unset <key>`（可重复）：对非敏感键移除 `plugin_options.json` 中对应项（恢复回退至 `manifest` 默认值）；对 `secret` 键删除 OS 凭据库中对应条目。
3. **本地 Daemon REST 接口扩展（`/v1/local/plugins/:id/options`）**：
   - `GET /v1/local/plugins/:id/options`：返回 `{ plugin_id, schema, values, effective_values, configured_secrets }`（校验 `Host` + `HttpOnly` Cookie，零明文 secret）。
   - `PUT /v1/local/plugins/:id/options`：校验 `Host` + `Origin` + `HttpOnly` Cookie，请求体为 `{ values?: Record<string, string | number | boolean>, secrets?: Record<string, string>, unset?: string[] }`。`values` 若包含 `secret` 键或类型不符返回 `400 INVALID_ARGUMENT`；`secrets` 中非空值写入 OS 凭据库并以 `Zeroizing` 清零请求缓冲（空串返回 `400 INVALID_ARGUMENT`）；`unset` 清除指定键；返回更新后的同构摘要。`GET /v1/local/plugins` 的每个 `PluginSummaryDto` 同步附带 `configured_secrets: string[]`。
4. **参数合并优先级（调用期确定性求值）**：
   ```text
   manifest.options[*].default
     < plugin_options.json 持久化非敏感值 + OS 凭据库 secret 值（仅本地 Tier 1 宿主）
     < 单次调用显式参数（CLI --arg <k=v> 或 REST POST /invoke body.args）
   ```
   **Tier 2 凭据隔离硬边界**：OS 凭据库中的 `secret` 值**仅**在本地 Tier 1 调用（`wasmi` 或 `exec`）时由 Rust 宿主按需合并进 Guest `args`；桌面浏览器内的 Tier 2 `'self'` Web Worker 仅接收单块明文、`.wasm` 字节与前端非敏感选项，Daemon **绝不**向前端暴露或注入任何 OS 凭据库 `secret`。

---

## 3. 8 个新增官方插件逐项精确契约

所有插件统一接收宿主标准请求信封 `{ v: 1, plugin_id, slot, action, content, lang, block_id?, buffer_id?, event?, args }`（定义见 `crates/mynote-cli/src/{wasm_host,exec_host}.rs`），并在 `stdout`（或 WASM 线性内存响应切片）输出符合 [`data-structures.md`](./data-structures.md) §2.3 的序列化 `PluginResult` JSON（其中 `DeclarativeView` 内部标签字段名为 `kind`：`markdown` / `mermaid` / `diff` / `table` / `kv` / `code`；`ToastLevel` 取值为 `info` / `success` / `warning` / `error`）。所有 `exec` Python 插件统一采用 `entry = { launcher = "python", script = "main.py" }`，仅依赖 Python 3.10+ 标准库，确保 macOS、Omarchy Linux 与 Windows 零额外包安装即可运行。

---

### 3.1 `dev-toolkit`：零导入排障可视化与编解码工作台（方向 5）

- **基本标识与运行时**：`id = "dev-toolkit"`，`runtime = "wasm"`，`module_rel_path = "dev_toolkit.wasm"`，独立 `#![no_std]` + `extern crate alloc` Rust crate 编译至 `wasm32-unknown-unknown`，编译产物实测 `47,725 B` `[已测]`（`< 50 KiB` `[目标]`），加载期 `module.imports().is_empty()` `[保证]`，`tier2_capable = true`（支持在解锁态 Tier 2 块上由前端独立 Web Worker 纯内存运行），`slots = ["transform", "command", "inspector"]`。
- **`options` 配置表**：

  | `key` | `kind` | 默认值 | 约束与用途 |
  | --- | --- | --- | --- |
  | `indent` | `number` | `2` | 整数 `0..=8`；语义 Diff 中 JSON 规范化缩进空格数（`0` 为紧凑单行） |
  | `delimiter` | `string` | `"==="` | 非空单行分隔标记；未传 `args.right` 时用于切分单块内左右两段对比文本 |

- **`contributes` 注册表**：
  - `transforms`：
    - `base64-encode`（`title = "Base64 Encode"`，`languages = ["text", "json", "jwt"]`）
    - `base64-decode`（`title = "Base64 Decode"`，`languages = ["text", "json", "jwt"]`）
    - `url-encode`（`title = "URL Percent-Encode"`，`languages = ["text", "http"]`）
    - `url-decode`（`title = "URL Percent-Decode"`，`languages = ["text", "http"]`）
  - `commands`：`semantic-diff`（`languages = ["json", "text", "sql", "yaml", "toml"]`）、`inspect-tokens`（`languages = ["text", "json", "jwt", "http"]`）、`base64-encode`、`base64-decode`、`url-encode`、`url-decode`。
  - `inspectors`：
    - `semantic-diff`（`title = "Semantic Diff"`，`languages = ["json", "text"]`）
    - `inspect-tokens`（`title = "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)"`，`languages = ["text", "json", "jwt", "http"]`）
    - `inline-hints`（`title = "Inline Token & Timestamp Gutter"`，`languages = ["text", "json", "jwt", "http"]`）
- **输入 / 输出精确行为**：
  1. `semantic-diff`：若 `args.right` 为字符串，取 `left = content`、`right = args.right`；否则按去除 `\r` 后整行精确等于 `delimiter`（默认 `"==="`）的首个分隔行切分 `content` 为 `(left, right)`（既无 `args.right` 又无分隔行时返回错误触发 `PLUGIN_EXECUTION_FAILED` 退出码 `7`）。若 `left` 与 `right` 各自均为合法 RFC 8259 JSON，则递归将所有对象键按 UTF-8 字节字典序排序并按 `indent` 重新格式化（消除字段乱序与空白差异造成的伪冲突），否则对比原始规范化换行文本；返回 `PluginResult::View { title: "Semantic Diff", view: DeclarativeView::Diff { before, after, before_label: Some("Left"), after_label: Some("Right") } }`。
  2. `inspect-tokens`：扫描输入文本，纯确定性解析五类排障对象并汇总为 `DeclarativeView::Kv { items }`：
     - **JWT**：识别三段式 Base64URL 令牌 `header.payload.sig`，解码 Header 与 Payload JSON，输出 `jwt.alg`、`jwt.kid`、`jwt.iss`、`jwt.sub`、`jwt.aud`，并将数值型 `exp`、`iat`、`nbf` 转换为精确 UTC `ISO-8601`（`YYYY-MM-DDTHH:MM:SSZ`）及有效跨度 `exp - iat`（零导入 WASM 不访问系统时钟，不伪造当前时刻比较）；
     - **Epoch 时间戳**：识别词边界独立的 10 位秒级（`1_000_000_000..=9_999_999_999`）与 13 位毫秒级（`1_000_000_000_000..=9_999_999_999_999`）整数，输出对应 UTC `ISO-8601` 字符串；
     - **URL 与 Query 参数**：解析 `http(s)://` URL 或查询串，展开 `scheme`、`host`、`path` 及百分号解码后的各 `query.<key>`；
     - **IPv4 CIDR**：解析 `a.b.c.d/p`（`0 <= p <= 32`，每段 `0..=255`），计算并输出点分十进制子网掩码、网络地址、广播地址、可用主机起止范围与可用主机数（`/32` 为 `1`，`/31` RFC 3021 点对点为 `2`，`p <= 30` 为 $2^{32 - p} - 2$）；
     - **5 段式 Cron**：解析标准 `min hour dom month dow` 五段表达式（支持 `*`、整数、区间 `a-b`、列表 `a,b`、步进 `*/n` 与 `a-b/n`），校验值域（分 `0..=59`、时 `0..=23`、日 `1..=31`、月 `1..=12`、周 `0..=7`）并输出结构化调度语义描述。
  3. `inline-hints`：按行（1-based `line`）提取每行首个高置信度 JWT、10/13 位 Epoch、IPv4 CIDR 或整行 5 段 Cron，返回 `PluginResult::Gutter { annotations }`（`text` 为紧凑解码摘要，`copy` 为标准解码值）；无匹配行静默跳过。
  4. `base64-encode` / `base64-decode` / `url-encode` / `url-decode`：返回 `PluginResult::ReplaceContent { content, lang: None }`。`base64-decode` 同时兼容标准（`+/`）与 URL-Safe（`-_`）字母表及无 `=` 填充输入；解码字节若非合法 UTF-8 或解码语法非法，返回错误触发 `PLUGIN_EXECUTION_FAILED`（退出码 `7`）。
- **强制安全与故障护栏**：
  - 受 `fuel_limit`（默认 `50,000,000`）与 `16 MiB` 线性内存上限硬约束（`INV-PLUGIN-RESOURCE-BOUND`），任意畸形输入绝不 panic、绝不死循环。
  - 编解码动作对非空输入（`!content.is_empty()`）若产出空串，由插件与宿主双重执行**零字节熔断**（返回 `PLUGIN_EXECUTION_FAILED`，退出码 `7`，数据库零写入）。

---

### 3.2 `agent-board`：跨机 E2EE Agent 共享白板与任务交棒（方向 2）

- **基本标识与运行时**：`id = "agent-board"`，`runtime = "exec"`，`mode = "worker"`（默认 `idle_ttl_ms = 60000`），`entry = { launcher = "python", script = "main.py" }`，`timeout_ms = 5000`，`tier2_capable = false`，`slots = ["command", "inspector", "reactor"]`。
- **最小权限 `scopes`**：`["block:read", "block:write", "block:insert"]`（零剪贴板权限）。
- **`options` 配置表**：

  | `key` | `kind` | 默认值 | 约束与用途 |
  | --- | --- | --- | --- |
  | `target_buffer` | `string` | `"handoff"` | 非空白板专属 Buffer 名称；`reactor` 仅响应此 Buffer 内的变更 |
  | `default_owner` | `string` | `""` | `claim-task` 未传 `--arg owner=...` 时的默认认领标识 |

- **`contributes` 注册表**：
  - `commands`：
    - `init-board`（`title = "Initialize Agent Handoff Board"`，`languages = ["json", "markdown", "text"]`）
    - `claim-task`（`title = "Claim Task on Agent Board"`，`languages = ["json"]`）
    - `handoff-task`（`title = "Handoff Task to Peer Agent"`，`languages = ["json"]`）
  - `inspectors`：
    - `inspect-board`（`title = "Render Agent Board Mermaid Flow"`，`languages = ["json"]`）
    - `inspect-board-kv`（`title = "Inspect Agent Board Summary"`，`languages = ["json"]`）
  - `reactors`：
    - `on-board-saved`（`events = ["block.saved"]`）
- **输入 / 输出精确行为**：
  1. `init-board`：构造配套 Mermaid 概览说明块与标准 `"mynote-agent-board/v1"` JSON 状态卡（字段包含 `schema`、`board_title`、`tasks: [{ id, title, owner, status, step, artifact_commit }]`）。先通过 `MYNOTE_BIN add --buf <target_buffer> --lang markdown --json`（经 `stdin` 传入概览文本；当 `target_buffer` 默认 `"handoff"` 尚未存在时，凭子进程 `MYNOTE_EXEC_PLUGIN_ID` + `ExecScope::BlockInsert` 按 §2.2 原子新建该命名 Buffer 并落入概览块）读取返回的 `overview_block_id = data.block_id`，再在 `stdout` 返回 `PluginResult::InsertBlock { buffer: Some(target_buffer), after_block_id: Some(overview_block_id), lang: "json", content }` 将主 JSON 状态卡紧贴插在概览块正下方。
  2. `claim-task` / `handoff-task`：校验当前块为合法 `"mynote-agent-board/v1"` JSON，定位 `args.task_id`（单任务状态卡可省略 `task_id`），更新 `owner`（`claim-task` 取 `args.owner` 或 `default_owner`，`handoff-task` 取 `args.next_owner`）、`status`（`claim-task` 置 `"in_progress"`，`handoff-task` 置 `args.status` 默认 `"handoff_ready"`）、`step` 与 `artifact_commit`，返回 `PluginResult::ReplaceContent { content: formatted_json, lang: Some("json") }`。宿主侧自动附带当前块 `expected_heads` 执行乐观锁提交，双机并发抢单冲突时确定性返回 `409 HEAD_MISMATCH`（退出码 `4`）。
  3. `inspect-board` / `inspect-board-kv`：只读解析白板 JSON，`inspect-board` 生成 `flowchart LR` 状态流转图并返回 `DeclarativeView::Mermaid { source }`（交由前端离线 `Pele` 纯 SVG 渲染），`inspect-board-kv` 将每项任务的 `status`、`owner`、`step`、`artifact_commit` 展开为 `DeclarativeView::Kv { items }`。
  4. `on-board-saved`（`reactor`）：接收 `block.saved` 事件，先经 `MYNOTE_BIN buf ls --json` 解析 `target_buffer` 对应的活跃 `buffer_id`；若 `event.payload.buffer_id` 与该 ID 不一致（且名称不等于 `target_buffer`），立即返回 `PluginResult::Noop`。匹配且正文为合法 `"mynote-agent-board/v1"` JSON 时，返回 `PluginResult::Toast { level: ToastLevel::Info, message }` 汇总最新交棒状态。
- **强制安全与故障护栏**：
  - **跨 Buffer 提示词注入硬隔离**：`on-board-saved` 严格忽略 `buffer_id` / 名称不等于 `target_buffer`（默认 `"handoff"`）的一切 `block.saved` 事件，防止粘贴在 `"scratch"` 等日常草稿中的网页文本或报错日志触发白板逻辑。
  - **零 Shell 执行**：块内所有字段一律按不可信数据解析，生成 Mermaid 节点文本时剥离控制字符与换行并强制双引号包裹转义，**严禁将白板中任何字段作为 Shell 命令、脚本路径或子进程参数执行**。
  - 宿主默认忽略 `actor` 以 `"plugin:"` 开头的事件并执行每分钟 `30` 次滚动限流（`SEC-10` ④），零自触发回环。

---

### 3.3 `dead-drop`：基于 `clip-write` 的个人盲投递箱（方向 4）

- **基本标识与运行时**：`id = "dead-drop"`，`runtime = "exec"`，`mode = "worker"`，`entry = { launcher = "python", script = "main.py" }`，`timeout_ms = 10000`，`tier2_capable = false`，`slots = ["command", "inspector", "reactor"]`。
- **最小权限 `scopes`**：`["block:read", "block:insert", "clip:read", "clip:write"]`（无 `block:write`，不修改既有块）。
- **`options` 配置表**：

  | `key` | `kind` | 默认值 | 约束与用途 |
  | --- | --- | --- | --- |
  | `target_buffer` | `string` | `"drops"` | 接收到的投递告警自动归档的目标 Buffer |
  | `drop_prefix` | `string` | `"[drop]"` | 简易纯文本投递识别前缀（除标准 `mynote-drop/v1` JSON 外兼容） |
  | `max_drops_per_min` | `number` | `10` | 整数 `1..=60`；`send-drop` 本地 60 秒滑动窗口发送上限，防刷爆云端剪贴板队列 |
  | `default_sender` | `string` | `""` | 发送信封默认 `sender` 标签 |

- **`contributes` 注册表**：
  - `commands`：
    - `send-drop`（`title = "Send E2EE Dead-Drop Envelope"`，`languages = ["text", "json", "markdown"]`）
    - `render-drop-client`（`title = "Render Standalone clip-write Client Snippet"`，`languages = ["text", "markdown"]`）
  - `inspectors`：
    - `inspect-drop`（`title = "Inspect Dead-Drop Envelope"`，`languages = ["json", "text"]`）
  - `reactors`：
    - `on-drop-received`（`events = ["clip.received"]`）
- **输入 / 输出精确行为**：
  1. `send-drop`：读取 `<data_dir>/plugin_state/dead-drop.json` 中最近 `60,000 ms` 内的发送时间戳列表；若条数已达 `max_drops_per_min`（默认 `10`），拒绝推送并返回非零错误（宿主映射为 `PLUGIN_RESOURCE_EXCEEDED` / `PLUGIN_EXECUTION_FAILED` 退出码 `7`），防止失控循环挤出云端剪贴板滚动队列（`primary` `1,000` 条 / 受邀空间 `500` 条）。未超限时将输入封装为 `{"schema": "mynote-drop/v1", "sender": "...", "severity": "info|warn|critical", "title": "...", "created_at_ms": ..., "body": "..."}`，通过 `MYNOTE_BIN clip push --stdin --json` 推送，原子更新限流状态后返回 `PluginResult::Toast { level: ToastLevel::Success, message }`。
  2. `render-drop-client`：返回 `DeclarativeView::Code { lang: "python", code }`，提供一份使用占位符 `<CLIP_WRITE_TOKEN>` 与 `<CLIP_KEY_B64>`（绝不读取或回显本机真实凭据）的自包含外部投递脚本模板，内置本地频率护栏并说明配合 `mynote device add --name vps-drop --scope clip-write` 使用。
  3. `inspect-drop`：解析 `"mynote-drop/v1"` JSON 或带 `drop_prefix` 的文本，返回 `DeclarativeView::Kv { items }` 展示 `sender`、`severity`、`title`、`created_at` 与正文字节数。
  4. `on-drop-received`（`reactor`）：处理 `clip.received` 事件（仅 `kind == "text"`）。先检查 `text_preview` 是否含 `"mynote-drop/v1"` 或以 `drop_prefix`（默认 `"[drop]"`）开头，不匹配立即返回 `PluginResult::Noop`。匹配后检查 `<data_dir>/plugin_state/dead-drop.json` 中的有界集合 `processed_clip_ids`（保留最近 `2,000` 条）：若 `clip_id` 已存在则幂等返回 `PluginResult::Noop`。当 `has_blob == true` 或预览被截断时，调用 `MYNOTE_BIN clip pull <clip_id> --raw` 获取完整文本（不传 `--apply`，不污染桌面系统剪贴板）；格式化为结构化 Markdown 告警卡片，原子记录 `clip_id` 后返回 `PluginResult::InsertBlock { buffer: Some(target_buffer), after_block_id: None, lang: "markdown", content }`。
- **强制安全与故障护栏**：
  - 接收端把外部 `clip-write` 投递内容严格视为不可信纯文本（Markdown 渲染时经主前端 `DOMPurify` 白名单净化且禁外链图片，`SEC-06` / `SEC-10`），零命令执行、零系统剪贴板覆写。
  - 状态文件 `<data_dir>/plugin_state/dead-drop.json` 采用同目录临时文件写入加原子重命名（Unix `0600` / Windows 当前用户专属 ACL），进程崩溃重启后严格保持 `clip_id` 幂等不重插。

---

### 3.4 `oplog-timeline`：OpLog 排障黑匣子与双机切换现场恢复（方向 6）

- **基本标识与运行时**：`id = "oplog-timeline"`，`runtime = "exec"`，`mode = "oneshot"`，`entry = { launcher = "python", script = "main.py" }`，`timeout_ms = 10000`，`tier2_capable = false`，`slots = ["command", "inspector"]`。
- **最小权限 `scopes`**：`["block:read", "block:insert"]`（无 `block:write`、无 `clip:write`）。
- **`options` 配置表**：

  | `key` | `kind` | 默认值 | 约束与用途 |
  | --- | --- | --- | --- |
  | `since_hours` | `number` | `2` | 范围 `0.1..=720`；默认聚合回溯窗口（小时） |
  | `other_device_only` | `boolean` | `false` | 为 `true` 时仅汇总 `device_id != 本机 device_id` 的跨设备变更 |
  | `target_buffer` | `string` | `"postmortem"` | `export-postmortem` 写入复盘草稿的目标 Buffer |
  | `max_blocks` | `number` | `30` | 整数 `1..=200`；单次扫描最近活跃/回收站块的数量上限 |

- **`contributes` 注册表**：
  - `commands`：
    - `context-handoff`（`title = "Context Handoff Digest (Recent Cross-Device Activity)"`，`languages = []`）
    - `preview-timeline`（`title = "Preview OpLog Session Timeline"`，`languages = []`）
    - `export-postmortem`（`title = "Export OpLog Postmortem Draft"`，`languages = []`）
  - `inspectors`：
    - `preview-timeline`（`title = "Inspect Block Session Timeline"`，`languages = ["text", "markdown", "json", "sql", "rust", "python"]`）
- **输入 / 输出精确行为**：
  1. **纯 `MYNOTE_BIN` 只读数据源纪律**：插件**严禁直接打开 `<data_dir>/mynote.db`**（尤其严禁以任何读写模式打开 SQLite），仅通过 `MYNOTE_BIN` 调用只读 JSON 命令获取数据：`buf ls --json`、`ls --limit <max_blocks> --json`、`trash ls --json`、`block get <id> --json`、`block history <id> --limit 50 --json`；仅当 `MYNOTE_EXEC_SCOPES` 包含 `clip_read`（用户显式在清单扩展 `"clip:read"`）时才额外调用 `clip history --limit 10 --json`，默认最小权限下自动跳过剪贴板段而不触发越权报错。本机设备标识优先取 `args.local_device_id` 或宿主注入的 `MYNOTE_DEVICE_ID`。
  2. **5 分钟（`300,000 ms`）会话窗口去噪聚合**：对时间窗口 `created_at_ms >= now_ms - since_hours * 3_600_000` 内的历史条目，按同一 `(block_id, device_id, actor)` 排序；凡相邻两次操作时间间隔 $\Delta t \le 300,000\text{ ms}$（5 分钟）的连续 `CREATE` / `UPDATE` 折叠为单个「编辑会话」，仅输出会话起止 UTC 时间、操作计数 `op_count`、所属 Buffer、`device_id`、`actor` 与最新可读首行摘要，消除 500 ms 打字防抖产生的流水账噪音。
  3. **碎纸空洞与加锁块严格脱敏**：
     - 遇到历史记录 `shredded == true` 或 `content_available == false` 时，不中断、不报错，统一渲染为 `[shredded version]` 元数据占位节点；
     - 遇到块或历史版本 `is_locked == true` 时，**严禁输出任何正文预览**，统一脱敏渲染为 `[LOCKED BLOCK: <public_hint>]`（`public_hint` 为空时渲染为 `[LOCKED BLOCK: none]`）。
  4. **返回契约**：`context-handoff`（聚焦最近跨端活跃 Top 块与多叶子冲突提醒）与 `preview-timeline`（完整按时间聚类复盘视图）均返回只读 `PluginResult::View { title, view: DeclarativeView::Markdown { markdown } }`；`export-postmortem` 生成结构化事故复盘 Markdown 模板并返回 `PluginResult::InsertBlock { buffer: Some(target_buffer), after_block_id: None, lang: "markdown", content }`（落入 `"postmortem"` Buffer）。
- **强制安全与故障护栏**：
  - 零 SQLite 直连，100% 遵守单写入方与只读 CLI 脱敏边界；加锁块零明文泄露，碎纸版本零异常崩溃。

---

### 3.5 `clip-inbox`：移动端捕获 → 常驻桌面自动分拣收件箱（方向 7）

- **基本标识与运行时**：`id = "clip-inbox"`，`runtime = "exec"`，`mode = "worker"`，`entry = { launcher = "python", script = "main.py" }`，`timeout_ms = 10000`，`tier2_capable = false`，`slots = ["command", "reactor"]`。
- **最小权限 `scopes`**：`["clip:read", "block:insert"]`（无 `block:read`、无 `block:write`、无 `clip:write`）。
- **`options` 配置表**：

  | `key` | `kind` | 默认值 | 约束与用途 |
  | --- | --- | --- | --- |
  | `auto_promote` | `boolean` | `false` | **默认关闭（显式 opt-in）**；仅建议在单台 24×7 常驻桌面主机开启自动后台分拣 |
  | `inbox_buffer` | `string` | `"inbox"` | 提升后的正式笔记块写入目标 Buffer（按 §2.2 自动创建） |
  | `match_prefix` | `string` | `"@inbox"` | 大小写不敏感的触发前缀（剥离前缀与紧随空白后落库；设为空串则匹配全部过筛文本剪贴板） |
  | `source_device_filter` | `string` | `""` | 逗号分隔的允许源 `device_id` 列表；为空时不按源设备过滤 |

- **`contributes` 注册表**：
  - `commands`：
    - `triage-latest`（`title = "Triage Matching Clips into Inbox Buffer"`，`languages = []`）
  - `reactors`：
    - `on-clip-received`（`events = ["clip.received"]`）
- **输入 / 输出精确行为**：
  1. `on-clip-received`（`reactor`）：当 `auto_promote == false` 或 `event.payload.kind != "text"` 时立即返回 `PluginResult::Noop`。若 `source_device_filter` 非空且 `event.payload.device_id` 不在集合内，返回 `PluginResult::Noop`。查询 `<data_dir>/plugin_state/clip-inbox.json` 中的持久化有界集合 `promoted_clip_ids`（保留最近 `5,000` 条）：若 `clip_id` 已记录则幂等返回 `PluginResult::Noop`。当 `has_blob == true` 或预览可能截断时，经 `MYNOTE_BIN clip pull <clip_id> --raw` 拉取完整文本；校验匹配 `match_prefix`（默认 `"@inbox"`），剥离前缀后若正文为空则返回 `PluginResult::Noop`。执行确定性语言自动嗅探（合法 JSON 对象/数组 → `"json"`，Markdown 标题/列表/代码围栏或纯 `http(s)://` 链接 → `"markdown"`，`SELECT`/`INSERT`/`UPDATE`/`WITH` 起始 → `"sql"`，其余 → `"text"`），先将 `clip_id` 原子持久化写入 `clip-inbox.json`，再返回 `PluginResult::InsertBlock { buffer: Some(inbox_buffer), after_block_id: None, lang, content }`。
  2. `triage-latest`（`command`）：供未开启 `auto_promote` 的桌面按需手动触发。调用 `MYNOTE_BIN clip history --kind text --limit 50 --json`，筛选未在 `promoted_clip_ids` 中且满足 `match_prefix` 与 `source_device_filter` 的条目：若命中 `0` 条，返回 `PluginResult::Toast { level: ToastLevel::Info, message }`；若仅命中 `1` 条，先将 `clip_id` 原子持久化写入 `clip-inbox.json`，再返回 `PluginResult::InsertBlock { buffer: Some(inbox_buffer), after_block_id: None, lang, content }`（`inbox_buffer` 不存在时按 §2.2 自动新建）；若命中 `>= 2` 条，按序逐条调用 `MYNOTE_BIN add --buf <inbox_buffer> --lang <lang> --idempotency-key clip-inbox:<clip_id> --json`（经 `stdin` 传入剥离前缀后的正文；冷启动 `<inbox_buffer>` 默认 `"inbox"` 尚未存在时，首条 `MYNOTE_BIN add` 凭子进程 `MYNOTE_EXEC_PLUGIN_ID` + `ExecScope::BlockInsert` 按 §2.2 原子创建该命名 Buffer，后续条目直接追加至同一 Buffer）并在每条成功后持久化记录 `clip_id`，全部完成后返回 `PluginResult::Toast { level: ToastLevel::Success, message }`。
- **强制安全与故障护栏**：
  - **严格守住 D1′**：手机端令牌保持 `clip-write` 或 `read+clip`，对笔记 `/v1/sync/push` 仍为 `403`；笔记块创建完全由受信任桌面单写入方完成（`actor = "plugin:clip-inbox"`），每次新建块均由本机 `mynote-core` 生成独立随机 `block_id`、`op_id` 与 `key_id`（严禁跨机共享确定性 `key_id`/`op_id` 导致云端 `409 INTEGRITY_ERROR`）。
  - **云端剪贴板 TTL 诚实披露**：插件说明与选项描述必须明示云端剪贴板留存上界：运营者 `primary` 空间为 **`30 天 TTL / 1,000 条`**（D8′），M6 受邀空间默认为 **`14 天 TTL / 500 条`**（D11）。若所有桌面连续关机离线超过对应空间云端 TTL，未拉取的剪贴板条目将被云端按期清理；本插件仅针对配备常驻或定期在线桌面的工作流提供自动归档，不承诺无桌面在线时的永久移动端写入。

---

### 3.6 `micro-handoff`：跨平台 E2EE 瞬时微接力（方向 8）

- **基本标识与运行时**：`id = "micro-handoff"`，`runtime = "exec"`，`mode = "worker"`，`entry = { launcher = "python", script = "main.py" }`，`timeout_ms = 5000`，`tier2_capable = false`，`slots = ["command", "reactor"]`。
- **最小权限 `scopes`**：`["block:read", "clip:read", "clip:write"]`（无 `block:write`、无 `block:insert`）。
- **`options` 配置表**：

  | `key` | `kind` | 默认值 | 约束与用途 |
  | --- | --- | --- | --- |
  | `desktop_notify` | `boolean` | `false` | 默认关闭；显式置 `true` 时在接收桌面发出零 Shell 插值的 OS 被动通知 |
  | `sender_label` | `string` | `""` | 发送接力信封时附带的来源设备可读标签 |

- **`contributes` 注册表**：
  - `commands`：
    - `send-handoff`（`title = "Send Ephemeral Handoff to Online Desktops"`，`languages = ["text", "markdown", "json"]`）
  - `reactors`：
    - `on-ephemeral-handoff`（`events = ["clip.ephemeral"]`）
- **输入 / 输出精确行为**：
  1. `send-handoff`：读取输入文本（或 `args.url` / `args.message`）。若载荷为 URL 或显式传入 `args.url`，先执行严格 `http://` / `https://` Scheme 校验（非法 Scheme 直接拒绝并返回 `PLUGIN_EXECUTION_FAILED` 退出码 `7`）；构造 `{"schema": "mynote-handoff/v1", "kind": "url|note", "title": "...", "url": "https://..."|null, "message": "...", "sender": "...", "created_at_ms": ...}`（总体积 `<= 256 KiB`），调用 `MYNOTE_BIN clip push --ephemeral --stdin --json` 经纯内存 WebSocket 直推在线 `read-write` 桌面（`0` 次 DO SQLite 写入、`0` 次 R2 写入；无在线桌面时原样返回退出码 `6` `NO_ONLINE_DESKTOP`，绝不降级写持久库），成功返回 `PluginResult::Toast { level: ToastLevel::Success, message }`。
  2. `on-ephemeral-handoff`（`reactor`）：接收 `clip.ephemeral` 事件。仅当 `event.payload.text` 为合法 `"mynote-handoff/v1"` JSON 对象时处理；普通 `--ephemeral` 敏感凭据空投不含该 `schema`，插件必须立即返回 `PluginResult::Noop` 且零写入本地文件、零通知回显。对匹配信封：
     - 若 `kind == "url"` 或含非空 `url` 字段，使用 `urllib.parse.urlsplit` 强制校验 `scheme in ("http", "https")` 且 `netloc` 非空且不含控制字符/空白；任何其他 Scheme 一律拒绝并丢弃；
     - 剥离 `title`、`message`、`sender`、`url` 中全部 ASCII 控制字符（`0x00..=0x1F`、`0x7F`）与 Unicode 双向覆盖控制符（`U+202A..=U+202E`、`U+2066..=U+2069`），截断标题 `<= 80` 字符、正文 `<= 240` 字符；
     - 当 `desktop_notify == true` 时，仅通过无 Shell 解析的参数列表发送纯文本被动通知（Linux 直接调用 `["notify-send", "--app-name=mynote", "--", safe_title, safe_body]`；macOS 调用 `["/usr/bin/osascript", "-l", "JavaScript", "-e", "const app = Application.currentApplication(); app.includeStandardAdditions = true; const a = $.NSProcessInfo.processInfo.arguments; app.displayNotification(ObjC.unwrap(a.objectAtIndex(6)), { withTitle: ObjC.unwrap(a.objectAtIndex(5)) });", safe_title, safe_body]`，其中 `NSProcessInfo` 参数槽 `[0..=4]` 依次为 `/usr/bin/osascript`、`-l`、`JavaScript`、`-e` 与脚本源码，`[5]` 为 `safe_title`，`[6]` 为 `safe_body`，使不可信文本仅经参数槽读取而绝不进入源码拼接；Windows 不调外部命令行，仅走宿主 `Toast`；通知工具缺失时静默降级不报错）；
     - 返回 `PluginResult::Toast { level: ToastLevel::Info, message }` 供桌面 UI 展示。
- **强制安全与故障护栏（硬防 RCE 边界）**：
  - **零命令执行、零自动打开外部程序**：由于半可信 `clip-write` 令牌同样拥有调用 `POST /v1/clip { ephemeral: true }` 的权限，`micro-handoff` **在任何配置下均严禁执行远端命令，严禁调用 `open`、`xdg-open`、`ShellExecuteW`、`cmd.exe` 或 `webbrowser.open` 自动打开任何 URL 或本地文件**。
  - **严格 `http://` / `https://` 白名单**：硬拒绝 `javascript:`、`data:`、`vbscript:`、`file://`、`ssh://`、`smb://`、`ms-msdt:` 等一切非 HTTP(S) URI Scheme。

---

### 3.7 `html-capsule`：离线单文件技术简报与零服务端密码密囊（方向 9）

- **基本标识与运行时**：`id = "html-capsule"`，`runtime = "exec"`，`mode = "oneshot"`，`entry = { launcher = "python", script = "main.py" }`，`timeout_ms = 15000`，`tier2_capable = false`（未解锁 Tier 2 块由 Daemon 硬拒 `423 BLOCK_LOCKED`），`slots = ["command", "inspector"]`。
- **最小权限 `scopes`**：`["block:read"]`（零写块权限、零剪贴板权限）。
- **`options` 配置表**：

  | `key` | `kind` | 默认值 | 约束与用途 |
  | --- | --- | --- | --- |
  | `output_dir` | `string` | `""` | 可选默认导出目录（禁止指向 `MYNOTE_DATA_DIR` 内部）；为空且未传 `--arg out=...` 时返回 `View::Code` |
  | `theme` | `string` | `"auto"` | `"auto"` / `"light"` / `"dark"`；内联深浅色主题 CSS 变量 |
  | `include_shred_banner` | `boolean` | `true` | 是否渲染「导出文件已脱离约 37 天加密碎纸边界」提示横幅 |
  | `passphrase` | `secret` | *(无默认)* | 存 OS 凭据库；`export-capsule` 使用的加密口令（可由单次 `args.passphrase` 覆盖，硬拒空口令） |
  | `pbkdf2_iterations` | `number` | `600000` | 整数 `600000..=2000000`；`PBKDF2-HMAC-SHA256` 迭代次数（硬下限 `600,000`） |

- **`contributes` 注册表**：
  - `commands`：
    - `export-html`（`title = "Export Self-Contained Offline HTML"`，`languages = ["markdown", "text", "json", "sql"]`）
    - `export-capsule`（`title = "Export Encrypted WebCrypto HTML Capsule"`，`languages = ["markdown", "text", "json", "sql"]`）
  - `inspectors`：
    - `preview-html`（`title = "Preview Self-Contained HTML Source"`，`languages = ["markdown", "text"]`）
- **输入 / 输出精确行为**：
  1. `preview-html` & `export-html`（零外链离线简报管线）：
     - 先对输入全文执行严格 HTML 转义（`&`、`<`、`>`、`"`、`'` 全部实体化，原始 HTML 标签、内联 `<script>`、`<svg onload>` 与事件属性 100% 退化为纯文本字面量），再在已转义文本上解析 GFM 标题、段落、无序/有序列表、任务清单、围栏代码块与表格（链接仅放行 `http://`、`https://`、`mailto:` 并附加 `rel="noopener noreferrer"`；外链图片语法仅渲染为安全文本链接而不生成自动发起网络请求的 `<img src="https://...">`）；
     - 注入完整内联深浅色 CSS 变量（系统无网络字体栈、打印友好排版）、顶部约 37 天加密碎纸脱管提示横幅，以及页面自身强 CSP `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'">`（整份 HTML 包含 `0` 个外部 `http://` / `https://` 资源加载引用 `[保证]`）；
     - `preview-html`（或未指定 `args.out` 且 `output_dir == ""` 时的 `export-html`）返回 `DeclarativeView::Code { lang: "html", code }`；指定了合法输出路径（拒绝 `..` 未规范化逃逸及任何位于 `MYNOTE_DATA_DIR` 内的目标路径）时，以 `0600`（Windows 当前用户专属 ACL）写出 `.html` 文件并返回 `PluginResult::Toast { level: ToastLevel::Success, message }`。
  2. `export-capsule`（零服务端、零 WASM 单文件 WebCrypto 密码密囊）：
     - 读取合并后的 `passphrase`：若未配置或去除首尾空白后为空串，立即报错拒绝执行（映射为 `PLUGIN_EXECUTION_FAILED` 退出码 `7`，绝不生成空口令密囊）；`pbkdf2_iterations` 小于 `600,000` 时强制抬升或拒绝；
     - 先按 `export-html` 管线生成已净化的内层完整 HTML UTF-8 明文字节；
     - 调用 OS CSPRNG（`os.urandom`）生成全新 `16 B` 随机 `salt` 与 `12 B` 随机 `iv`；
     - 调用 Python 标准库 `hashlib.pbkdf2_hmac("sha256", passphrase.encode("utf-8"), salt, iterations, dklen=32)` 派生 `256-bit` 密钥；
     - 使用**模块启动时强制通过 NIST SP 800-38D 官方标准测试向量（KAT）双向自检**的 `AES-256-GCM` 实现（绑定固定 AAD `"mynote-html-capsule:v1"`）加密内层 HTML，产出 `ciphertext || tag (16B)`；
     - 生成单文件自解密 `.html` 密囊（零外部脚本、零 WASM 体积负担）：内置口令输入框与原生浏览器 WebCrypto 解密脚本（`window.crypto.subtle.importKey("raw")` → `deriveKey({ name: "PBKDF2", hash: "SHA-256", salt, iterations })` → `decrypt({ name: "AES-GCM", iv, additionalData })`）。解密成功后，通过 `<iframe sandbox="" referrerpolicy="no-referrer">`（**不赋予 `allow-scripts`、不赋予 `allow-same-origin`**）的 `srcdoc` 属性隔离渲染内层 HTML；若收件人运行于禁用 `window.crypto.subtle` 的非安全上下文或受限内置 WebView，界面直接展示清晰环境提示而非静默白屏。
- **强制安全与故障护栏**：
  - **双层防 XSS**：导出期全量 HTML 转义 + 解密期 `<iframe sandbox="">` 无脚本沙盒承载，确保即便密囊载荷被构造恶意文本也达到 `0` 脚本执行、`0` 网络外连。
  - **密码学自检硬门禁**：纯标准库 `AES-256-GCM` 必须在每次加载时校验至少 2 组 NIST SP 800-38D 标准测试向量（含非空 AAD 与认证标签篡改拒绝向量），并在 Playwright Chromium + WebKit `file://` 真机测试中验证与浏览器原生 `crypto.subtle.decrypt` 100% 互通。
  - **碎纸边界诚实告知**：明确提示导出的本地 `.html` / 密囊文件不受 `my-note` 约 37 天云端与多端加密碎纸机制管辖。

---

### 3.8 `query-runner`：受控 HTTP / 只读 SQL 本地调试运行器（方向 10）

- **基本标识与运行时**：`id = "query-runner"`，`runtime = "exec"`，`mode = "worker"`，`entry = { launcher = "python", script = "main.py" }`，`timeout_ms = 15000`，`tier2_capable = false`（Daemon 对加锁 Tier 2 块在子进程拉起前直接返回 `423 BLOCK_LOCKED` 退出码 `5`，`0` 次子进程启动 `[保证]`），`slots = ["command", "inspector"]`。
- **最小权限 `scopes`**：`["block:read", "block:insert"]`（无 `block:write`，执行结果仅作为新块插入在原块下方或以只读表格预览，原请求/SQL 块永不被覆写）。
- **`options` 配置表**：

  | `key` | `kind` | 默认值 | 约束与用途 |
  | --- | --- | --- | --- |
  | `allow_private_network` | `boolean` | `false` | **默认关闭（开启严格 SSRF 保护）**；拦截回环、RFC 1918 私网、链路本地与本地 Daemon 端口 |
  | `http_timeout_sec` | `number` | `10` | 范围 `1..=25`；单次 HTTP 请求连接与读取超时秒数 |
  | `max_response_bytes` | `number` | `262144` | 整数 `1024..=1048576`（默认 `256 KiB`）；响应体最大读取字节上限 |
  | `use_hurl_if_available` | `boolean` | `false` | 显式置 `true` 且 `$PATH` 存在 `hurl` 时可选调用 `hurl`（仍须先通过同一 SSRF URL/IP 校验） |
  | `bearer_token` | `secret` | *(无默认)* | 存 OS 凭据库；请求未自带 `Authorization` 头时可选注入 `Bearer <token>`，响应中强制脱敏 |
  | `sql_db_path` | `string` | `":memory:"` | SQL 目标 SQLite 路径：默认每次调用全新 `:memory:`，外部文件强制只读打开且硬拒 `MYNOTE_DATA_DIR` |
  | `max_sql_rows` | `number` | `200` | 整数 `1..=1000`；单次 SQL 查询最多返回的结果行数 |

- **`contributes` 注册表**：
  - `commands`：
    - `run-http`（`title = "Run HTTP Block & Insert Response Below"`，`languages = ["http", "text"]`）
    - `run-sql`（`title = "Run SQL Block & Insert Markdown Table Below"`，`languages = ["sql"]`）
  - `inspectors`：
    - `inspect-sql`（`title = "Preview SQL Result Table"`，`languages = ["sql"]`）
- **输入 / 输出精确行为**：
  1. `run-http`：
     - 解析块内首个非空非 `#` 注释行 `METHOD <URL>`（`GET` / `POST` / `PUT` / `PATCH` / `DELETE` / `HEAD` / `OPTIONS`）、后续 `Header: Value` 头行及空行后的请求体；仅允许 `http://` 与 `https://` Scheme；
     - **默认 SSRF 硬门禁（`allow_private_network == false`）**：通过 `socket.getaddrinfo` 解析目标主机名的全部 IPv4 / IPv6 地址，凡任一解析结果命中以下范围（或主机名为 `localhost` / `*.localhost`），立即拒绝发起连接并返回 `PLUGIN_EXECUTION_FAILED`（退出码 `7`）：
       - IPv4：回环 `127.0.0.0/8`、未指定 `0.0.0.0/8`、RFC 1918 私网（`10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`）、共享地址空间/Tailscale `100.64.0.0/10`、链路本地与云元数据端点 `169.254.0.0/16`、多播与保留段；
       - IPv6：回环 `::1`、未指定 `::`、链路本地 `fe80::/10`、唯一本地 `fc00::/7`、多播 `ff00::/8`，以及内嵌上述禁用 IPv4 网段的 `::ffff:0:0/96` 映射地址；
     - **禁用自动跟随 HTTP 重定向**：自定义 `urllib.request.HTTPRedirectHandler` 禁止自动跟随 `301`/`302`/`303`/`307`/`308`（直接把状态码与 `Location` 头作为结果返回），彻底封堵「公网域名 `302` 跳转到 `http://localhost:19876`（本地 Daemon）或 `http://169.254.169.254`」的 SSRF 绕过路径；
     - 若 OS 凭据库已配置非空 `bearer_token` 且请求头未显式包含 `Authorization`，自动注入 `Authorization: Bearer <bearer_token>`，并在一切错误提示与输出摘要中强制将凭证串替换为 `[REDACTED]`；
     - 读取至多 `max_response_bytes` 字节（超出时附截断标记），JSON 响应自动美化缩进，顶部冠以 `// HTTP <status> (<elapsed_ms> ms)`（JSON 块用纯 JSON 或标准代码块封装），返回 `PluginResult::InsertBlock { buffer: None, after_block_id: block_id, lang, content }` 插在当前块正下方。
  2. `run-sql` & `inspect-sql`：
     - 当 `sql_db_path == ":memory:"`（默认）时，每次调用新建隔离的 `sqlite3.connect(":memory:")` 连接，允许在单次脚本内建临时表、插入测试行并提取最后一条返回列的语句结果（上限 `max_sql_rows` 行），调用结束立即关闭销毁；
     - 当 `sql_db_path != ":memory:"` 时，执行**主库物理隔离硬门禁**：将 `sql_db_path` 与环境变量 `MYNOTE_DATA_DIR` 均通过 `os.path.realpath` 解析符号链接；凡目标路径位于 `MYNOTE_DATA_DIR` 目录树内、或文件名匹配 `mynote.db` / `mynote.db-wal` / `mynote.db-shm` / `mynote-pre-*` / `pre-join-*`，**无条件硬拒绝**并返回 `PLUGIN_EXECUTION_FAILED`（退出码 `7`）。通过校验的外部 SQLite 文件强制以只读 URI `file:<encoded_path>?mode=ro` 打开，启用 `PRAGMA query_only = ON`，禁用 `enable_load_extension(False)`，并注册 `conn.set_authorizer` **硬拒绝 `SQLITE_ATTACH`（`ATTACH DATABASE`）与写操作码**，防止恶意 SQL 通过 `ATTACH` 迂回挂载 `mynote.db`；
     - `inspect-sql` 返回 `PluginResult::View { title: "SQL Query Result", view: DeclarativeView::Table { columns, rows } }`；`run-sql` 渲染为对齐 GFM 表格并返回 `PluginResult::InsertBlock { buffer: None, after_block_id: block_id, lang: "markdown", content }`。
- **强制安全与故障护栏**：
  - 锁块零子进程（`SEC-10` ②）、默认阻断全部回环/内网/云元数据 SSRF 与 `3xx` 重定向绕过、双重封堵（`realpath` + `SQLITE_ATTACH` authorizer）对 `MYNOTE_DATA_DIR` / `mynote.db` 的任何旁路读取。

---

## 4. 构建、跨平台分发打包与质量门禁

### 4.1 零导入 WASM 插件统一构建与校验（`scripts/build-reference-plugins.sh`）

1. `scripts/build-reference-plugins.sh` 扩展为统一构建并校验全部 3 个官方 Core WASM 3-Export ABI v1 插件：
   - `plugins/calc` → `plugins/calc/calc.wasm`（当前 `39,906 B` `[已测]`）；
   - `plugins/json-inspect` → `plugins/json-inspect/json_inspect.wasm`（当前 `30,755 B` `[已测]`）；
   - `plugins/dev-toolkit` → `plugins/dev-toolkit/dev_toolkit.wasm`（实测 `47,725 B` `[已测]`，目标 `< 50 KiB` `[目标]`）。
2. 构建脚本与 `crates/mynote-cli` 单测共同执行三项硬断言：① 每个 `.wasm` 产物严格 `< 51,200 B`（`50 KiB`）；② `WasmPluginHost::compile_and_verify_zero_import` 通过（`imports == 0`，导出 `memory`、`mynote_abi_version`、`mynote_alloc`、`mynote_invoke`）；③ `mynote_abi_version() == 1`。

### 4.2 跨三平台 Release 归档纯净打包契约（`.github/workflows/release.yml`）

1. Unix 发布包（`mynote-aarch64-apple-darwin.tar.gz`、`mynote-x86_64-unknown-linux-gnu.tar.gz`、`mynote-aarch64-unknown-linux-gnu.tar.gz`）与 Windows 发布包（`mynote-x86_64-pc-windows-msvc.zip`）统一在归档根目录新增 `plugins/` 目录，包含更新后的 `plugins/README.md` 与全部 10 个官方插件运行时子目录（`calc`、`json-inspect`、`dev-toolkit`、`agent-board`、`dead-drop`、`oplog-timeline`、`clip-inbox`、`micro-handoff`、`html-capsule`、`query-runner`）。
2. **纯净运行时产物白名单**：打包脚本仅复制每个插件目录下的 `plugin.toml` 与运行时入口文件（`*.wasm` 或 `*.py`），**严禁打包** `Cargo.toml`、`Cargo.lock`、`src/`、`target/`、`__pycache__/`、`*.pyc` 或临时测试文件。
3. 用户安装任意官方插件只需将 `plugins/<id>` 复制至 `${XDG_CONFIG_HOME:-~/.config}/mynote/plugins/`（macOS / Linux）或 `%LOCALAPPDATA%\mynote\plugins\`（Windows），无需编译环境即可通过 `mynote ext ls` 与桌面 UI `Cmd/Ctrl+K` 发现。

### 4.3 确定性质量门禁矩阵（`evals/` 保持 `0` 改动 `[保证]`）

D12 实现合入前必须通过以下自动化验证门禁：

| 门禁层级 | 覆盖范围与强制负向断言 | 运行平台 |
| --- | --- | --- |
| **Tier 0 架构与预算守卫** | `python3 scripts/check-architecture.py --selftest && python3 scripts/check-architecture.py` 全绿；`cloud-cf/src/` `0 LOC` diff、`web/src/wasm/pkg-pwa/` `0 B` diff、`evals/` `0` 文件改动；`dev_toolkit.wasm` `< 50 KiB` 且零 import | 全平台 |
| **宿主支撑单测与契约测试** | ① 非 `$PATH` 环境下 `MYNOTE_BIN` 自动解析与显式覆盖；② 插件受控块插入（`PluginResult::InsertBlock` 与持有 `MYNOTE_EXEC_PLUGIN_ID` + `ExecScope::BlockInsert` 的子进程 `MYNOTE_BIN add --buf` / `clip promote --buf`）对不存在命名 Buffer 原子自动创建并广播 `buffers_changed`（零重复标签），对不存在 26 位 ULID 仍返 `NOT_FOUND`，`exec` 插件直调 `mynote buf create` 仍返 `PLUGIN_EXECUTION_FAILED`，未带 `MYNOTE_EXEC_PLUGIN_ID` 的普通 `mynote add --buf`（含手工传 `--actor plugin:...`）仍返 `NOT_FOUND`；③ `plugin_options.json` 类型校验、`0600` / Windows 受保护 NTFS DACL、硬拒写入 `secret` 键、OS 凭据库存取清除、`mynote ext config` 与 `/v1/local/plugins/:id/options` 零明文回显及三层合并优先级 | `ubuntu-latest`、`macos-latest`、`windows-latest` |
| **8 个新插件功能与安全边界测试** | ① `dev-toolkit`：递归 JSON 语义 Diff、JWT/Epoch/URL/CIDR/Cron 解析、行尾 `Gutter`、Base64/URL 编解码及非空零字节熔断；② `agent-board`：冷启动未建 `"handoff"` Buffer 时 `init-board` 双块初始化、CAS 抢单/交棒、非 `target_buffer` 事件 100% 忽略、特殊字符零命令执行；③ `dead-drop`：`mynote-drop/v1` 推送、`max_drops_per_min` 限流拒绝、`clip_id` 持久化幂等去重；④ `oplog-timeline`：`context-handoff`（`other_device_only`）、`300,000 ms` 会话聚合、`[shredded version]` 空洞兼容、`[LOCKED BLOCK: <public_hint>]` 脱敏、零 SQLite RW 打开；⑤ `clip-inbox`：`auto_promote = false` 默认静默、冷启动未建 `"inbox"` Buffer 时 `triage-latest` 多条（`>= 2`）批量分拣、开启后 `@inbox` 分拣与 `clip_id` 幂等防重；⑥ `micro-handoff`：拦截 `javascript:` / `file://` / `ssh://` / `data:`、控制字符剥离、零自动打开外部程序、零 Shell 插值及 macOS `osascript` `NSProcessInfo` 参数槽（`[5]=safe_title`、`[6]=safe_body`）映射校验；⑦ `html-capsule`：零外部 CDN URL、HTML 全转义、NIST SP 800-38D KAT 自检、空口令硬拒；⑧ `query-runner`：加锁块 `423 BLOCK_LOCKED` 零子进程、SSRF 拦截 `127.0.0.1` / `::1` / `localhost` / RFC 1918 / `169.254.169.254` 与 `302` 重定向、Bearer 脱敏、`:memory:` SQL、硬拒 `MYNOTE_DATA_DIR` / `mynote.db` 及拦截 `ATTACH DATABASE` | `ubuntu-latest`、`macos-latest`、`windows-latest` |
| **Playwright 真实浏览器 E2E** | ① 解锁态 Tier 2 块在桌面独立 `'self'` Web Worker 执行 `dev_toolkit.wasm`，抓包确认 Daemon HTTP 与磁盘 **0 Tier 2 明文、0 `VKEK`、0 外发请求、0 CSP 违规**；② `file://` 直接打开 `html-capsule` 导出的明文页与加密密囊，验证 **0 网络请求**、正确口令经原生 `window.crypto.subtle` 在 `<iframe sandbox="">` 内精确还原正文、错误口令拒绝解密、OWASP XSS 向量 **0 执行**；③ Daemon 在线挂载 `reactor` 插件时 `"plugin:*"` 事件 **0 回环放大**、恶意输入 **0 RCE / 0 URI 自动拉起** | Chromium + WebKit |
