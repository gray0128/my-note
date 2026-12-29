# my-note

离线优先、端到端加密同步的分块笔记。桌面端（macOS / Linux / Windows）支持完整编辑、双宿主插件、加密快照分享（`mynote share`）与本地 stdio MCP（`mynote mcp`，15 个读写工具）；手机端只读笔记并按需解锁保险库，经隔离剪贴板通道与桌面双向同步图文。

## 安装与显式升级

无后台静默自更新；可从 [GitHub Releases](https://github.com/gray0128/my-note/releases/latest) 下载并用 `SHA256SUMS.txt` 校验，或用脚本安装：

- **macOS / Linux**：`curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh`（支持 `--with-macos-app`；macOS 预编译仅 Apple Silicon `arm64`，Intel 需源码构建）。Homebrew：`brew install gray0128/tap/mynote`、`brew install --cask gray0128/tap/mynote-app`。仅手动解压 `.zip` 需跑 `xattr -dr com.apple.quarantine /Applications/MyNote.app`（脚本/Cask 已处理；本地构建见 `apps/macos/build.sh`）。
- **Windows**：将 `mynote*.exe` 放入 `%LOCALAPPDATA%\Programs\mynote\`；守护、升级与回退见 [Windows 运维](deploy/windows/README.md)。
- **版本核验与升级**：`mynote version --json` 查 CLI/守护/中继版本，`mynote upgrade --check --json` 查 `environment.{management,verification_mode}`（均不提前建 `mynote.db`）。直接安装支持 `mynote upgrade` 或桌面「设备与空间管理」二次确认脱离会话升级重启（Homebrew/AUR 走包管理器）。

## 初始化、恢复与常驻守护

先初始化再启守护（禁 iCloud/Dropbox/OneDrive 同步活跃 SQLite 目录，禁向智能体发 24 词）：

1. **建库、接入或恢复**：
   - 纯离线：`mynote buf ls`
   - 自托管主空间首台：`mynote device bootstrap --url <Worker>`
   - 受邀空间首台：`mynote space create <mynote-invite:v1:...>`（输出定位串 `mynote-space:v1:...`；24 词仅空目录首次建库时打印，请离线备份）
   - 加设备/灾难恢复：旧桌面 `mynote device add --name <名> --scope read-write`，新桌面 `mynote device claim`。全设备丢失时空目录执行：主空间 `mynote device bootstrap --url <Worker> [--revoke-existing]` + `mynote keyring unlock`；受邀空间 `mynote space recover --space <定位串>`。
2. **启动守护与界面**：
   - macOS：`launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.mynote.daemon.plist`（`install.sh` 自动替换 `deploy/launchd/com.mynote.daemon.plist` 的 `__HOME__`；Homebrew 用 `brew services start mynote`）
   - Linux：`systemctl --user daemon-reload && systemctl --user enable --now mynote-daemon.service`（模板 `deploy/systemd/mynote-daemon.service`）
   - Windows：运行 `%LOCALAPPDATA%\mynote-task\install-daemon-task.ps1`
   - 打开界面：`/Applications/MyNote.app`、**MyNote** 或 `mynote-desktop`（已建库自动拉起守护）；`mynote open` 需守护已运行。

## 按需查阅

- 发布包内置：[CLI Skill](skill/SKILL.md)、[官方插件](plugins/README.md)、[iOS 快捷指令](deploy/ios-shortcuts/README.md)
- 运维与边界：[Windows 运维](deploy/windows/README.md)、[同步部署与邀请码](cloud-cf/README.md)、[Block Share 部署](cloud-share/README.md)、[信任边界](docs/threat-model.md)、[开发协作路由](AGENTS.md)
