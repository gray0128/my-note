# 外部接口

## 2.6 CLI 兼容性

脚本依赖错误码和退出状态。变更时对照 [CLI 契约](../crates/mynote-cli/tests/cli_contract.rs)、[错误类型](../crates/mynote-core/src/error.rs) 和 [帮助入口](../crates/mynote-cli/src/help.rs)。

版本过低可以升级恢复，设备吊销需要重新授权。混用两者会让旧客户端丢失登录凭据。见 [版本协商](../crates/mynote-cli/tests/d13_version_negotiation.rs) 和 [设备生命周期](../crates/mynote-cli/tests/m6_device_lifecycle.rs)。

本地请求见 [daemon](../crates/mynote-cli/src/daemon.rs)，公网请求见 [Worker 契约测试](../cloud-cf/test/contract.test.ts)。
