# my-note

支持离线编辑与端到端加密同步的分块临时笔记（Scratchpad）。桌面端（macOS、Linux、Windows）支持完整编辑与双宿主插件；手机端只读访问笔记并可按需解锁保险库，同时通过物理隔离的剪贴板通道与桌面双向同步图文。

## 安装与显式升级

`mynote` 不内置后台静默自更新。从 [GitHub Releases](https://github.com/gray0128/my-note/releases/latest) 下载对应平台压缩包并用同版本 `SHA256SUMS.txt` 校验，或使用进程外 SHA-256 校验脚本：

- **macOS / Linux**：运行 `curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh`（包内脚本见 `deploy/install.sh`，传 `--help` 查看安装目录与 `--with-macos-app` 选项；Homebrew 可用 `brew install gray0128/tap/mynote`）。macOS 原生菜单栏薄壳首次打开前执行 `xattr -dr com.apple.quarantine /Applications/MyNote.app`。
- **Windows 10 / 11**：解压 `mynote-x86_64-pc-windows-msvc.zip`，将 `mynote.exe` 放入 `%LOCALAPPDATA%\Programs\mynote\` 并执行 `powershell -NoProfile -ExecutionPolicy Bypass -File .\deploy\windows\install-daemon-task.ps1`；后续单行升级执行 `powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\upgrade.ps1"`。
- **版本核验**：运行 `mynote version --json` 查看本地二进制、运行中守护进程与云端最新版本提示（未建库时不会提前创建 `mynote.db`）。

## 首次初始化、恢复与常驻守护

请先完成本地初始化或云端接入，再启动后台守护进程（不要用 iCloud / Dropbox / OneDrive 同步活跃 SQLite 目录，也不要把 24 词恢复包发给智能体）：

1. **初始化或接入空间（四选一）**：
   - 纯离线本地试用：`mynote buf ls`
   - 自托管主空间首台桌面：`mynote device bootstrap --url <Worker地址>`
   - 受邀独立空间首台桌面：`mynote space create <mynote-invite:v1:...>`（离线备份输出的 24 词恢复包与 `mynote-space:v1:...` 定位串）
   - 接入已有空间：在旧桌面运行 `mynote device add --name <设备名> --scope read-write`，在新桌面运行 `mynote device claim`；全设备丢失时在空数据目录执行 `mynote space recover --space <定位串>`
2. **启动常驻守护与桌面界面**：
   - macOS：`launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.mynote.daemon.plist`（模板见 `deploy/launchd/com.mynote.daemon.plist`）
   - Linux：`systemctl --user daemon-reload && systemctl --user enable --now mynote-daemon.service`（模板见 `deploy/systemd/mynote-daemon.service`）
   - Windows：再次运行 `%LOCALAPPDATA%\mynote-task\install-daemon-task.ps1`
   - 打开界面：直接启动 `/Applications/MyNote.app`（macOS）、应用启动器（Linux）或开始菜单 **MyNote**（Windows）；无参直接运行 `mynote-desktop` 默认连接本机库，已建库时自动拉起守护，命令行入口 `mynote open`（支持 `--web` 回退）同样可用。

## 按需查阅

- 发布包与仓库通用：[智能体 Skill](skill/SKILL.md)、[官方插件目录与安全分级](plugins/README.md)、[iOS 快捷指令配置](deploy/ios-shortcuts/README.md)
- 平台与源码仓专题（位于源码仓库或对应平台包内）：[Windows 托管与回滚](deploy/windows/README.md)、[macOS 原生薄壳构建](apps/macos/README.md)、[Cloudflare 部署与签发邀请码](cloud-cf/README.md)、[信任与删除边界](docs/threat-model.md)、[架构决策索引](docs/architecture-proposal.md)、[开发协作规范](AGENTS.md)
