# Windows 后台守护与桌面接入说明（`deploy/windows/`）

## 全新设备安装与启用顺序

> [!IMPORTANT]
> 若 `%LOCALAPPDATA%\mynote\mynote.db` 尚不存在，`install-daemon-task.ps1` 与 `upgrade.ps1` 只安装二进制与自启脚本、**不会创建数据目录或提前启动 `daemon`**，防止在新设备上抢先生成孤立本地密钥环而阻断 `mynote device bootstrap`、`mynote space create`、`mynote device claim` 或 `mynote restore --from-archive`。

1. 解压 `mynote-x86_64-pc-windows-msvc.zip`，将 `mynote.exe` 放入固定目录 `%LOCALAPPDATA%\Programs\mynote\mynote.exe` 并加入当前用户 `PATH`：

```powershell
New-Item -ItemType Directory -Path "$env:LOCALAPPDATA\Programs\mynote" -Force | Out-Null
Copy-Item .\mynote.exe "$env:LOCALAPPDATA\Programs\mynote\mynote.exe" -Force
```

2. 注册当前用户开机后台自启并落盘 `%LOCALAPPDATA%\mynote-task\upgrade.ps1`（标准未提权终端与管理员终端均可直接执行）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\deploy\windows\install-daemon-task.ps1
```

若 `mynote.exe` 安装在其他自定义路径，可通过 `-BinPath` 显式指定：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\deploy\windows\install-daemon-task.ps1 -BinPath "D:\Tools\mynote\mynote.exe"
```

3. 按设备角色完成首次初始化（四选一）：
   - **自托管主空间首台桌面接入云端**：执行 `mynote device bootstrap --url <你的-worker-url>`，离线抄录首次输出的 24 词恢复包；
   - **受邀独立空间首台桌面接入**：执行 `mynote space create <mynote-invite:v1:...>`，离线保存 24 词恢复包与 `mynote-space:v1:...` 定位串；
   - **作为新桌面配对接入**：在已配对桌面执行 `mynote device add --name win-pc --scope read-write`，在本机终端执行 `mynote device claim`；
   - **纯离线本地使用**：执行 `mynote buf ls` 初始化本地数据库。
4. 启动后台守护并打开桌面 UI（再次运行幂等安装脚本即可在任意模式下立即拉起守护并校验 `localhost:19876` 就绪）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\install-daemon-task.ps1"
mynote open
```

可在 Edge 或 Chrome 打开的 `http://localhost:19876` 页面中选择「安装应用」，将其固定到任务栏或绑定系统快捷键。

## 升级、回滚、状态核验与卸载

### 进程外显式升级 `mynote.exe`（D13 推荐）

`my-note` 不内置任何后台静默自更新。需要升级至最新 Release（或收到云端边缘 `426 CLIENT_UPGRADE_REQUIRED` 暂停同步提示）时，直接运行已就绪的 `upgrade.ps1`：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\upgrade.ps1"
```

可按需指定目标版本（如 `-Version v0.6.0`）或先查看执行计划（`-DryRun`）。`upgrade.ps1` 严格按以下顺序执行：

1. 在**不中断当前运行守护**的前提下下载 `mynote-x86_64-pc-windows-msvc.zip` 与 `SHA256SUMS.txt`，使用 `Get-FileHash -Algorithm SHA256` 严格比对校验和；校验失败或文件为空时立即非零退出，运行中的守护与本地文件零改动 `[保证]`。
2. 调用 `uninstall-daemon-task.ps1 -StopOnly` 停止当前用户守护并等待 `mynote.exe` 与 `daemon.lock` 句柄释放。
3. 当 `%LOCALAPPDATA%\mynote\mynote.db` 已存在时，先将旧版二进制备份至 `%LOCALAPPDATA%\mynote\backups\mynote.prev.exe`，再替换 `mynote.exe`、仅刷新 `%LOCALAPPDATA%\mynote\plugins\<id>` 下已安装的官方插件（不强制安装未选用的插件、不触碰 `plugin_options.json`）并同步更新 `%LOCALAPPDATA%\mynote-task\` 脚本。
4. 调用刷新后的 `install-daemon-task.ps1` 重新拉起守护并校验 `mynote.exe --version`。若此前因版本低于云端 `MIN_CLIENT_VERSION` 处于 `upgrade_required` 暂停态，新守护启动后自动清除门禁并恢复同步（无需重新配对，本地 `device_token` 原样保留 `[保证]`）。

### 手动替换或版本回退

若处于离线环境需手动覆盖或回退至备份二进制（伴随数据库 Schema 变更的跨大版本回退请一并恢复 `%LOCALAPPDATA%\mynote\backups\` 下的迁移前 `VACUUM INTO` 数据库快照）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\uninstall-daemon-task.ps1" -StopOnly
Copy-Item "$env:LOCALAPPDATA\mynote\backups\mynote.prev.exe" "$env:LOCALAPPDATA\Programs\mynote\mynote.exe" -Force
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\install-daemon-task.ps1"
mynote version --json
mynote sync status --json
```

### 查看运行状态

```powershell
mynote version --json
Get-ScheduledTask -TaskName MyNoteDaemon -ErrorAction SilentlyContinue | Select-Object TaskName, State
Get-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name MyNoteDaemon -ErrorAction SilentlyContinue
Get-Process -Name mynote -ErrorAction SilentlyContinue | Select-Object Id, ProcessName, Path
mynote sync status --json
```

### 卸载开机自启

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\mynote-task\uninstall-daemon-task.ps1"
```

卸载脚本幂等停止当前用户 `mynote.exe` 守护进程、移除 `HKCU Run` 自启项或注销 `MyNoteDaemon` 计划任务，不会删除 `%LOCALAPPDATA%\mynote\` 下的本地数据库、自动备份、只读镜像与剪贴板归档，也不会清除 Windows Credential Manager 中的同步凭据。
