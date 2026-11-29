# S-MT-1 实测报告：`workerd` 原生 `Ed25519` ↔ Rust 双向互通、惰性 DO 零写库零 Alarm 与 `INV-MT-IDLE-ALARM`（Issue #87）

- **状态**：通过（`Rust <-> workerd` 双向验签 `18/18` 向量 + 真实 `workerd` 4 项集成契约与基准全部通过）
- **实测环境**：macOS `27.2.1`（Build `26B131`，`arm64` Apple M4 `[已测]`）/ `rustc 1.92.0 (ded5c06cf 2025-12-08)` / `ed25519-dalek 3.0.0`（`default-features = false`）/ Node.js `v22.22.3` / `pnpm 12.18.0` / `Vitest 4.1.12` / `@cloudflare/vitest-pool-workers 0.23.0` / `wrangler 4.169.0` / `workerd 1.20261127.1` `[已测]`
- **复现路径**：[`spikes/s-mt-1-multi-tenant/`](../../spikes/s-mt-1-multi-tenant/)
  - 一键全链路复现：`pnpm --dir spikes/s-mt-1-multi-tenant install && pnpm --dir spikes/s-mt-1-multi-tenant verify:all`
  - 单独运行 Rust 向量与基准：`cargo test --manifest-path spikes/s-mt-1-multi-tenant/rust-ed25519/Cargo.toml && cargo run --release --manifest-path spikes/s-mt-1-multi-tenant/rust-ed25519/Cargo.toml -- --bench`
  - 单独运行 `workerd` 测试：`pnpm --dir spikes/s-mt-1-multi-tenant typecheck && pnpm --dir spikes/s-mt-1-multi-tenant test`
- **预算与隔离核验**：原型代码完全隔离于 `spikes/s-mt-1-multi-tenant/`（已列入根 `Cargo.toml` `exclude`），`crates/`、`cloud-cf/`、`web/`、`evals/` 均为 `0` 文件改动 `[保证]`；`workerd` 侧 `dependencies` 为空（`0` 个第三方 JS 密码学依赖 `[已测]`）。

---

## 1. 核心实测结论（支撑启动 `M6-3` / `M6-4`）

1. **零第三方依赖跨语言 `Ed25519` 100% 互通且严格拒绝非规范标量**：Rust 端按 `crypto.rs` 同源 HKDF 链由 24 词熵派生 `root_seed` → `HKDF-SHA256(ikm = root_seed, salt = None, info = "ed25519-space-owner-v1", len = 32)` → `SigningKey::from_bytes` 签名域分隔恢复消息，`workerd` 原生 `crypto.subtle.importKey("raw", ..., { name: "Ed25519" })` + `crypto.subtle.verify` 对 `5/5` 正向向量 100% 放行、对 `11/11` 篡改负向向量（含 `S + L` 标量延展攻击）100% 拒收 `[已测]`；反向由 `workerd` WebCrypto 生成密钥对并签名，Rust `VerifyingKey::verify_strict` 同样 `2/2` 精确判定 `[已测]`。
2. **边缘 MAC 零唤醒与惰性未激活 DO 零写库、零 Alarm 闭环**：25 次伪造 `space_id` MAC 请求在 Worker 边缘 `100%` 返回 `401` 且 DO 唤醒次数为 `0` `[已测]`；持合法 MAC 访问未初始化 `LazySpaceDO`（`space_initialized != '1'`）时，构造函数只读探测 `sqlite_master` 的 `rowsWritten = 0`、用户表数为 `0`、`ctx.storage.getAlarm() === null`，连续 `404` 探测前后 `ctx.storage.sql.databaseSize` 恒为 `4,096 B`（增量 `0 B`，对比建表初始化后的 `65,536 B` `[已测]`）；已激活空间的纯内存有界挑战 `Map`（上限 `<= 3` 条、TTL `5m`、限流 `<= 5 次/小时`）连续签发 5 次挑战后 `Map.size === 3`、`databaseSize` 增量 `0 B`、`getAlarm() === null` `[已测]`。
3. **`INV-MT-IDLE-ALARM`（`F-MT-06`）消除「仅执行碎纸」窗口残留并实现零后台空转**：在 `t = +24h` 完成日常归档（`next_archive_at_ms = +48h`）后，于 `t = +26h < +48h` 触发碎纸到期 Alarm 时，因 `current_keys_digest !== last_archived_keys_digest`，Alarm 立即覆写 `archives/keys/latest/<space_id>.mnks` 将存活密钥数从 `2` 减至 `1`（移除已置空密钥），同步更新 `last_archived_keys_digest` 并调用 `deleteAlarm()` 使 `await ctx.storage.getAlarm() === null`（二次调用 `runDurableObjectAlarm` 返回 `false`，严格 `0` 空转唤醒 `[已测]`）；`t = +27h` 下一条 `push` 写入立即重挂 Alarm `[已测]`。

---

## 2. 分项实测数据

### 2.1 `Ed25519` 跨语言向量互通与负向篡改矩阵

