# GPUI 桌面客户端提案

状态为 Parallel Rollout（阶段 E 并行回退期，已获授权注册 `.ael/system.k` 组件 `ipc_client` 与 `desktop_gpui`）。目标是用原生 GPUI 工作台在 macOS、Windows 和 Linux 全量替代现有桌面 Web 与 macOS Swift 壳，经历完整发布周期观察零回退阻塞后退役桌面端 CodeMirror 构建链与 Daemon 内嵌静态资源。并行回退期内，`mynote open` 默认优先启动 `mynote-desktop` 并保留 `mynote open --web` 显式回退，手机只读 PWA、CLI、云端协议和数据目录保持不变。

## 目标收益与路线取舍

现有 [Swift 壳](../apps/macos/Sources/MyNoteShell/AppDelegate.swift) 采用常驻隐藏窗口，热唤起已达 5–8 ms；现有桌面 Web 切换笔记或滚动出视口后丢失选区与撤销栈，源于 [按块卸载](../web/src/editor.ts) 直接销毁视图而未在内存驻留编辑状态。这两项单独均不足以构成重写理由。

全量迁移必须兑现浏览器渲染引擎无法消除的三项物理收益，并在终局消除双前端维护成本：

- 消除独立 WebContent 渲染进程带来的常驻内存开销。
- 在 macOS、Windows 和 Linux 提供统一的零浏览器依赖原生窗口、快捷键唤起与剪贴板交互。
- 在 1 MiB 长块、1,000 个短块及混合折行场景下保持稳定的输入上屏延迟与滚动帧时间，终局移除桌面端 Web 打包与双栈维护。

