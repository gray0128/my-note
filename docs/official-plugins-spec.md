# 插件权限边界

同步分发插件会把一台设备上的代码执行权限扩展到其他桌面。插件由用户[逐台安装](../plugins/README.md)。外部进程可读取环境并写磁盘，不能接收解锁块。

[决策 #108](https://github.com/gray0128/my-note/issues/108) 将 `vault exec` 留在核心 CLI 候选范围，未批准实现。插件不得取得 Vault 密钥或终端解密会话。