签名原文严格遵循 [`docs/data-structures.md`](../data-structures.md) §3.5：`"mynote-space-recover-v1\0" || space_id || "\0" || challenge_id || "\0" || challenge_nonce_hex || "\0" || device_id || "\0" || token_sha256_hex || "\0" || (revoke_existing ? "1" : "0")`。

| 向量组 / 用例 ID | 构造说明 | Rust `verify_strict` `[已测]` | `workerd` WebCrypto `verify` `[已测]` |
| --- | --- | :---: | :---: |
| `pos_01` ~ `pos_05`（5 条正向） | 覆盖 `revoke_existing = true/false`、同 24 词跨挑战复用 `owner_pk`、全 `0x00` / 全 `0xff` 边界熵、48 字符 `device_id` 及完整 DO `/v1/spaces/recover/bootstrap` HTTP 恢复 | `5/5` 接受 | `5/5` 接受 |
| `neg_01_wrong_space_id` | 跨空间重放合法签名（`space_A` 签名发往 `space_B`） | 拒绝 | 拒绝 |
| `neg_02_wrong_revoke_existing` | 篡改布尔位（`"1"` ↔ `"0"`） | 拒绝 | 拒绝 |
| `neg_03_bitflip_sig_r_byte0` / `neg_04_bitflip_sig_s_byte63` | 64 B 签名首字节 `R[0] ^= 0x01` 与末字节 `S[31] ^= 0x01` 单比特翻转 | `2/2` 拒绝 | `2/2` 拒绝 |
| `neg_05_wrong_challenge_id` / `neg_06_wrong_challenge_nonce` | 替换 `challenge_id` 或篡改挑战随机串单半字节 | `2/2` 拒绝 | `2/2` 拒绝 |
| `neg_07_wrong_device_id` / `neg_08_wrong_token_sha256` | 攻击者替换注册 `device_id` 或新 `device_token` 哈希 | `2/2` 拒绝 | `2/2` 拒绝 |
| `neg_09_wrong_owner_pk` / `neg_10_truncated_sig_63b` | 另一份 24 词派生的 `owner_pk`、截断为 `63 B` 的签名 | `2/2` 拒绝 | `2/2` 拒绝 |
| `neg_11_noncanonical_s_plus_l` | 构造 `S' = S + L` 非规范标量（RFC 8032 §5.1.7 延展性探测） | 拒绝 | 拒绝 |
| `wc_pos_01` / `wc_neg_01_bitflip`（反向） | `workerd` 原生 `generateKey` + `sign` 导出至 Rust 校验 | `1` 接受 / `1` 拒绝 | `1` 接受 / `1` 拒绝 |

### 2.2 签名与验签延迟基准

预热后执行 7 轮奇偶交替采样（`0` 失败响应）。`workerd` 内 `performance.now()` 按 `1 ms` 步进量化，故每轮执行 `5,000` 次（单轮约 `100–110 ms`）将计时量化误差压至 `< 1%`：

| 运行时与操作 | 样本量 | 中位数 `[已测]` | 7 轮范围（`min..max`）`[已测]` | 性能限速因素 |
| --- | --- | ---: | ---: | --- |
| Rust Release：`HKDF-SHA256` 派生 `owner_seed` + `SigningKey` 签名 | `7 × 2,000` | `40.56 µs/op` | `40.46..43.73 µs/op` | `default-features = false` 未启 `fast` 预计算表，走纯 Rust 变基标量乘 |
| Rust Release：`VerifyingKey::verify_strict` | `7 × 2,000` | `23.17 µs/op` | `23.08..23.36 µs/op` | 单核 `curve25519-dalek` Straus 双基标量乘 |
| `workerd`：`importKey("raw")` + `crypto.subtle.verify("Ed25519")` | `7 × 5,000` | `21.60 µs/op` | `21.40..22.00 µs/op` | WebCrypto Promise/FFI 边界（`~1.8 µs`）+ BoringSSL `ED25519_verify` |
| `workerd`：复用已导入 `CryptoKey` 执行 `crypto.subtle.verify` | `7 × 5,000` | `19.80 µs/op` | `19.60..20.40 µs/op` | 单核 BoringSSL 原生 C/汇编双基验签 |

### 2.3 惰性 DO 存储、有界内存挑战 `Map` 与 `INV-MT-IDLE-ALARM` 状态轨迹

