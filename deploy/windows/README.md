# Windows 后台守护与升级说明（`deploy/windows/`）

> [!IMPORTANT]
> `%LOCALAPPDATA%\mynote\mynote.db` 尚不存在时，`install-daemon-task.ps1` 与 `upgrade.ps1` 仅落盘二进制与自启任务，**不会提前建库或拉起 `daemon`**，以免生成孤立密钥环阻断云端配对与恢复。

## 首次安装与接入

1. 将解压出的 `mynote.exe` 与 `mynote-desktop.exe` 放入 `%LOCALAPPDATA%\Programs\mynote\` 并加入用户 `PATH`，然后注册开机自启（自定义路径可传 `-BinPath`）：

```powershell
New-Item -ItemType Directory -Path "$env:LOCALAPPDATA\Programs\mynote" -Force | Out-Null
Copy-Item .\mynote*.exe "$env:LOCALAPPDATA\Programs\mynote\" -Force
powershell -NoProfile -ExecutionPolicy Bypass -File .\deploy\windows\install-daemon-task.ps1
```

2. 按 [根目录说明](../../README.md) 完成首次空间初始化、配对认领或离线建库。
3. 再次执行 `%LOCALAPPDATA%\mynote-task\install-daemon-task.ps1` 拉起后台守护，通过开始菜单 **MyNote** 或 `mynote-desktop.exe` 打开界面（浏览器回退可执行 `mynote open --web`）。

## 进程外升级、离线回退与卸载

升级至最新 Release（或解除云端 `426 CLIENT_UPGRADE_REQUIRED` 同步暂停，本地 `device_token` 原样保留）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\upgrade.ps1"
```

可传 `-Version vX.Y.Z` 或 `-DryRun`。离线手动回退二进制（跨 Schema 版本回退须一并恢复 `%LOCALAPPDATA%\mynote\backups\` 下迁移前 `VACUUM INTO` 快照）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\uninstall-daemon-task.ps1" -StopOnly
Copy-Item "$env:LOCALAPPDATA\mynote\backups\mynote.prev.exe" "$env:LOCALAPPDATA\Programs\mynote\mynote.exe" -Force
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\install-daemon-task.ps1"
```

状态排查与卸载自启（卸载不删除 `%LOCALAPPDATA%\mynote\` 数据或 Windows 凭据管理器令牌）：

```powershell
mynote version --json
mynote sync status --json
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\uninstall-daemon-task.ps1"
```
