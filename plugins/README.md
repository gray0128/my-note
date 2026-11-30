# Official plugins

This directory holds the 10 official `my-note` plugins specified in `docs/official-plugins-spec.md`. Release archives include clean runtime copies (`plugin.toml` plus `.wasm` or `.py` entry files) and never enable plugins automatically.

## Zero-import WASM plugins

Each WASM plugin compiles to `wasm32-unknown-unknown` under `50 KiB`, exports the Core WASM 3-Export ABI v1 (`docs/data-structures.md` §2.3) with `module.imports().is_empty()`, runs in `wasmi` on Tier 1 blocks, and runs inside an isolated `'self'` Web Worker on unlocked Tier 2 Vault blocks:

- `calc` (`39,906 B` `[measured]`): Evaluates scratchpad math expressions (`eval-gutter`, `eval-table`, `eval-replace`).
- `json-inspect` (`30,755 B` `[measured]`): Sorts RFC 8259 JSON keys canonically, formats JSONL, flattens KV paths, and renders object arrays as tables (`canonical-json`, `inspect-kv`, `inspect-table`).
- `dev-toolkit` (`47,725 B` `[measured]`): Computes recursive JSON and text semantic diffs, inspects JWTs, Unix epochs, URLs, IPv4 CIDRs, and 5-field cron expressions, emits inline gutter hints, and encodes or decodes Base64 and URL strings (`semantic-diff`, `inspect-tokens`, `inline-hints`, `base64-encode`, `base64-decode`, `url-encode`, `url-decode`).

## Cross-platform Python exec plugins

Each `exec` plugin uses the Python 3.10+ standard library only (`entry = { launcher = "python", script = "main.py" }`). Daemon and CLI refuse `exec` plugins on locked Tier 2 Vault blocks (`423 BLOCK_LOCKED`, exit code `5`, `0` child spawns). Install only `exec` plugins that you wrote, reviewed, or trust (`docs/threat-model.md` §10.2):

- `agent-board` (`worker`): Coordinates cross-device E2EE agent task handoffs (`mynote-agent-board/v1`) with optimistic-lock `claim-task` and `handoff-task`, Mermaid and KV inspection, and `"handoff"`-isolated `on-board-saved` alerts (`init-board`, `claim-task`, `handoff-task`, `inspect-board`, `inspect-board-kv`, `on-board-saved`).
- `dead-drop` (`worker`): Sends and archives E2EE blind dead-drop alerts (`mynote-drop/v1`) over `clip-write` tokens with a 60-second sliding send cap, a zero-secret client template, and persistent `clip_id` deduplication into `"drops"` (`send-drop`, `render-drop-client`, `inspect-drop`, `on-drop-received`).
- `oplog-timeline` (`oneshot`): Folds read-only `MYNOTE_BIN` OpLog history into 5-minute editing sessions, filters cross-device handoffs, redacts shredded and locked blocks, and exports `"postmortem"` drafts (`context-handoff`, `preview-timeline`, `export-postmortem`).
- `clip-inbox` (`worker`): Promotes `@inbox` text clips into `"inbox"` note blocks via manual `triage-latest` or opt-in `auto_promote = true`, with language detection and persistent `clip_id` deduplication (`triage-latest`, `on-clip-received`). Cloud clipboard retention is bounded (`30d / 1,000` items on primary spaces, `14d / 500` items on invited spaces).
- `micro-handoff` (`worker`): Relays zero-database `--ephemeral` WebSocket handoffs (`mynote-handoff/v1`) to online desktops with strict `http://` and `https://` validation, control and bidi character stripping, optional passive OS notifications, and zero auto-open or shell execution (`send-handoff`, `on-ephemeral-handoff`).
- `html-capsule` (`oneshot`): Exports zero-CDN escaped GFM HTML briefs and `PBKDF2-HMAC-SHA256` (`600,000` iterations) + `AES-256-GCM` self-decrypting WebCrypto HTML capsules rendered inside `<iframe sandbox="">` (`export-html`, `export-capsule`, `preview-html`).
- `query-runner` (`worker`): Runs Tier 1 HTTP blocks and read-only SQLite queries (`:memory:` by default) with private and loopback SSRF blocking, `3xx` redirect suppression, Bearer token redaction, and `MYNOTE_DATA_DIR` / `SQLITE_ATTACH` isolation (`run-http`, `run-sql`, `inspect-sql`).