| 验证场景 | 关键可观察指标 | 实测值 `[已测]` | 判定 |
| --- | --- | --- | :---: |
| 边缘拦截伪造 `space_id` MAC（25 次请求） | HTTP 状态码 / DO 唤醒次数 | `25/25` 返 `401`；`edge_do_dispatches = 0` | 通过 |
| 合法 MAC 探测未初始化 DO（`pull` + `recover/challenge`） | 用户表数 / `rowsWritten` / `databaseSize` 前→后 / `getAlarm()` | `0` 张表 / `0` 行写 / `4,096 B → 4,096 B`（`Δ = 0 B`）/ `null` | 通过 |
| `POST /v1/spaces/create` 初始化空空间（无待传数据） | `databaseSize` / 初始空闲 `getAlarm()` / 二次重放同一邀请码 | `65,536 B` / `null`（空空间零空转）/ 二次重放返 `409` | 通过 |
| 已初始化空间连续发起 5 次 `recover/challenge` + 第 6 次限流 | `Map.size` / 保留项 / `databaseSize` 增量 / `getAlarm()` / 第 6 次状态 | `3`（FIFO 淘汰前 2 条）/ `65,536 B → 65,536 B`（`Δ = 0 B`）/ `null` / 返 `429` | 通过 |
| 挑战 TTL 过期（`+5m + 1s`）与验签前原子单次移除 | 过期挑战应答 / 错签消耗挑战后改用真签重放 / 真签成功后重放 | 三者均返 `401`；合法恢复激活新令牌（`200`）并吊销旧令牌（`401`） | 通过 |
| `INV-MT-IDLE-ALARM`：`t = +24h` 日常归档（含 `+26h` 待到期碎纸） | `last_archive_seq` / `latest/<space_id>.mnks` 存活密钥数 / `getAlarm()` | `2 == head_seq` / `2` 把密钥 / 非 `null`（保留 `+26h` 碎纸调度） | 通过 |
| `INV-MT-IDLE-ALARM`：`t = +26h < nextArchiveAt(+48h)` 执行碎纸 | `latest/<space_id>.mnks` 存活密钥数 / 摘要同步 / `getAlarm()` / 二次触发 Alarm | 立即覆写降为 `1` 把（已碎纸密钥移除）/ `current == last_archived` / `null` / `false` | 通过 |
| 空闲休眠后 `t = +27h` 推送 `seq = 3` 新 op | `head_seq` vs `last_archive_seq` / `getAlarm()` | `3 > 2` / 立即恢复非 `null` 调度时间戳 | 通过 |

---

## 3. 对 `M6-3` 与 `M6-4` 正式实现的工程指导

1. **`M6-3`（`cloud-cf` WebCrypto 零依赖接线与 TS 严格类型）**：`workerd` 原生 `Ed25519` 已内置 RFC 8032 §5.1.7 标量上限校验（拒绝 `S >= L`），`cloud-cf/package.json` 保持 `0` 新增依赖；入参须先做 `pk.byteLength === 32 && sig.byteLength === 64` 定长守卫，并通过 `u8.buffer.slice(u8.byteOffset, u8.byteOffset + u8.byteLength) as ArrayBuffer` 传入 `crypto.subtle` 以通过 TypeScript `5.9` `BufferSource` 类型检查。
2. **`M6-3`（边缘 `K_route` 预校验与惰性 DO 双层防线缺一不可）**：`new_sqlite_classes` DO 首次在 `workerd` 实例化时，即使执行 `0` 条写 SQL，底层 SQLite 存储也会分配 1 页空头部（`databaseSize = 4,096 B` `[已测]`）。因此 Worker 边缘必须在调用 `env.SYNC_DO.idFromName(space_id)` 之前用 `K_route` 验签拦截伪造请求（`0` 次 DO 实例化）；同时 `SyncJournalDO` 构造函数必须仅对 `sqlite_master` / `journal_meta` 做只读探测，未激活时严禁执行 `CREATE TABLE`（会膨胀 `16×` 至 `65,536 B`）或 `setAlarm()`。
3. **`M6-3`（`INV-MT-IDLE-ALARM` 独立摘要判据与显式 `deleteAlarm()`）**：现有 `cloud-cf/src/index.ts` 将归档与写 `MNKS` 绑在同一 `if (now >= nextArchiveAt || ...)` 分支内；M6 改造时必须将「`head_seq > last_archive_seq` 归档 `MNA1`」与「`current_keys_digest !== last_archived_keys_digest` 覆写 `archives/keys/latest/<space_id>.mnks` 并更新 `last_archived_keys_digest`」解耦，并在 4 项空闲谓词全部满足时调用 `await ctx.storage.deleteAlarm()`。恢复接口必须在 `verify` 前先 `this.challenges.delete(challengeId)`。
4. **`M6-4`（`mynote-core` 桌面专属 `ed25519-dalek` 特性门控）**：根工作区引入 `ed25519-dalek = { version = "3.0.0", default-features = false, features = ["zeroize"] }`（禁用默认 `fast` 预计算表，直接共享 `x25519-dalek 3.0.0` 已依赖的 `curve25519-dalek 5.0.0`），在 `mynote-core` 通过非 PWA feature 门控确保 `web/src/wasm/pkg-pwa/` 体积增量 `0 B` `[保证]`；签名处需显式引入 `ed25519_dalek::Signer` trait，建库时同步把 32 B `owner_pk` 写入 `local_meta('space_owner_pk')` 并即刻清零 `Zeroizing<[u8; 32]>` `owner_seed`。

> **实测诚实边界（F-16）**：本报告全部数据在本地 macOS `arm64` Rust Release 与真实 `workerd 1.20261127.1` 运行时实测得出；Cloudflare 生产边缘多租户部署、共享 R2 桶 `31` 天生命周期核验与真机全链路自救演练将在 `M6-3` / `M6-4` 完成后验证，届时再按 `AGENTS.md` §5 规则升级 `ADR-14` 状态。
