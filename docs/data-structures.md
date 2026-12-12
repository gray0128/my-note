# 兼容性决策

## 2.3 插件 ABI

[清单类型](../crates/mynote-core/src/plugin.rs)和[宿主加载器](../crates/mynote-cli/src/wasm_host.rs)约束版本与导出。浏览器和原生宿主都要能直接加载同一模块，因此不依赖 WASI。

## 3.3 认证数据

[crypto.rs](../crates/mynote-core/src/crypto.rs) 中的 `aad_*` 决定认证字节。只测往返无法发现编解码同时改错，固定顺序见 `v1_aad_binds_the_original_author_and_pads_absent_keys`。手机快照格式见 [snapshot.rs](../crates/mynote-core/src/snapshot.rs)，与配对票据不可互换。

迁移前保留独立备份。表结构见 [桌面迁移](../crates/mynote-store/src/schema.rs) 和 [云端初始化](../cloud-cf/src/index.ts)。
