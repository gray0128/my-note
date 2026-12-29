# 加密保护与信任边界

## 密钥、本地与插件

- **明文与凭据**：Tier 1 普通块（独立 `BDEK` 经 `SMK` 包装）、FTS5 与镜像含明文。同用户进程、篡改客户端、在线 PWA 与 `cloud-share` 查看器在信任边界内；凭据存 OS Keychain / Secret Service / Windows Credential Manager（回退 `0600` 或 DPAPI + DACL）。
- **保险库**：Tier 2 用限界 Argon2id 保护 `VKEK`，仅在客户端 `VaultSession` 内存解封；守护进程、SQLite、FTS5、镜像与 `exec` 禁触 `VKEK` 及明文。macOS 触控 ID 仅在 Keychain 存绑定 `kdf_salt` 的 `pass_key`（非口令/VKEK）。
- **IPC 与插件**：守护进程限 `http://localhost:<port>`（SEC-05），LocalIpc 限 `0600` UDS 或 `SEC-WIN-PIPE` Owner-SDDL Named Pipe。零导入 Core WASM（桌面 Tier 2 线程 `<= 16 MiB`）；`exec` 享当前用户权限且禁触锁定块（423/exit 5，须信任来源）；`mynote mcp` 限 stdio，无剪贴板与保险库解密。

## 同步、碎纸、备份与吊销

- **云端与碎纸**：云端可见时间、大小、设备活动与路由元数据；持有 `SPACE_MASTER_SECRET` 可签发空间但不能解密。碎纸销毁 `BDEK`、密文仅追加；服务端守 `>= 24h` 宽限，叠加 DO 30d PITR 与 R2 30d 历史密钥，残留上限约 37d（先写后锁不撤回已流出明文）。
- **备份**：仅 macOS 自动排除 Time Machine（Win/Linux 无）；本地 `VACUUM INTO` 留存 `auto-*.db` 30d、`pre-schema` 2 份及 `pre-join`。
- **剪贴板与 PWA**：`ClipKey`/`MNC1` 隔离（云端 1000 条/30d/5 GiB，桌面归档独立），过滤密码管理器并提示凭据加锁；Android Share Target 暂存 `mynote-share-handoff`，消费后 `finally` 清除。
- **吊销**：阻止后续同步；桌面仅删 `device_token` 留库，在线 PWA 收 `401 DEVICE_REVOKED`/WS `4401` 清空 7 个 IDB Store。离线设备、导出备份、系统剪贴板、截图与 24 词恢复包不受远程控制。

## 公开分享（`cloud-share`）

- 须异源隔离 PWA IDB。`public` 存明文 HTML 至 R2/S3（无 E2EE）；`secret_link`/`password` 靠 `#k=`（禁入 SQLite）与在线查看器脚本解密。
- 已分享副本永久脱离碎纸与吊销：吊销/到期仅删远端 blob 与账本行，无法撤回已读副本。
- `MNSC` v1 经 `cloud-cf /v1/keys` 在 `SMK` 下仅向 `read-write` 桌面同步 `SHARE_PUBLISH_TOKEN` 及活跃 `manage_token`/`master_key`（`mynote-share-cfg:v1:` 含明文 `api_token`）；可选 S3 引入第三方元数据与删除边界。
