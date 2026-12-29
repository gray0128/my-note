# Windows 后台守护与升级（`deploy/windows/`）

> [!IMPORTANT]
> `%LOCALAPPDATA%\mynote\mynote.db` 不存在时，`install-daemon-task.ps1` 与 `upgrade.ps1` 均**不建库、不拉起 `daemon`**，以免孤立密钥环阻断配对与恢复。

## 部署与开机自启

`install-daemon-task.ps1` 不复制二进制，仅写 `%LOCALAPPDATA%\mynote-task\` 启动器与脚本、建开始菜单 `MyNote.lnk` 并注册自启（管理员用 Job Object `0x2000` `ScheduledTask`，普通用户回退 `HKCU\...\Run`）。

1. 解压发布包，将 `mynote.exe` 与 `mynote-desktop.exe` 放入 `%LOCALAPPDATA%\Programs\mynote\` 并加入用户 `PATH`，在解压目录首次注册自启（自定义路径传 `-BinPath`）：

```powershell
New-Item -ItemType Directory -Path "$env:LOCALAPPDATA\Programs\mynote" -Force | Out-Null
Copy-Item .\mynote*.exe "$env:LOCALAPPDATA\Programs\mynote\" -Force
powershell -NoProfile -ExecutionPolicy Bypass -File .\deploy\windows\install-daemon-task.ps1
```

2. 按 [README](../../README.md) 完成建库、初始化或配对后，重跑 `%LOCALAPPDATA%\mynote-task\install-daemon-task.ps1` 拉起守护，通过开始菜单 **MyNote** 或 `mynote-desktop.exe` 打开界面。

## 升级、离线回退与卸载

优先执行 `mynote upgrade`（内嵌公钥时强制验 Ed25519 `SHA256SUMS.txt.sig` + SHA-256 后脱离会话调 `upgrade.ps1`，保留 `device_token`）。直接运行 `upgrade.ps1`（支持 `-Version vX.Y.Z`、`-DryRun`，可解 `426 CLIENT_UPGRADE_REQUIRED`）**仅校验 SHA-256**：

```powershell
mynote upgrade --check --json; mynote upgrade
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\upgrade.ps1"
```

离线回退须同时恢复 `mynote.prev.exe` 与 `mynote-desktop.prev.exe`（跨 Schema 须恢复 `backups\mynote-pre-schema-v<N>.db`）：

```powershell
$t = "$env:LOCALAPPDATA\mynote-task"; $b = "$env:LOCALAPPDATA\Programs\mynote"; $bk = "$env:LOCALAPPDATA\mynote\backups"
powershell -NoProfile -ExecutionPolicy Bypass -File "$t\uninstall-daemon-task.ps1" -StopOnly
Copy-Item "$bk\mynote.prev.exe" "$b\mynote.exe" -Force
Copy-Item "$bk\mynote-desktop.prev.exe" "$b\mynote-desktop.exe" -Force
powershell -NoProfile -ExecutionPolicy Bypass -File "$t\install-daemon-task.ps1"
```

卸载保留 `%LOCALAPPDATA%\mynote\` 与凭据管理器令牌（卸载管理员 `ScheduledTask` 需管理员 PowerShell）：

```powershell
mynote version --json; mynote sync status --json
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\uninstall-daemon-task.ps1"
```