## Install locally

Copy the plugin directories you want into `${XDG_CONFIG_HOME:-~/.config}/mynote/plugins/` on macOS or Linux, or `%LOCALAPPDATA%\mynote\plugins\` on Windows:

```bash
mkdir -p ~/.config/mynote/plugins
cp -R plugins/calc plugins/json-inspect plugins/dev-toolkit ~/.config/mynote/plugins/
mynote ext ls
```

On Windows PowerShell:

```powershell
New-Item -ItemType Directory -Path "$env:LOCALAPPDATA\mynote\plugins" -Force | Out-Null
Copy-Item -Recurse -Force .\plugins\calc, .\plugins\json-inspect, .\plugins\dev-toolkit "$env:LOCALAPPDATA\mynote\plugins\"
mynote ext ls
```

## Configure options and secrets

Use `mynote ext config` to set non-secret options in `<data_dir>/plugin_options.json` and store `secret` options in the OS credential store without plaintext echo:

```bash
mynote ext config clip-inbox --set auto_promote=true
mynote ext config html-capsule --set-secret passphrase
```

## Rebuild WASM modules from source

Run the build script from the repository root (requires `rustup target add wasm32-unknown-unknown`):

```bash
./scripts/build-reference-plugins.sh
```

---

## 官方插件中文速览与典型场景

10 款官方插件均可在桌面端顶栏「插件」面板中查看交互式流程动画、修改配置，或点击「插入并试跑」一键生成示例块体验：

| 插件 ID | 中文名称 | 保险库支持 | 典型使用场景 |
| --- | --- | --- | --- |
| `calc` | 反应式活算纸 | 支持（零导入 WASM） | 云成本分摊、汇率换算与容量估算；执行 `eval-gutter` 在行尾显示可点击复制的结果胶囊 |
| `json-inspect` | JSON 规范化与结构检视 | 支持（零导入 WASM） | 递归字典序排键消除伪冲突、`inspect-kv` 展开深层路径、`inspect-table` 将 JSONL 日志转二维表 |
| `dev-toolkit` | 研发排障与编解码工作台 | 支持（零导入 WASM） | 一键透视日志中的 JWT / Unix 时间戳 / CIDR 子网 / Cron 表达式，或用 `===` 分隔两段乱序配置做语义 Diff |
| `agent-board` | 跨端 Agent 协同看板 | 仅普通块（Python `exec`） | 多台桌面间通过 `expected_heads` 乐观锁认领与交接任务，并用 `inspect-board` 渲染 Mermaid 流转图 |
| `clip-inbox` | 剪贴板灵感分拣收件箱 | 仅普通块（Python `exec`） | 手机端保持只读笔记权限发送 `@inbox ...`，常驻桌面自动去重沉淀为 `inbox` 笔记本正式块 |
| `dead-drop` | 端到端单向盲投递信箱 | 仅普通块（Python `exec`） | 远端定时脚本仅持无解密权的 `clip-write` 令牌单向推送备份/巡检结果，桌面自动归档至 `drops` |
| `html-capsule` | 离线单文件简报与加密密囊 | 仅普通块（Python `exec`） | 导出零 CDN 离线 HTML，或封装为 60 万次 `PBKDF2-HMAC-SHA256` + `AES-256-GCM` 浏览器本地自解密密囊 |
| `micro-handoff` | 跨桌面瞬态微接力 | 仅普通块（Python `exec`） | 经 `--ephemeral` 纯内存通道把临时链接抛给另一台在线桌面，零 SQLite / R2 留痕、零自动打开 |
| `oplog-timeline` | OpLog 变更时间线与换机交接 | 仅普通块（Python `exec`） | 换电脑坐下时运行 `context-handoff`，按 5 分钟窗口汇总最近其他设备改动过的笔记本与块 |
| `query-runner` | 安全 HTTP 与只读 SQL 执行器 | 仅普通块（Python `exec`） | 在笔记块内复现公网 HTTP 请求（默认开启私网 SSRF 拦截），或在隔离 `:memory:` 内存库即时验证 SQL |
