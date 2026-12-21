# my-note

支持离线编辑与端到端加密同步的分块临时笔记（Scratchpad）。桌面端（macOS、Linux、Windows）支持完整编辑与双宿主插件；手机端只读访问笔记并可按需解锁保险库，同时通过物理隔离的剪贴板通道与桌面双向同步图文。

## 安装与显式升级

`mynote` 不内置后台静默自更新。从 [GitHub Releases](https://github.com/gray0128/my-note/releases/latest) 下载对应平台包并用同版本 `SHA256SUMS.txt` 校验，或使用进程外 SHA-256 校验脚本：

- **macOS / Linux**：运行 `curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh`（包内脚本见 `deploy/install.sh`，支持 `--help` 与 `--with-macos-app`；Homebrew 可用 `brew install gray0128/tap/mynote`）。macOS 应用包首次打开前执行 `xattr -dr com.apple.quarantine /Applications/MyNote.app`（本地构建见 `apps/macos/build.sh`）。
- **Windows 10 / 11**：解压 `mynote-x86_64-pc-windows-msvc.zip`，将 `mynote*.exe` 放入 `%LOCALAPPDATA%\Programs\mynote\` 并执行 `powershell -NoProfile -ExecutionPolicy Bypass -File .\deploy\windows\install-daemon-task.ps1`；后续升级执行 `powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\upgrade.ps1"`。
- **版本核验与显式升级**：运行 `mynote version --json` 或 `mynote upgrade --check --json` 查看版本、安装来源与校验模式（未建库时不会提前创建 `mynote.db`）；直接安装目录支持 `mynote upgrade` 或在桌面端「设备与空间管理」经二次确认后脱离会话执行校验升级与重启（Homebrew/AUR 托管安装仍走包管理器）。

## 首次初始化、恢复与常驻守护

先完成本地初始化或云端接入，再启动后台守护进程（严禁用 iCloud / Dropbox / OneDrive 同步活跃 SQLite 目录，严禁向智能体发送 24 词恢复包）：

1. **初始化或接入空间（四选一）**：
   - 纯离线本地使用：`mynote buf ls`
   - 自托管主空间首台桌面：`mynote device bootstrap --url <Worker地址>`
   - 受邀独立空间首台桌面：`mynote space create <mynote-invite:v1:...>`（离线备份输出的 24 词恢复包与 `mynote-space:v1:...` 定位串）
   - 接入或恢复已有空间：旧桌面运行 `mynote device add --name <设备名> --scope read-write` 后在新桌面运行 `mynote device claim`；全设备丢失时在空目录执行 `mynote space recover --space <定位串>`
2. **启动常驻守护与桌面界面**：
   - macOS：`launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.mynote.daemon.plist`（模板见 `deploy/launchd/com.mynote.daemon.plist`）
   - Linux：`systemctl --user daemon-reload && systemctl --user enable --now mynote-daemon.service`（模板见 `deploy/systemd/mynote-daemon.service`）
   - Windows：再次运行 `%LOCALAPPDATA%\mynote-task\install-daemon-task.ps1`
   - 打开界面：启动 `/Applications/MyNote.app`、应用启动器 **MyNote** 或运行 `mynote-desktop`（亦支持 `mynote open`）。

## 按需查阅

- 发布包内置：[CLI 智能体 Skill](skill/SKILL.md)、[官方插件与信任分级](plugins/README.md)、[iOS 快捷指令接入](deploy/ios-shortcuts/README.md)
- 平台运维与边界：[Windows 守护与回退](deploy/windows/README.md)、[Cloudflare 部署与邀请码](cloud-cf/README.md)、[去中心化中继与局域网同步](docs/relay-and-lan-sync.md)、[信任与删除边界](docs/threat-model.md)、[开发协作路由](AGENTS.md)