保留 WebView 的外壳方案仍无法摆脱浏览器子进程内存与前端编辑器维护；跨语言原生界面方案需额外维护 FFI 边界与保险库内存生命周期。优先采用 [GPUI Kit](https://github.com/longbridge/gpui-kit) 组件体系并通过其重导出的 `gpui` 锁定单一运行时版本，不引入 Zed 应用层。

## 进程与模块边界

已完成阶段 A–D 验证并正式晋升为独立二进制工程 [mynote-desktop](../crates/mynote-desktop/Cargo.toml)（保持独立 `Cargo.lock` 与 `rust-toolchain.toml` 适配 `gpui-kit` 所需的 Rust 2024 Edition，并在根 `Cargo.toml` 的 `[workspace].exclude` 中显式排除，保护无头 CLI 零 GUI 依赖与 CI 工具链独立），同步在 `.ael/system.k` 注册 `component.desktop_gpui` 与 `component.ipc_client` 的所有权及禁止依赖约束。

`mynote-desktop` 永久保持与 `mynote` CLI/Daemon 的双进程物理隔离：禁止将 GUI 合并进 `mynote-cli` 单二进制（保护无头 CLI 零图形依赖与编译体积），禁止直接打开 SQLite 或内嵌 `LocalStore`，防止解锁后的 VKEK 与 Daemon 及 `exec` 插件父进程共享地址空间。无存储依赖的最小 IPC 客户端已抽离至 [mynote-ipc-client](../crates/mynote-ipc-client/src/lib.rs)（仅含 `socket_path_for`、`pipe_name_for`、`ValidatedTicketUrl` 及 `ping`、`open_ticket`），由 `mynote-cli` 与 `mynote-desktop` 共用。

| 模块 | 唯一负责的状态 | 约束 |
| --- | --- | --- |
| 原生应用壳与单实例 | App Bundle / `.desktop` / Win32 GUI 子系统、单实例 IPC 激活、全局热键、菜单栏、无库引导 | 支持聚焦 Dock/启动器直接打开（不依赖 `mynote open`）；空数据目录不自动建 `mynote.db`，仅提示本地初始化/配对/恢复三选一；已有 `mynote.db` 时按需拉起 Daemon |
| 窗口与导航 | 34px 一体化 `TitleBar`、可折叠侧边栏、焦点、36 项动作与 9 层 `Esc` 栈 | 区分关闭隐藏（`orderOut` + 原子锁库）与显式退出 (`⌘Q`)；`⌘K`/`⌘P`/`⌘F`/`⌘\`/`⌘⇧L`/`⌘/` 完整绑定 |
| 文档与工作台状态 | 笔记列表、每块已确认版本、按块防抖队列、冲突、同步与回收站摘要 | `300ms` 常规 / `50ms` 大粘贴 / `3500ms` (`>64 KiB`) 防抖，失焦/切页/隐藏立即冲刷 |
| 编辑器与模态键位 | `EditorPool` LRU（上限 16）、选区、输入法组合、撤销记录、`VimState` | `is_code_language` 控制等宽与行号，散文零位移布局；只读可见块按软折行估算高度并随视口滚动升级 |
| 主题、双语与插件宿主 | Warm Alabaster（浅色） / Obsidian Carbon（深色）、`zh-CN`/`en`、`wasmi`、Markdown/Mermaid | 零网络请求；支持内联位图 `data:image/*`、暗黑重映射 Mermaid 纹理、交互式任务复选框与 6 原语插件结果 |
| 保险库会话与本地传输 | `UnlockedVaultKeys`、单调 `OpId`、Touch ID / 钥匙串凭据、5 分钟空闲自动锁、D13 `426` | 复用 cores Sans-I/O 状态机；锁库同步清零密钥与查找/历史/编辑器可达明文 |

Daemon 继续独占本地持久化、云端同步、系统剪贴板监听以及 Tier 1 `wasmi` / `exec` 插件执行；原生窗口不另起云端同步循环。

## 建立连接、SEC-05 握手与增量同步

1. 经现有 `0600` Unix 域套接字或 Windows Owner-SDDL 命名管道调用 `Ping` 与 `OpenTicket`。Daemon 未运行时展示启动指引与重试入口，禁止自动初始化另一份数据库。
2. 校验票据 URL 的协议、主机（仅限 `localhost`）、端口与路径 `/v1/local/auth/exchange`。HTTP 客户端全局设置 `redirect::Policy::none()`：仅在兑换端点预期接收 `HTTP 303 See Other` 并从 `Set-Cookie` 提取 `mynote_local_session` 保存在内存（无需跟跳 `Location: /` 拉取静态页），其余所有 `/v1/local/*` 接口收到任何 `3xx` 均按重定向拒绝处理。
3. 严格满足 [Daemon SEC-05 中间件](../crates/mynote-cli/src/daemon.rs) 校验：所有请求显式发送 `Host: localhost:<port>`（严禁使用 `127.0.0.1` 或 `[::1]`），所有非 `GET` 请求及 `/v1/local/ws` 握手强制显式携带 `Origin: http://localhost:<port>` 与内存会话 Cookie。日志与错误报告严禁输出票据 URL、Cookie 或块正文。
4. 建立 `/v1/local/ws` 连接后拉取 `/v1/local/bootstrap` 与当前笔记块列表。在线期间直接消费 [Web 本地协议](../web/src/api.ts) 中 `blocks_changed` 与 `buffers_changed` 帧携带的 `upserted` 和 `deleted_ids` 增量载荷，按 `block_id` 与 `head_op_ids` 原地归并，同步消费 `sync_status`（含 `426 CLIENT_UPGRADE_REQUIRED` 版本暂停与 `401 DEVICE_REVOKED` 设备吊销提示）及 `trash_changed`。仅在冷启动、切换未加载笔记、WS 断线重连恢复或 `HEAD_MISMATCH` 复核时拉取全量列表，按连接代次、笔记 ID 与请求序号丢弃过期响应。
5. 本机 Daemon 断线时保留内存草稿并标示「尚未保存到本机」，重连后重拉快照核对版本再恢复提交；会话 `401` 失效时重新经 IPC 取票兑换；云端断网而 Daemon 在线时照常本地落盘。

首版完整复用 `/v1/local/*` REST/WS 接口，保证过渡期与现有 Daemon 零分叉；待桌面 Web 退场后再单独评估是否收敛 localhost HTTP 路由。

## 编辑、并发保存与隐藏原子序

按块维护已确认的 `head_op_ids`、本地单调编辑序号与最多一个在途保存请求。每次请求绑定发送时的编辑序号、不可变文本快照与 `expected_heads`，对齐 [现有保存与冲突状态机](../web/src/app.ts)。

| 事件 | 处理方式 |
| --- | --- |
| 连续输入与输入法组合 | 防抖合并待保存文本；IME 组合期间不提交中间拼音，不触发会打断预编辑的块级或 Vim 快捷键 |
| 保存期间继续输入 | 响应只确认已发送序号；用回包更新后的 `head_op_ids` 继续提交后续脏草稿，禁止用回包覆盖当前编辑器文本 |
| WS 事件先于保存响应 | 若增量帧 `head_op_ids` 已包含本次提交或序号未决，标记待响应核对，禁止把自身写入误判为远端冲突 |
| 收到外部增量变更 | 干净块直接更新快照（若已驻留 `EditorState` 则更新文本并重置该块旧撤销栈）；脏块保留本地基线与草稿并暂停自动提交，远端删除时允许另存为新块 |
| 返回 `HEAD_MISMATCH` | 重读该块最新状态并排展示本地草稿与远端内容；单叶过期由用户确认后基于新 `head_op_ids` 提交，多叶分叉必须走 `/resolve` 接口，禁止自动选叶 |
| 请求超时或结果未知 | 先重读块状态核对是否已落盘，无法确认时保留草稿提示复核；创建、删除与冲突解决均不盲目重放 |
| 切换、隐藏或正常退出 | 切换笔记或隐藏普通脏块时立即触发提交并保留内存模型；正常退出进程前须等待在途请求完成，或由用户明确确认放弃未落盘草稿 |

**隐藏窗口与锁库的四步同步原子序**：当窗口隐藏、系统锁屏、空闲超时或手动锁定触发时，若存在已解锁的受保护脏块，必须在同一次 UI 线程同步事件循环内按序完成：① 收束或取消未决 IME 组合 → ② 趁会话密钥存活，立即同步将该块最新明文封包为 `MNB1`（新建或换钥时含 `MNW1`）密文快照并移交待发队列 → ③ 立即清零会话密钥、释放全部明文模型与预览引用并遮蔽界面 → ④ 后台异步向本机 Daemon 提交已封好的密文。若此时 Daemon 不可达，仅在内存保留这份密文草稿，待重连或重新解锁后核对 `expected_heads` 提交，彻底消除「先锁库清零导致未发草稿丢字」的竞态。

可复现必测用例：输入 A 发出保存，继续输入 B，交替乱序注入 A 的 `blocks_changed` 增量帧与 HTTP 响应，界面始终保持 AB，下一轮保存携带 A 确认后的 `head_op_ids`；并发注入另一端写入 C 时，AB 与 C 均完整可取回。

## 全量工作台能力映射

为实现桌面 Web 零缺口退场，`mynote-desktop` 须覆盖以下全部工作台能力，且在阶段 A 提前验证高风险渲染路径：

- **分块虚拟列表与两级编辑状态**：基于块 ID 与块内偏移维护滚动锚点，估算未挂载块高度并在实测变化后修正锚点，固定正在组合输入或聚焦的编辑器。`gpui-kit` 的 `Entity<EditorState>` 绑定在 GPUI `App` 实体表中，禁止为千块笔记全量实例化；仅对活动块、脏块与最近编辑块保留 LRU 实例以维持局部选区和撤销历史，其余块使用轻量文本元素展示并在聚焦时即时升级。
- **代码高亮、查找与 Vim 模态层**：复用 `gpui-kit` 的 `tree-sitter` / `syntect` 高亮覆盖现有支持语言，提供跨块查找高亮与上下键跨块首尾跳转。因 `gpui-kit` 未内置 Vim 状态机，在编辑器适配层实现可控模态键位（Normal / Insert / Visual 核心动作），确保与 IME 组合严格互斥。
- **安全 Markdown 与离线 Mermaid 渲染**：块级源码/预览/分栏模式对齐现有体验。Markdown 使用 `gpui-kit` 富文本 AST 渲染并拦截一切外部图片或网络请求（对齐 `SEC-06`）。Mermaid 图表（含块预览与插件 `mermaid` 视图）禁止引入 WebView 或联网服务，采用纯 Rust 离线布局与 SVG/光栅管线在客户端内存渲染，锁库时立即卸载对应纹理。
- **双宿主插件与 6 原语声明式界面**：完整渲染 [插件契约](../crates/mynote-core/src/plugin.rs) 定义的 6 类声明式视图（`markdown`、`mermaid`、`diff`、`table`、`kv`、`code`，对齐 [Web 渲染安全约束](../web/src/plugins/renderer.ts)）、行尾 Gutter 胶囊注解、多步 Storyboard 交互及插件配置/系统凭据库密钥表单。Tier 1 插件继续经 Daemon `/v1/local/plugins/:id/invoke` 调用；Tier 2 插件由客户端拉取 `.wasm` 字节后，在客户端独立工作线程内使用零导入 `wasmi` 执行（强制校验 `module.imports().is_empty()`、零宿主函数、燃料上限 `fuel` 与 `<= 16 MiB` 线性内存），严禁降级给 `exec`。
- **物理隔离剪贴板抽屉**：对接 `/v1/local/clip*` 接口，支持文本与位图缩略图分页浏览（严格执行位图 MIME 白名单，拒收 `image/svg+xml`）、搜索过滤、手动推送、写回系统剪贴板、撤销写回、提升为笔记块及监听开关控制。
- **空间、设备、历史与回收站确认门禁**：覆盖单块历史时间线与行内词级 Diff 回滚、回收站恢复与 `pending_confirm` 批量碎纸确认、在线设备列表与吊销、未认领状态下的邀请码建空间、配对码认领及 24 词离线恢复。所有不可逆回收站与设备/空间变更严格走 `prepare` -> 用户显式确认 -> 携带会话绑定 `confirm_nonce` 调用 `commit` 的两阶段协议。

## 保险库准入、会话下沉与内存边界

阶段 A/B 期间受保护块仅显示锁定占位，禁止编辑、预览或触发插件。进入阶段 C 前，先将 [WASM 桥接层](../crates/mynote-wasm/src/lib.rs) 中维护 `MonotonicUlidGen` 与 F-01 `op_id` 预绑定 AAD 的会话编排下沉至 [Rust 核心保险库](../crates/mynote-core/src/vault.rs)（由调用方注入时间戳与随机数切片以满足 `ARCH-02` Sans-I/O 门禁），令 `mynote-wasm` 与 `mynote-desktop` 共用同一份状态机并完成双向向量兼容测试，严禁在桌面端重复手写信封组装。

Tier 2 协议与隔离红线：

- **完整密文写路径**：常规同密钥修改先由 `BlockDto` 的 `mnw1_b64` 解包 BDEK，仅提交 `expected_heads`、`op_id`、`key_id`、`mnb1_b64`；保险库内新建块、普通块上锁（`/lock`）、多叶冲突合并（`/resolve`）、回收站恢复、`blocked-ops` 重加密（`/rekey`）及携带重加密载荷的碎纸确认，均须铸造新 BDEK 并同时提交 `mnw1_b64`。初始化保险库与修改口令在本地生成 MessagePack `VaultHeaderV1` 后经 `PUT /v1/local/vault/header` 提交。加密失败时拒绝变更并保留上一版有效状态。
- **本地内存格式化**：已解锁 Tier 2 块的代码格式化必须在客户端进程内直接调用 [核心格式化原语](../crates/mynote-core/src/format.rs) `format_snippet`，严禁发往 Daemon `/v1/local/format`。
- **密钥物理清零与模型代次解绑**：`UnlockedVaultKeys` 与临时 BDEK 必须在锁库与 `Drop` 时执行 `Zeroize` 物理字节覆写。鉴于 `gpui-kit` 底层的 `ropey::Rope`、`UndoManager` 与字体排版缓存不支持物理字节覆写，明文模型的安全契约对齐 [信任边界](threat-model.md)（同系统用户进程本在信任边界内）：锁库瞬间递增会话代次，立即销毁所有受保护块的 `EditorState`、撤销栈、搜索命中、插件声明式视图与图表纹理，任何迟到的异步解密或插件结果均按旧代次丢弃，确保 UI 与业务状态零明文回填。存在未提交密文草稿时阻止静默退出，提示重试或明确放弃。
- **金丝雀审计**：注入唯一测试标记文本，核验全部 HTTP/WS 报文、本地 SQLite/WAL/FTS5/Markdown 镜像、日志、崩溃报告及锁库后可达业务模型零明文泄漏。系统截图与操作系统剪贴板历史不在清除承诺范围内。

## 分阶段验收、基准与桌面 Web 退场

| 阶段 | 验证范围 | 准入与继续条件 |
| --- | --- | --- |
| A · 核心编辑器与渲染探针 | `spikes/` 独立工程，合成数据，无 Daemon | 两级 `EditorState` 虚拟滚动、中文 IME 候选框定位、跨块导航、撤销保留、Vim 模态原型、禁外链 Markdown 与纯 Rust 离线 Mermaid 探针全部跑通；内存与帧耗时优于同机 Swift 壳基线 |
| B · 普通笔记与增量同步 | 隔离 Daemon，Web 与 GPUI 双端并发编辑，注入断连与回包乱序 | SEC-05 `303` 兑换与 `Origin` 校验通过，WS 增量归并无重拉风暴，并发保存、多叶 `/resolve` 与退出保护零静默丢字或误覆盖 |
| C · 保险库与 Tier 2 插件 | `VaultSession` 下沉共用，跨端解锁、隐藏锁库原子序、失败注入、独立线程 `wasmi` | 隐藏窗口四步原子序零丢字，金丝雀审计全链路零越界明文，旧代次异步结果零回填，Tier 2 插件燃料与 16 MiB 内存熔断生效 |
| D · 全工作台与三平台交付 | 剪贴板抽屉、历史 Diff、回收站/设备/空间 `confirm_nonce` 流；macOS、Windows、Linux 安装升级与唤起 | 与桌面 Web 功能逐项对齐；各平台独立验收窗口唤起、剪贴板监听协同与退出保护（Wayland 无全局热键环境保留显式唤起命令与托盘/启动器入口） |
| E · 默认入口切换与 Web 退场 | 切换 `mynote open` 默认启动 `mynote-desktop`，经历完整版本周期观察后清理旧桌面前端 | 获显式授权更新 `.ael/system.k`；退场窗口期零回退阻塞后退役旧桌面 Web 与 Swift 壳 |

基准测试方法：在阶段 A 与阶段 B 同机同负载对比发布构建的 Swift 壳（或 Windows/Linux 本地浏览器工作台）与 GPUI，分开记录 Daemon 已运行和冷启动两种情况。固定窗口尺寸、字号、刷新率与同步静默状态，覆盖空笔记、1,000 个短块、单个 1 MiB 长块及混合折行四组语料，采集热唤起至首个可输入帧（对标 Swift 壳 5–8 ms 基线，严禁明显退化）、按键至像素更新延迟、60/120 Hz 滚动帧时间 P95/P99，以及峰值与稳态内存（Web 对照组须计入 `WebKit WebContent` 或浏览器渲染子进程，共享 Daemon 单列）。每项报告样本数、硬件平台、提交哈希与原始分布。任何静默丢字、误覆盖或锁后明文回填一票否决。

切换与退场执行纪律：

1. **并行回退期**：`mynote open` 切换至 `mynote-desktop` 的首个正式版本保留 `mynote open --web` 显式回退入口。回退前确认活动草稿已落盘，关闭原生窗口即可无缝切回 Web，不迁移数据库、不重置设备凭据、不改动云端状态。
2. **桌面 Web 正式退场**：全三端稳定运行至少一个发布周期且无未决功能缺口后，单独提交架构变更并获授权更新 `.ael/system.k`（注册 `mynote-desktop` 组件并更新 `daemon_zero_tier2_plaintext` 作用域），同步删除 `apps/macos` Swift 壳、`desktop_web`、`plugin_worker_sandbox`、`web/package.json` 中的 `@codemirror/*` 依赖及 Daemon 中的 `EmbeddedWebAssets`（`rust-embed`）。
3. **只读 PWA 保护红线**：清理桌面 Web 时必须保持 `mobile_pwa` 与 `web_shared`（只读 Markdown/Pele 消毒渲染、位图辅助与主题词条）100% 完好且包体积零增长，由 `scripts/check-architecture.py` 与 PWA 契约测试持续守卫。
