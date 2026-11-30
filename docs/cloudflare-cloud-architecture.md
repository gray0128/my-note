# 基于 Cloudflare 技术栈的自部署云端架构：深度评估与设计方案

> 2026-11-30 修订：依据 [第一性原理审查 §9](../review/2026-11-24-first-principles-review.md) 与 [多租户及设备管理专项审查](../review/2026-11-28-controlled-multi-tenant-and-device-review.md) 的决策 D1–D13（含 2026-11-27/28 剪贴板同步拍板 D8 / D8′ / D1′；M5 Windows 一等桌面平台 D9 与 `wasmi` 优先插件体系 D10 保持 `cloud-cf/src/` **`0 LOC` 改动 `[保证]`**；M6 受控无账号多租户与设备生命周期管理 D11 及 2026-11-30 D13 边缘客户端版本协商统一严守 `cloud-cf/src/ <= 1,250` 行 TS `[目标]`）更新。

> 本文档是 [总架构设计方案 (`architecture-proposal.md`)](./architecture-proposal.md) 的云端专项设计，并与 [数据结构规范 (`data-structures.md`)](./data-structures.md)、[全链路接口契约 (`interface-contracts.md`)](./interface-contracts.md)、[同步协议规范 (`sync-protocol.md`)](./sync-protocol.md)、[安全与威胁模型规范 (`threat-model.md`)](./threat-model.md) 配套执行。结合已确定的核心取舍——**云端自部署在 Cloudflare 技术栈，且不考虑云端 MCP 与本地 MCP（Agent 统一走本地 CLI + Skill）**——本方案聚焦于构建一个**存储层零知识端到端加密（E2EE，服务端不持有任何解密密钥）、零运维、桌面间亚秒级唤醒、个人成本约 \$5/月（Workers Paid）**的极薄同步中继与只读 PWA 托管架构。
>
> **本文档是「云端实现」的单一事实来源**；表结构、线格式与 AAD 只在 [`data-structures.md`](./data-structures.md) 定义，同步语义只在 [`sync-protocol.md`](./sync-protocol.md) 定义，安全承诺只在 [`threat-model.md`](./threat-model.md) 定义，本文只引用不重复。

---

## 目录

1. [概念辨析与架构红利：为什么「Cloudflare + 全量 E2EE 哑中继」是绝配](#1-概念辨析与架构红利为什么cloudflare--全量-e2ee-哑中继是绝配)
2. [Cloudflare 核心组件选型评估（为什么是 DO SQLite + R2，而不是 D1 / KV）](#2-cloudflare-核心组件选型评估为什么是-do-sqlite--r2而不是-d1--kv)
3. [基于 Cloudflare 的推荐云端架构蓝图与极薄服务端职责](#3-基于-cloudflare-的推荐云端架构蓝图与极薄服务端职责)
4. [存储零知识与代码分发信任模型](#4-存储零知识与代码分发信任模型)
5. [2026 成本与配额精算（Workers Paid，个人单用户场景）](#5-2026-成本与配额精算workers-paid个人单用户场景)
6. [Cloudflare 专属工程暗坑与防御清单（必看）](#6-cloudflare-专属工程暗坑与防御清单必看)
7. [技术栈与开发语言划分（Worker 用 TS，本地核用 Rust）](#7-技术栈与开发语言划分worker-用-ts本地核用-rust)
8. [逃生舱设计（反厂商锁定）](#8-逃生舱设计反厂商锁定)
9. [测试：真实 Worker 契约测试与 DST 共用场景](#9-测试真实-worker-契约测试与-dst-共用场景)
10. [分阶段落地路线（云端切片）](#10-分阶段落地路线云端切片)
11. [已移除 / 推迟的机制（2026-11-24 / 2026-11-28 修订）](#11-已移除--推迟的机制2026-11-24--2026-11-28-修订)

---

## 1. 概念辨析与架构红利：为什么「Cloudflare + 全量 E2EE 哑中继」是绝配

先厘清一个本质问题：**自部署在 Cloudflare（Self-Deployed Single-Tenant PaaS）≠ 自有物理机 VPS**。虽然代码和账号完全属于你个人，但 TLS 终结、V8 运行时、DO SQLite 落盘与 R2 磁盘仍由 Cloudflare 运维托管。

当明确**放弃云端 MCP / 云端明文搜索**之后，云端存储边界瞬间变得干净——**云端不需要解密任何一条笔记**，从而在吃满 Cloudflare 红利的同时把信任面压缩到最小（服务端仍可见的少量元数据见 [§4](#4-存储零知识与代码分发信任模型)）：

### 1.1 获得的巨大红利
- **零服务器运维**：无需维护 Linux VPS、系统补丁、Nginx/Caddy 证书续期、systemd 重启、硬盘故障或自建数据库备份。**PWA 静态站点 + 加密同步 API + WebSocket 唤醒 + 持久化 SQLite + R2 归档** 由同一个 Worker 承载，**只经 CI 流水线发布**（见 [§4](#4-存储零知识与代码分发信任模型)）。
- **可预期的低成本**：采用 **Workers Paid（约 \$5/月）**（D4）。SQLite DO 单对象上限 10 GB、账户总存储不限，套餐内含额度对本项目而言远未触及（[§5](#5-2026-成本与配额精算workers-paid个人单用户场景)），**配额不再是设计约束**，因此不做任何 DO GC。
- **天然单写者强一致性**：单用户映射单个 Durable Object，天然获得单 `epoch` 内全局单调递增的 `server_seq`，比传统无状态 Serverless + 外置数据库更契合「不可变追加操作日志（Append-Only OpLog）」。
- **内置 30 天时间点恢复（PITR）**：SQLite Durable Object 原生支持 30 天内任意书签时间点回滚，提供额外的底层防误操作兜底。注意：PITR 同样会保留已碎纸密钥的旧页面，因此它计入「彻底删除」的时间上界（见 [`threat-model.md`](./threat-model.md)）。

### 1.2 仍需正视的工程挑战
1. **中国大陆网络可达性**：`*.workers.dev` 在中国大陆默认不可直连或极不稳定，**必须绑定个人自定义域名**；跨境 WebSocket 偶发重置不可避免，因此 **WebSocket 只作为唤醒通知通道，可靠交付必须建立在幂等 HTTP `push/pull` 之上**。
2. **计费与平台硬上限**：Durable Objects 涉及 Requests、Duration（GB-s）、SQLite Rows Read/Write、Storage 多个计费维度。仍需遵守的硬约束：单 DO 上限 **10 GB**（Paid；超限写报错 `SQLITE_FULL`，读与删除仍可用）、单条 SQL 最多 **100 个绑定参数**。二级索引会额外计入写入行数，但在 Paid 额度下已不构成约束（INV-SYNC-6「每 op 恰好 2 行」放宽，需要索引就加）。支出侧用 Spend Management 告警兜底（[§5.2](#52-spend-management支出告警配置建议)）。
3. **厂商特性绑定**：Durable Objects SQLite、Hibernation WebSocket 与 DO Alarm 是 Cloudflare 专属原语，必须在协议层收敛到极简标准化接口，随时可迁回个人 VPS/NAS（[§8](#8-逃生舱设计反厂商锁定)）。

---

## 2. Cloudflare 核心组件选型评估（为什么是 DO SQLite + R2，而不是 D1 / KV）

| Cloudflare 组件 | 适用角色 | 评估结论 | 核心原因 |
| --- | --- | :---: | --- |
| **SQLite-backed Durable Objects (DO)** | **核心同步引擎（全量盲 op 日志，不做 GC + 单调序号 + WS 唤醒 + 密钥表 `block_keys` / `key_material` + M2 碎纸标记 `shred_marks`）** | **✅ 核心首选** | 1. 单用户一个 DO 实例（`idFromName("primary")`）= 严格单线程串行写入，原子分配 `server_seq`，零分布式锁；<br>2. SQLite 与计算同机共置（零网络跳数），Paid 单对象 10 GB；<br>3. 支持 **WebSocket Hibernation API**，空闲连接不计 Duration 费用；<br>4. 原生 **30 天 PITR** + **Alarm 定时器**（每日 R2 归档 / 密钥快照，M2 起碎纸到期置空密钥）。 |
| **Cloudflare R2** | op 密文每日归档（永久、只追加）+ 密钥表每日快照（`latest.mnks` + 30 天历史生命周期）+ 手机「当前状态快照」（保留 2 份） | **✅ 强烈推荐** | **10 GB/月免费存储 + 0 出口流量费（Zero Egress）**（以官方定价页为准），S3 协议兼容；**生命周期规则**可按 `archives/keys/history/` 前缀自动删除历史密钥快照，正好实现「密文永久、密钥可删」（D2′；加密图片附件推迟至待办）。 |
| **Workers Static Assets** | 托管手机端**只读 PWA 前端静态资源** | **✅ 推荐（注意信任边界）** | 静态资源请求不计费；让 **PWA + Sync API + DO 合并在同一个 Worker 内发布**。代价：手机端代码由 Cloudflare 下发，是一道独立信任边界（[§4](#4-存储零知识与代码分发信任模型)）。 |
| **Cloudflare D1** | 托管分布式 SQLite | **❌ 不推荐** | D1 底层本身就是一个 SQLite DO，但经过了额外网络跳数且**不支持 WebSocket 实时唤醒**；单用户场景下直接用 SQLite DO 更少一层、延迟更低。 |
| **Cloudflare KV** | 全局最终一致键值存储 | **❌ 不需要** | 最终一致性（高达 60 秒延迟）会破坏同步日志顺序与幂等性；且不做云端 OAuth/MCP 后，连 Session 缓存都无需引入 KV，架构组件再减一。 |

> **关键认知纠正（为什么 Loro 2026 博客放弃了 DO，而我们反而适合 DO？）**
> Loro 团队在 2026 年的工程复盘中放弃 DO，是因为他们做的是**多租户高频协同 SaaS**，且试图在 DO 内存中加载整棵 CRDT 文档树做版本比对，导致内存与 SQLite 读写费用飙升。
> 而我们的场景是 **个人单用户（2 台桌面写入 + 1 台只读手机）+ 盲加密追加日志（服务端零业务解析）+ WebSocket Hibernation**：DO 每次被唤醒只在同步事务内插入盲密文并向其他在线设备发 1 条唤醒通知（耗时 `< 5 ms` [估算]），随即重新休眠，正好落在 Durable Objects 成本最低、延迟最稳的区间。

---

## 3. 基于 Cloudflare 的推荐云端架构蓝图与极薄服务端职责

整个云端只需部署 **1 个 Cloudflare Worker（M1 预算 `< 500` 行 TypeScript [目标]，M2 实测 `690` 行 `[已测]` <= `700` 行，M4 初版实测 `929` 行 `[已测]`，D8′ 增补 5 GiB 硬配额与 `/v1/clip/prune` 后实测 `1,025` 行 `[已测]` <= `1,050` 行；M5 硬约束 `0 LOC` 改动 `[保证]`；M6 引入受控无账号多租户与设备防自锁及 D13 边缘版本协商后维持预算 `<= 1,250` 行 `[目标]`，M6 初版实测 `1,222` 行 `[已测]`、D13 落地后实测 `1,238` 行 `[已测]` <= `1,250` 行，拆分为 `index.ts` / `space.ts` / `wire.ts`，单仓库 `wrangler.jsonc`，只由 CI 发布）**，承载全部云端职责：

```mermaid
flowchart TD
    subgraph Clients["客户端 (持有本地明文与密钥)"]
        Mac["macOS: mynote Rust Daemon + CLI + Skill + 浏览器/WebApp/MyNote.app (read-write 令牌)"]
        Linux["Omarchy: mynote Rust Daemon + CLI + Skill + Chromium webapp (read-write 令牌)"]
        Win["Windows (M5, D9): mynote Rust Daemon + CLI + Skill + 浏览器/WebApp (read-write 令牌)"]
        Phone["iOS / Android: PWA (笔记只读 + Vault + M4 剪贴板, read / read+clip 令牌)"]
        SC["iOS Shortcuts + Scriptable (M4 不切屏快传, clip-write 单向令牌)"]
        Agent["本地 AI Agent (Claude Code / Codex / OpenCode)"]
        Agent -->|"CLI + SKILL.md"| Mac
        Agent -->|"CLI + SKILL.md"| Linux
    end

    subgraph CF["Cloudflare 个人单租户云端 (自定义域名: note.yourdomain.com)"]
        Edge["Worker 入口 (设备令牌鉴权 + 四态范围校验 / 流式 R2 转发 / 限流 / 路由)"]
        Assets["Workers Static Assets (PWA 静态资源, 仅 CI 发布)"]

        subgraph DO_Box["单实例 SQLite Durable Object: SyncJournalDO"]
            WS["WebSocket Hibernation Hub (笔记 wake + M4 clip_wake / clip_ephemeral)"]
            SQL[("内嵌 SQLite: 盲 ops + block_keys + key_material + shred_marks + devices + pairing_tickets + M4 1,000 条/30 天 clip_items 索引")]
            Alarm["单一 Alarm 复用 (每日归档 / 密钥快照 + M2 碎纸到期置空 + 配对超时清理 + M4 剪贴板到期清理)"]
        end

        R2[("Cloudflare R2: op 密文归档 (永久) + 密钥快照 + 手机快照 2 份 + M4 clip/blobs/ (5 GiB 硬护栏 / 31 天生命周期, 0 DO PITR)")]

        Edge -->|"/, /assets/*"| Assets
        Edge -->|"/v1/sync/*, /v1/keys*, /v1/devices*, /v1/clip*, /v1/sync/ws"| DO_Box
        Edge -->|"/v1/snapshots/state, /v1/clip/blob*"| R2
        Alarm -->|"追加归档 op 密文 / 写密钥快照 / 清理过期 clip/blobs"| R2
    end

    Mac <-->|"HTTPS push/pull + /v1/clip* + WSS 唤醒"| Edge
    Linux <-->|"HTTPS push/pull + /v1/clip* + WSS 唤醒"| Edge
    Phone <-->|"笔记只读拉取 + /v1/clip* 双向 + WSS"| Edge
    SC -->|"仅 POST/PUT /v1/clip* (clip-write)"| Edge
```

### 3.1 极薄服务端职责清单（F-12）

服务端**只做以下事情**，其余逻辑（合并、冲突、物化、加解密、自检、回收站 UI）全部在客户端。线格式与表结构见 [`data-structures.md`](./data-structures.md)，协议语义见 [`sync-protocol.md`](./sync-protocol.md)。

| # | 职责 | 服务端行为要点 |
| --- | --- | --- |
| 1 | **令牌与四态范围校验** | 每台设备独立令牌，DO 只存 `SHA-256(device_token)`（未完成 `pair-claim` 的预注册行不激活）；四态范围 `read` / `read+clip` / `clip-write` / `read-write`（D1′、D8）。所有非 `read-write` 令牌对笔记 `push`、密钥与 `key_material` 写入、碎纸、状态快照上传、设备管理一律返回 **`403`**；`clip-write` 仅允许 `POST /v1/clip` 与 `PUT /v1/clip/blob`，一切 `GET`（含 `GET /v1/clip*`）均返回 **`403`**。吊销后立即拒绝一切 HTTP/WS 请求。 |
| 2 | **幂等追加** | `push` 在 `ctx.storage.transactionSync` 内逐条插入；以 `op_id` 去重，重复提交返回原 `seq`；只有事务提交后才返回明确 JSON ack（[§6 #1](#6-cloudflare-专属工程暗坑与防御清单必看)）。op 一旦写入**永不修改、永不删除**。 |
| 3 | **分配 `seq`** | 单 DO 单线程，`seq` 在当前 `epoch` 内严格单调递增。 |
| 4 | **按 `seq` 分页** | `pull?since=<seq>&limit=<n>` 返回 `(since, since+n]` 区间与 `head_seq`；因为不做 GC，任意 `since` 都可直接拉取，无「超保留窗口」分支。 |
| 5 | **`epoch`** | DO 首次初始化（或 PITR 回滚 / 迁移后重建）时生成新的 `journal_epoch`，每个响应都带上；客户端据此触发并集对账（[§6 #2](#6-cloudflare-专属工程暗坑与防御清单必看)）。 |
| 6 | **WS 唤醒（只发通知）** | `push` 提交后向其他在线设备发送 `{ type: "wake", epoch, head_seq }`，**不携带 op**；客户端收到后走 HTTP `pull`。WS 断开不影响正确性。 |
| 7 | **`block_keys` 与 `key_material` 存储** | `block_keys` 密钥记录**只创建、不修改**（轮换时只接受 `wrap_gen` 更大的重新封装；同 `key_id` 同 `wrap_gen` 内容不同返回 `409`）。服务端只看到随机 `key_id`、`wrap_gen` 与 `MNR1` 密文，**不解析记录、看不到 `block_id` / `tier`**。`key_material`（`keyring` 与 `vault_header`）随 `/v1/keys` 一并存储与返回，只接受更大的 `gen`。 |
| 8 | **`shred_marks` 存储与校验（M2）** | 接收碎纸标记；**强制最短宽限期**：拒绝 `grace_ms < T_grace_min`（及缩短后早于 `requested_at_ms + T_grace_min`）的请求（INV-GRACE）；撤销（`state → cancelled`）只在密钥尚未置空（`state != executed`）时接受，已执行后返回 `410 KEY_SHREDDED`。 |
| 9 | **批量阈值（M2）** | 滚动 24 小时内新建碎纸标记超过 `N` 个时，超出部分 `state = pending_confirm`（`not_before_ms = null`，**不开始计时**）；收到确认请求后转为 `scheduled`，记录 `confirmed_at_ms`，`not_before_ms = confirmed_at_ms + max(grace_ms, T_grace_min)`。 |
| 9a | **密钥竞态校验（M1 验 `KEY_UNKNOWN`，M2 全套）** | push 中需 BDEK 的 op（`BlockContent` / `BufferMeta`）携带明文 `key_id`，其余 op 为 `null`，DO 存入 `ops.key_id`（建部分索引 `idx_ops_key`）。同一批按 **「密钥记录 → 撤销 → op → 新建碎纸标记」** 顺序在一个事务内校验并原子提交：(a) op 引用 `executed` 或不存在的 `key_id` → `KEY_SHREDDED` / `KEY_UNKNOWN`；(b)（M2）op 引用已有 `pending_confirm` / `scheduled` 标记的 `key_id`，且同批未先撤销 → `KEY_PENDING_SHRED`；(c)（M2）新建标记的 `key_id` 在本批事务之前已存在 `seq > seen_seq` 的远端 op → `SHRED_STALE`。任一失败整批回滚，不分配 `seq`。语义见 [`sync-protocol.md`](./sync-protocol.md) §5.6。 |
| 10 | **DO alarm 到期置空密钥（M2）** | alarm 触发时，对所有 `state = scheduled` 且 `not_before_ms ≤ now` 的标记，把对应 `block_keys.key_record` 置空、标记置为 `executed` 并记录时间；处理须幂等。 |
| 11 | **每日归档** | 同一 alarm 每日把新增 op 密文追加归档到 R2，并写密钥表快照（`latest.mnks` + `history/<yyyy-mm-dd>.mnks`，见 [§3.3](#33-r2-布局归档快照与生命周期含-m6-类别前置多租户隔离)）。 |
| 12 | **手机状态快照存储（M2）** | 接收桌面发布的状态快照，在同一 `journal_epoch` 内按 `covers_seq` 单调接受，保留最近 2 份（[§3.3](#33-r2-布局归档快照与生命周期含-m6-类别前置多租户隔离)）。 |
| 13 | **首台引导与一次性领取配对 / 刷新** | `POST /v1/devices/bootstrap` 凭部署环境变量 `BOOTSTRAP_TOKEN` 注册首台桌面（或全设备丢失后重新接入）；`POST /v1/devices`（`read-write`）与 `POST /v1/devices/:id/refresh` 暂存桌面用 `K_pair` 加密的密文（**服务端不接触明文 `device_token` 或 `K_pair`**，TTL 10 分钟）；`POST /v1/devices/pair-claim` 凭 128 位 `pair_id` **首次领取即删除**，超时未领由 alarm 删除票据并清理未激活的预注册设备。形状见 [`interface-contracts.md`](./interface-contracts.md) §4.2 (5)。 |
| 14 | **独立图文剪贴板滚动中继与流式 R2（M4，D8 / D8′）** | 维护物理隔离的 `clip_items` 滚动索引（`primary` 默认保留最近 **1,000 条** / **30 天 TTL**，M6 受邀空间默认 **500 条** / **14 天 TTL**，绝不进入每日 op 归档与手机快照）：`POST /v1/clip` 存 `≤ 64 KiB` 小文本（不受 R2 大对象配额阻塞），或对 `ephemeral: true`（`≤ 256 KiB`）执行**零 SQLite / 零 R2 写入**直接广播给在线 `read-write` 桌面 WS（无在线桌面返 `409 NO_ONLINE_DESKTOP`）；`PUT /v1/clip/blob` 执行两段硬配额校验（`primary` `5 GiB`，M6 受邀空间默认 `512 MiB`；超限返 `507 CLIP_QUOTA_EXCEEDED` 并回滚 R2）后流式写 R2；`GET /v1/clip` 支持 `has_more` 分页与 `quota` 返回；`GET /v1/clip/:clip_id/blob` 流式直出；`POST /v1/clip/prune` 与 `DELETE /v1/clip[?scope=cloud\|all]` 支持作用域清理；超条数淘汰、清理与 alarm 到期均分批调用 `R2.delete(keys[])`（单批 ≤ 1,000 键）。 |
| 15 | **受控无账号多租户路由、惰性 DO 与防自锁设备管理（M6，D11）** | 零 KV / D1，每个空间映射独立 `SyncJournalDO`（`idFromName(space_id)`，运营者存量空间保留 `"primary"`）：① Worker 边缘凭单一 `SPACE_MASTER_SECRET` 派生的 `K_route` / `K_invite` 预校验自路由令牌、配对 ID 与一次性离线邀请码，非法请求在边缘直接 `401/400` 拦截（**0 次 DO 唤醒**）；② `SyncJournalDO` 构造函数执行**惰性只读探测**，未激活空间（`space_initialized != '1'`）除有效 `POST /v1/spaces/create` 外一律返回 `401/404` 且**零建表、零写行、零设 Alarm**；③ 单空间硬配额（默认 `max_devices=12`、`ops_quota_bytes=256 MiB`、`clip=512 MiB / 500 条 / 14 天`）；④ `DELETE /v1/devices/:id` 强制禁止吊销最后一台活跃 `read-write` 桌面（`409 LAST_ADMIN_DEVICE_REFUSED`）；⑤ `POST /v1/spaces/recover/*` 采用 **DO 纯内存有界挑战 Map**（上限 3 条、TTL 5m，0 SQLite 写）+ 原生 WebCrypto `Ed25519` 验签实现全设备丢失自助重连。 |
| 16 | **边缘客户端版本协商与最小版本门禁（D13）** | Worker 环境变量配置可选 `MIN_CLIENT_VERSION`（默认 `"0.1.0"`）与 `LATEST_CLIENT_VERSION`（CI `deploy-cloud.yml` 每次部署自动从 `Cargo.toml` 读取并经 `--var LATEST_CLIENT_VERSION:"$VER"` 写入）：① 在 `/v1/*` 最外层（读取请求体、校验 `BOOTSTRAP_TOKEN` 或派发 `SYNC_DO` 之前）解析 `X-MyNote-Client-Version`，若版本非法或低于 `MIN_CLIENT_VERSION`（或当 `MIN_CLIENT_VERSION > 0.6.0` 时缺失该头）立即 `cancel` 请求体并在边缘返回 `426 CLIENT_UPGRADE_REQUIRED`（**`0` 次 DO 唤醒 `[保证]`**）；② 在所有非 `101` 的 `/v1/*` HTTP 响应上顺风车附带 `X-MyNote-Min-Version` 与 `X-MyNote-Latest-Version`（**绝不用 `new Response(...)` 重新包装 `101` WebSocket Upgrade 响应**，避免丢失 `res.webSocket` `[保证]`）。 |

**参数**（Q7–Q9、D8 / D8′ 已拍板）：`T_grace` = 7 天（客户端默认值）；`T_grace_min` = 24 小时；`N` = 20 块/天；M4 剪贴板 `CLIP_MAX_ITEMS` = 1,000、`CLIP_TTL_MS` = `30 天`（`2,592,000,000 ms`）、`CLIP_QUOTA_BYTES` = `5 GiB`（`5,368,709,120 B`）、`CLIP_MAX_BLOB_BYTES` = `10 MiB`（密文含信封头上限 `10.5 MiB`）。`T_grace_min`、`N`、`CLIP_*` 与 `BOOTSTRAP_TOKEN` 以 Worker 环境变量 / Secret 配置，**只能经 CI 或控制台修改**，持有设备令牌的攻击者无法调低。

> [!NOTE]
> 服务端看不到内容，**也区分不了请求来自 UI 还是 CLI**（二者用同一台设备的令牌）。「CLI 只能删进回收站、缩短宽限期 / 清空回收站只能在 UI 交互确认」由本地 Daemon 强制（见 [`interface-contracts.md`](./interface-contracts.md)）；服务端能构造性保证的是：任何碎纸请求都至少有 `T_grace_min` 的可撤销窗口，且超出批量阈值的部分在确认前不会计时。

**alarm 复用与空闲空间零空转（M6 `INV-MT-IDLE-ALARM`，修正 `F-MT-06`）**：每个已初始化 DO 只有一个 alarm。每次处理完毕后重新设定为 `min(下一次每日归档时刻, 最早一个待到期 not_before_ms, 最早一个配对票据过期时刻, 最早一个 clip_items.expires_at_ms)`；DO 启动（含 PITR 回滚后）时同样重算。M6 起在 `journal_meta` 记录 `last_archived_keys_digest`：当且仅当 ① `head_seq == last_archive_seq`、② `current_keys_digest == last_archived_keys_digest`（若当次 Alarm 执行了碎纸置空导致 `keys_digest` 变化，必须先覆写 `latest/<space_id>.mnks` 并更新该值）、③ `pairing_tickets` 为空、④ 无 `state = 'scheduled'` 的 `shred_marks` 且 `clip_items` 为空时，**不重复注册下一次日常 Alarm**，直到下一次写请求触发 `rescheduleAlarm` 唤醒，使长期闲置的亲友空间后台费用严格归零且不破坏约 37 天删除上界。

### 3.2 同步链路的核心设计哲学：「HTTP 为可靠真相，WebSocket 为零成本唤醒」

参考开源项目 `durable-sync`（2026 年专门针对 Cloudflare DO 打造的离线同步库）的实战教训，并针对**「桌面间跨设备复制粘贴（高实时性 + 可靠性优先）」**场景做专项优化，采用 **混合双通道**：

1. **数据主通道（HTTP `POST /v1/sync/push` & `GET /v1/sync/pull?since=seq`）—— 可靠性底线**：
   - 负责所有真实操作日志的可靠传输、批次提交（单次最多 500 ops）、幂等去重（按 `op_id`）与游标追赶。
   - 即使在跨境弱网断连后，也能在窗口回到前台（`visibilitychange` / `pageshow` / `focus` / `online`）时确定性补齐：未收到明确 ack 的 op 留在本地 outbox 重试。
2. **唤醒通道（DO WebSocket Hibernation）—— 桌面间亚秒级**：
   - 客户端在线时保持一条极轻的 Hibernatable WebSocket（开启 `ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"))`，心跳在边缘直接回复，不唤醒 DO）。
   - **差异化刷盘策略**（桌面）：普通连续打字防抖 `400–500 ms` 并在本地 outbox 合并同一块连续编辑；检测到 **粘贴事件（`paste`）/ 窗口失焦（`blur`）/ CLI 写入** 时走**快车道（`0–100 ms` 立即触发 HTTP `push`）**。
   - **只发唤醒通知**：DO 提交后只广播 `{ type: "wake", epoch, head_seq }`；接收端发现 `head_seq > local_seq` 即走 HTTP `pull`。相比「WS 携带 op」多一次 pull 往返，但服务端更薄、只有一条数据路径；是否改为携带 op 由数据触发（[§11](#11-已移除--推迟的机制2026-11-24--2026-11-28-修订)）。

| 跨设备复制粘贴链路 | 目标 P95 端到端延迟 | 体验与保障机制 |
| --- | :---: | --- |
| **Mac ↔ Omarchy（双端 Daemon 常驻）** | **150 – 400 ms** [目标] | 粘贴即推 → WS 唤醒 → 另一端 Daemon pull 落入 SQLite |
| **桌面 → iOS / Android 只读 PWA（亮屏）** | **300 – 600 ms** [目标] | iOS 锁屏后后台 WS 会被系统挂起，故 PWA 切回前台时立即 HTTP `pull` + WS 重连，打开即见最新块并提供一键「复制」按钮 |
| **弱网 / 跨境抖动 / 离线恢复** | 断连自动重试 | 顶栏与块头展示诚实状态灯（`✓ 已同步` / `↑ 同步中` / `◌ 离线待同步`），未收到 DO 明确 JSON ack 前不清本地 outbox（仅桌面有 outbox） |

### 3.3 R2 布局、归档、快照与生命周期（含 M6 类别前置多租户隔离）

Cloudflare R2 Lifecycle Rules 仅支持**静态前缀匹配**（不支持通配符 `*/clip/blobs/`）。因此 M6 多租户空间强制采用**「类别前缀在前、`<space_id>` 在后」**的对象键布局（运营者 `"primary"` 空间保留原平铺键零迁移兼容）：

| R2 类别前缀 | `"primary"` 单租户键 / M6 多租户键 | 写入方 | 保留策略与生命周期兼容 |
| --- | --- | --- | --- |
| `archives/ops/` | `archives/ops/<epoch>/<from>-<to>.mna1`<br>M6：`archives/ops/<space_id>/<epoch>/<from>-<to>.mna1` | DO alarm | **永久、只追加**。Worker **不暴露任何归档读写 / 删除 / 覆盖路由**；写前检查对象是否已存在，存在则跳过（重试幂等）。与 `archives/ops/` 前缀 R2 Bucket Lock 100% 兼容 |
| `archives/keys/latest` | `archives/keys/latest.mnks`<br>M6：`archives/keys/latest/<space_id>.mnks` | DO alarm | **按变更覆写、不挂生命周期删除**：碎纸置空使 `keys_digest` 变化后即被覆盖移除（`INV-MT-IDLE-ALARM`），不延长约 37 天上界；即使空间长期闲置免设 Alarm 超过 30 天也永不归零 |
| `archives/keys/history/` | `archives/keys/history/<yyyy-mm-dd>.mnks`<br>M6：`archives/keys/history/<space_id>/<yyyy-mm-dd>.mnks` | DO alarm | **均命中同一条 R2 静态前缀生命周期规则（`archives/keys/history/` 创建 30 天自动删除）**，保住约 37 天删除上界 `[保证]` |
| `snapshots/state/` | `snapshots/state/<epoch>/<seq>-<id>.mnp1`<br>M6：`snapshots/state/<space_id>/<epoch>/<seq>-<id>.mnp1` | 任一桌面（`read-write` 令牌） | 同一 `journal_epoch` 内按 `covers_seq` **单调接受**（无 CAS 链）；每个空间只保留最近 **2 份**，由所属 DO 事务主动裁剪删除旧快照 |
| `clip/blobs/`（M4 / M6） | `clip/blobs/<clip_id>.mnc1`<br>M6：`clip/blobs/<space_id>/<clip_id>.mnc1` | 桌面 / 手机 PWA / 快捷指令经 Worker 流式直写 | **物理 0 进入 DO 30 天 PITR**；触达当前空间 `clip_quota_bytes`（`primary` `5 GiB`，M6 受邀默认 `512 MiB`）返回 `507 CLIP_QUOTA_EXCEEDED`；超条数淘汰、清理或到期（`primary` 30 天，M6 受邀默认 **14 天**）均由各自 DO 主动分批 `R2.delete(keys[])`；桶级静态前缀规则**统一维持 31 天（`expire-clip-blobs-31d`）**清扫崩溃孤儿对象（严禁改回 8 天以免误删 `primary` 活跃原图，修正 `F-MT-05`） |

- 状态快照的发布时机（每日或尾部 op 超过阈值）与手机应用尾部 op 的规则由 [`sync-protocol.md`](./sync-protocol.md) 定义；状态快照**只给手机读**，不参与桌面因果判定，出错的后果只是手机显示不对、重新拉取即可。
- 历史密钥快照的删除依赖 R2 生命周期规则的异步执行，实际删除可能比 30 天略晚 [待 S0 验证]；彻底删除的时间上界（`T_grace + max(PITR 30 天, T_snap)` ≈ 37 天）的承诺措辞以 [`threat-model.md`](./threat-model.md) 为准。

### 3.4 恢复（restore）路径（不为极端灾难增加云端复杂度）

| 场景 | 路径 |
| --- | --- |
| **DO 误操作 / 数据损坏（30 天内）** | DO PITR 回滚 → 新 `epoch` → 各桌面按 `op_id` 并集对账，把 DO 缺失的 op 与密钥记录补推回去（[§6 #2](#6-cloudflare-专属工程暗坑与防御清单必看)）。 |
| **DO 整体丢失 / 迁移** | 新建 DO（新 `epoch`）→ 任一桌面全量补推 op 历史与 `block_keys` / `key_material` / `shred_marks`；手机等待下一份状态快照。 |
| **客户端设备全失，但云端 DO 仍健在** | `"primary"` 空间凭部署级 `BOOTSTRAP_TOKEN` 调用 `POST /v1/devices/bootstrap`；M6 受邀空间凭「公开定位串 `mynote-space:v1:...` + 24 词派生的 Ed25519 挑战签名」调用 `POST /v1/spaces/recover/*` 自助注册新令牌（均可一键吊销全部旧设备）→ 24 词解封 `/v1/keys` 密钥环 → 从 `seq = 0` 常规 `pull` 零丢失恢复全部笔记。 |
| **极端双重灾难（所有桌面与云端 DO 同时损毁）** | 从 Cloudflare 控制台 / `wrangler` / `rclone` 下载对应前缀（M6 受邀空间由运营者按 `archives/ops/<space_id>/` 与 `archives/keys/latest/<space_id>.mnks` 导出交付）到本地 → 新桌面执行纯离线命令 `mynote restore --from-archive <local-dir> [--space-id <space_id>]`，凭 24 词恢复包重建本地库（Worker 不暴露任何 `/v1/archive/*` 归档下载接口）。 |

INV-RECOVERY（零设备 + 恢复包 + 本地导出的 R2 归档目录 → 恢复全部已归档未删除数据）作为 M1 准出门禁，定义见 [`eval-framework.md`](./eval-framework.md)。

---

## 4. 存储零知识与代码分发信任模型

明确「不做云端 MCP、Agent 全走本地 CLI + Skill」之后，原先纠结的 **E2EE ⚔️ 云端 MCP 悖论**彻底消失。为避免虚假安全感，我们严格区分**「被动存储泄露」**与**「主动前端代码分发」**两道信任边界。**本节只描述云端实现的事实，安全承诺的正式措辞以 [`threat-model.md`](./threat-model.md) 为准。**

1. **对被动存储与备份泄露零知识**：
   - DO 与 R2 中只有密文：op 信封只带 `key_id`、不带密钥；块内容由各块 BDEK 加密，BDEK 由 SMK（Tier 1）或 VKEK（Tier 2）包裹后存于 `block_keys`。服务端不持有 SMK / VKEK / 恢复包。信封字节布局、填充与 AAD **只在 [`data-structures.md`](./data-structures.md) 定义**。
   - 服务端为执行职责必然可见的元数据：`op_id`、`seq`、设备、时间、密文长度（已填充）、`key_id`（op 与密钥记录上都有，用于竞态校验）、`wrap_gen`、`not_before`、碎纸标记的状态与时间。`block_id` 与 `tier` 只在 `MNR1` 密文内，服务端**看不出**哪把密钥属于哪个块、哪些块在 Vault 中（时序侧信道见 [`threat-model.md`](./threat-model.md)）。
2. **诚实界定 Web 代码分发边界（桌面不受影响 vs 手机 PWA 受影响）**：
   - **桌面端（macOS / Omarchy 浏览器与 WebApp）加载的是本地 `mynote` 二进制内嵌的前端资源**，不从云端加载 JS/WASM，因此 Cloudflare 账号失守不能向桌面端投毒。
   - **手机 PWA 的前端静态资源由同一 Cloudflare Worker 下发**：若攻击者夺取 Cloudflare 账号写权限或部署流水线，可篡改静态资源，在你下次打开手机端时窃取 SMK，或在你输入 Vault 口令时截获它（D7）。因此手机端（Tier 1 与 Tier 2）的保证**不覆盖 CF 账户 / 部署流水线被攻破**的情形，详见 [`threat-model.md`](./threat-model.md)。
   - **缓解（部署规范，强制）**：
     - Cloudflare 账号开启 **FIDO2 硬件安全密钥 2FA**；
     - **部署只从 CI 走**：Worker 与静态资源只由 CI（GitHub Actions）用最小权限的 Scoped API Token 发布，本机不保留可发布的凭据，不做本地 `wrangler deploy`；
     - Service Worker 缓存固定版本，更新时在 UI 显示版本号与变更提示。
3. **设备级独立鉴权、配对与丢失处置**：
   - DO `devices` 表按设备维护独立令牌哈希与令牌范围；手机配对时只发放 `read` 令牌，丢失或被入侵时写不进、也删不掉任何东西（但仍能解密未碎纸的 Tier 1 内容）。
   - 配对流程（iOS 主流程为「粘贴配对码」或 PWA 内 `getUserMedia` 扫码）与配对凭据传递方式见 [`threat-model.md`](./threat-model.md)；
   - 设备遗失时执行 `mynote device revoke` 立即断连，并按 [`threat-model.md`](./threat-model.md) 的流程做密钥环轮换（重新包裹密钥表）。

---

## 5. 2026 成本与配额精算（Workers Paid，个人单用户场景）

按 **1 名重度开发者、2 台桌面写入 + 1 台只读手机、经本地防抖合并后日均上云 300–500 条操作（全量载荷、填充后均值约 1.2 KB）** 估算（与审查附录 A 同口径）。套餐额度来自审查附录 B 的核验，以官方定价页为准。

| 资源项 | 个人用量 | Workers Paid (\$5/月) 套餐内含 / 上限 | 落点评估 |
| --- | --- | --- | --- |
| **Workers Static Assets (PWA)** | 每日几十次页面加载 | 静态资源请求不计费 | **\$0** |
| **DO Requests** | 笔记 ~1,000 次/日 + M4 剪贴板（按日均 50 文本 + 50 图片）约 300 次/日 ≈ 3.9 万次/月 [估算]（WS 消息按 20:1 折算） | 100 万次/月 | 约 3.9% |
| **DO Duration** | 开启 Hibernation，~30–50 GB-s/日 [估算] | 400,000 GB-s/月 | < 0.4% |
| **DO SQLite 行写** | 笔记约 3–4.5 万行/月 + M4 剪贴板约 0.6 万行/月 [估算]（每 op 2–3 行，INV-SYNC-6 已放宽） | 5,000 万行/月 | 约 0.1% |
| **DO SQLite 行读** | pull 约 1 万行/日；密钥表全量比对约 150 万行/日；M4 剪贴板约 1 万行/日 [估算]；合计约 4,600 万行/月 | 250 亿行/月 | 约 0.2% |
| **DO SQLite 存储** | op 日志约 **220 MB/年**；密钥表约 `1.25 MB`；M4 1,000 条 `clip_items` 轻索引 + 缩略图约 `10–20 MiB` [估算] | 单 DO **10 GB**、账户不限；含 5 GB-月，超出按量计费 | **不做 GC 约可用 45 年** [估算]；约 20 年后才超出 5 GB-月内含额度 [估算] |
| **R2 存储与请求** | op 归档约 220 MB/年；密钥快照与状态快照数 MB；M4 `clip/blobs/` 硬上限 **`5 GiB` [保证]**（常规活跃 30 天图片约 `0.3–1.5 GiB` [估算]）；月 Class A ~1,500 次（0.15%）、Class B ~5,000 次（0.05%）、出口流量 **\$0** [估算] | 10 GB-月存储 + 100 万 Class A + 1,000 万 Class B 免费 | 即使剪贴板用满 5 GiB 上限，配合 10 年笔记归档仍落在 10 GB 免费层内 [估算]，**\$0** |

**结论**：
- 固定成本约 **\$5/月**（Workers Paid）+ 自定义域名约 \$10/年；正常使用下不会产生超额费用 [估算]。
- 存储随年限线性增长但远低于 10 GB 单 DO 上限，因此**不做 DO GC、不做 R2 多代快照**。若某天单 DO 用量逼近数 GB，再按数据触发重新评估。

### 5.1 规模估算依据

- 日上行：500 ops × 1.2 KB ≈ 0.6 MB/日 ≈ 220 MB/年 [估算]；10 GB ÷ 220 MB/年 ≈ 45 年 [估算]。
- 大块成本：300 KB JSON 经 zstd 压缩后约 30–60 KB；每天对大块做 50 次全量推送约 1.5–3 MB/日 [估算]，仍在量级之内，因此不需要 `SPAN_PATCH`。
- 新桌面全量 pull（第 1 年末）约 220 MB [估算]，桌面可接受；手机改用状态快照引导（[§3.3](#33-r2-布局归档快照与生命周期含-m6-类别前置多租户隔离)）。

### 5.2 Spend Management（支出告警）配置建议

Cloudflare 于 2026-11-13 推出 Spend Management（beta），可分别为 Workers 与 Durable Objects 设置账户级支出上限与告警（审查附录 B）。M1 部署时配置：

- **建议只开告警**（例如月度超额达 \$5 / \$20 时通知）。
- 若要设 DO 拦截上限，**务必设得很宽松**：一旦触发拦截，DO 的 SQL 写入、stub 调用与 alarm 都会被拒绝，后果是：
  - 同步停摆（数据仍在各桌面本地 outbox 中，不会丢失）；
  - **每日归档与碎纸 alarm 停止**，碎纸实际生效时间相应推迟、超出约 37 天的上界——拦截期间需人工关注。
- DO 上限不含存储费与订阅费；**R2 不在 Spend Management 覆盖范围内**，需在账单通知或定期用量检查中另行关注（本项目用量极小）。
- 告警配置本身纳入 S0 的 echo 中继 spike 验证。

### 5.3 M6 受控多租户成本精算与默认单空间硬配额（5–50 名受邀亲友场景，D11）

在 M6 邀请制无账号多租户模式下，每个受邀空间默认写入以下硬配额（签发 `mynote-invite:v1:` 时可按人单独覆写；运营者 `"primary"` 空间保持 `5 GiB / 1,000 条 / 30 天` 且无 `ops` 上限）：`max_devices = 12`（统计未吊销行，含 `pending_claim`）、`ops_quota_bytes = 256 MiB`、`clip_quota_bytes = 512 MiB`、`clip_max_items = 500`、`clip_ttl_ms = 14 天`。按 **20 名轻中度活跃亲友租户**（均值约为重度开发者用量的 50%）测算资源落点：

| 资源项 | 20 受邀空间估算总量 | Workers Paid（\$5/月）套餐内含 | 落点与极值护栏评估 |
| --- | --- | --- | --- |
| **DO Requests & Duration** | ~40 万次/月、`~10,000–15,000` GB-s/月 `[估算]`（开启 Hibernation + `INV-MT-IDLE-ALARM` 闲置零唤醒） | 100 万次/月、400,000 GB-s/月 | 约 40% / `< 4%`，稳居套餐内 `[估算]` |
| **DO SQLite 行读写** | 写 ~45 万行/月、读 ~4.6 亿行/月 `[估算]` | 5,000 万行写、250 亿行读 | `< 1%` / `< 2%`，套餐内 `[估算]` |
| **DO SQLite 存储** | 20 空间 × ~110 MB/年 ≈ `2.2 GB/年` `[估算]`；每空间受 `ops_quota_bytes = 256 MiB` 硬封顶 | 含 5 GB-月（超出约 \$0.20/GB-月） | 前 2 年套餐内；20 空间全部写满硬顶极限约 `5 GB`（超额 `< \$1/月`） `[估算]` |
| **R2 存储与请求** | 常规活跃（10–15 人 × 均值 `200–400 MiB`）约 `3–8 GB` `[估算]`；月 Class A `< 3` 万次（3%） | 10 GB-月 + 100 万 Class A + 1,000 万 Class B 免费（超出存储约 \$0.015/GB-月） | 10–15 人常规使用稳落免费层 `[估算]`；即便 20 人同时打满 `512 MiB` 剪贴板极值（约 `10 GiB` + 运营者 `primary`），R2 月超额存储费也仅约 **\$0.10–\$0.20/月 `[估算]`** |

---

## 6. Cloudflare 专属工程暗坑与防御清单（必看）

以下各条均为 Cloudflare Workers + Durable Objects 生产环境中的真实丢数、运行报错或账单陷阱，已在协议规范中强制编码防御：

1. **【防丢数红线 #1】Cloudflare Access / 代理的 `res.ok === true` 静默丢数据陷阱**：
   - *事故复盘*（源自 `durable-sync` 真实线上丢数事故）：若同步 API 挂在 Cloudflare Access 等登录网关后，Session 过期会返回 `302` 重定向至登录 HTML 页；浏览器 `fetch()` 默认跟随重定向并返回 `HTTP 200 (res.ok === true)`。如果客户端看到 `res.ok` 就清空本地 outbox，**这批离线笔记会被永久删除且毫无报错**！
   - *强制防御*：
     1. API 使用独立设备 Bearer Token（不走会 302 到 HTML 登录页的 Cookie 代理），并强制 `redirect: "manual"` + 校验 `Content-Type: application/json`；
     2. 只有当响应 JSON 明确包含 `{ ok: true, epoch: "<uuid>", acked: [{ op_id, seq }, ...] }` 时，才允许按 `acked` 列表逐条更新本地状态！密钥记录与碎纸标记的提交同样以明确 ack 为准——「换钥」时必须先拿到新 op 与新密钥记录的 ack，才能对旧密钥发碎纸。

2. **【防丢数红线 #2】DO 重置 / PITR 回滚后的 `epoch` 并集对账**：
   - *场景*：使用 Cloudflare 30 天 PITR 回滚 DO 或迁移自托管服务器后，服务端 `head_seq` 回退或更换 `journal_epoch`；且离线补推的旧操作在新 `epoch` 下会拿到全新的 `server_seq`。
   - *强制防御*（状态机定义见 [`sync-protocol.md`](./sync-protocol.md)）：客户端检测到 `epoch` 变化或 `head_seq < local_seq` 时立即冻结常规上行，按 `op_id` 求集合并集（**严禁先清空本地表**），再补推远端缺失的 op。
   - *密钥表同样要对账*：PITR 可能让 DO 丢失较新的密钥记录（桌面需按 2P-Set 补推，INV-KEY-LIVENESS），也可能让已置空的密钥「复活」——由于碎纸标记在各桌面也有副本，补推后 DO 启动时重算 alarm 会再次置空。

3. **【防运行时崩溃 #3】DO SQLite 单语句 100 绑定参数上限**：
   - *平台硬约束*：Cloudflare SQLite DO **每条 SQL 查询最多只允许 100 个绑定参数**。若一次批量 `push` 500 条 op 拼成单条多值 `INSERT`，会直接因超过 100 参数上限抛错失败！
   - *强制防御*：批量插入必须在 `ctx.storage.transactionSync(() => { ... })` 同步事务内单行循环执行（每次只绑定少量参数，进程内 SQLite 500 次循环约 1–2 ms [估算]）。二级索引在 Paid 额度下不再严格限制（INV-SYNC-6 已放宽），但仍只建查询真正需要的索引。

4. **【防账单爆炸与连接断损 #4】严防破坏 WebSocket Hibernation 与 `101` Upgrade 响应**：
   - 必须使用 `ctx.acceptWebSocket(server)` 而非旧版 `server.accept()`；
   - 必须使用 `ctx.setWebSocketAutoResponse(...)` 处理应用层心跳；
   - 不要在 DO 中保留未 resolve 的悬挂 Promise 或使用会阻断休眠的第三方 APM/Sentry 包装器；Worker 入口为 `/v1/*` 附加 `X-MyNote-Min-Version` / `X-MyNote-Latest-Version` 响应头时，必须跳过 `status === 101` 的 WebSocket 握手响应（用 `new Response(...)` 包装 `101` 响应会剥离 `res.webSocket` 导致升级失败）；
   - DO 被休眠回收后内存变量会清空，连接元信息（如 `device_id`、令牌范围）必须通过 `ws.serializeAttachment(...)` 持久化在 WebSocket 附件中。

5. **【防限额击穿 #5】客户端 Single-Flight + 本地合并 + 指数退避**：
   - 禁止每次敲键盘发一次 DO 请求！本地写入 SQLite 是即时的，同步上行采用 **普通编辑防抖 400–500 ms 本地合并 / 粘贴快车道 0–100 ms + 单飞锁（Single-Flight，同一时刻最多一个同步请求在途）+ 失败指数退避（1s → 2s → 4s → 最大 60s）**。

6. **【防单点灾难 #6】DO Alarm：每日 R2 归档 + 密钥快照 + 碎纸到期置空**：
   - 利用 `ctx.storage.setAlarm()` 每 24 小时把新增 op 密文追加归档到 R2 `archives/ops/`、写一份密钥快照到 `archives/keys/`；同一个 alarm 也负责碎纸到期置空（[§3.1](#31-极薄服务端职责清单f-12)）。**不删除任何 DO 行。**
   - alarm 是「至少一次」语义：归档按 `seq` 区间确定性命名、写前检查存在性；置空按 `key_id` 幂等。
   - 未删除的笔记同时拥有多份独立副本：macOS 本地 SQLite + Omarchy 本地 SQLite + Cloudflare DO SQLite（含 30 天 PITR）+ R2 op 归档与密钥快照 + 本地 `VACUUM INTO` 备份。

7. **【网络体验 #7】自定义域名 + WebSocket 降级**：
   - 不使用 `*.workers.dev` 作为生产同步域名，务必绑定自定义域名并开启合理的 TLS/HTTP3；
   - WebSocket 断开时自动静默降级：桌面「写后即推 + 切前台即拉 + 60 秒低频轮询」，手机「切前台即拉」。

8. **【防同步停摆 #8】Spend Management 拦截会同时停掉 alarm**：
   - 拦截触发后 DO SQL 写入、stub、alarm 全部被拒，归档与碎纸都会推迟。因此只开告警或设宽松上限（[§5.2](#52-spend-management支出告警配置建议)）。
9. **【防 128 MB Worker OOM、子请求上限与大对象污染 #9（M4，D8 / D8′）】大剪贴板图片必须流式直写 R2 并分批删除，严禁 Base64 进 DO SQLite**：
   - Cloudflare Worker 单实例内存硬上限为 **128 MB**、单次请求子请求上限为 **1,000 次**，SQLite DO 单行上限为 **8 MB**；若把图片放进 DO SQLite 并经 JSON Base64 返回，会直接打穿 Worker 与手机 Safari 内存且污染 30 天 DO PITR；若在清空 1,000 条时逐键循环调 `R2.delete(key)`，单次清理将触及 Worker 子请求上限；
   - *强制防御*：`PUT /v1/clip/blob` 必须在完成两段硬配额校验与 `Content-Length ≤ 10.5 MiB` 校验后直接把 `req.body`（`ReadableStream`）流式写入 R2，`GET /v1/clip/:clip_id/blob` 直接返回 `new Response(obj.body)`，严禁调用 `req.arrayBuffer()` 或把原图 Base64 拼进 JSON；批量清理 R2 时必须分块调用 `ARCHIVE_BUCKET.delete(keys.slice(i, i + 1000))`（最多 1,000 键/次）；DO `clip_items` 仅存轻元数据、≤ `64 KiB` 小文本与 ≤ `16 KiB` 缩略图。
10. **【防僵尸 DO 计费放大与跨租户串写 #10（M6，D11）】**：
    - *平台陷阱*：一旦 Worker 入口将请求动态路由至 `env.SYNC_DO.idFromName(space_id)`，如果 `SyncJournalDO` 构造函数无条件执行 `CREATE TABLE` 或 `setAlarm()`，外部遍历随机 `space_id` 就会创建成千上万个永久计费并每日自唤醒的僵尸 DO！
    - *强制防御*：① Worker 边缘在调用 `idFromName` 之前必须用 `K_route` 常量时间验签 `space_id` MAC（未通过直接 `401`，零 DO 唤醒）；② `SyncJournalDO` 构造函数严禁无条件建表或设 Alarm，未激活空间（`space_initialized != '1'`）除双重验签通过的 `POST /v1/spaces/create` 外立即短路返回，保持 0 字节持久存储；③ 所有 R2 键必须由服务端强拼接当前 DO 自身的 `this.spaceId`，严禁采用客户端请求传入的路径片段。

---

## 7. 技术栈与开发语言划分（Worker 用 TS，本地核用 Rust）

| 模块 | 推荐技术栈 | 理由 |
| --- | --- | --- |
| **云端 Worker (`cloud-cf/`)** | **TypeScript + Wrangler + SQLite DO + R2** | 1. Cloudflare 的 `ctx.storage.sql`、WebSocket Hibernation 与 DO Alarm 是 **TypeScript 一等公民**，`workers-rs` 在新 API 与本地 `miniflare` 调试体验上明显滞后；<br>2. M1 盲密文中继 `< 500` 行 TS [目标]（M2 含碎纸状态机约 `500–700` 行 [估算]），不在云端跑任何密码学或业务合并逻辑；<br>3. 「两份实现」的风险用 [§9](#9-测试真实-worker-契约测试与-dst-共用场景) 的契约测试兜住。 |
| **本地无 I/O 核心与存储 (`crates/`)** | **Rust**（Sans-I/O `mynote-core` + `rusqlite` + `clap`） | 1. `mynote-core` 纯同步状态机零异步依赖，`zeroize` 安全擦除；<br>2. 解密、Argon2id 与渲染所需部分编译为 **WASM** 供手机只读 PWA 使用（体积与 iPhone 上的 Argon2id 耗时由 S0 实测）。 |
| **Web / PWA 前端 (`web/`)** | **TypeScript + `mynote-wasm`**（桌面另含编辑器） | 编译产物服务两处：<br>- 嵌入桌面本地 `mynote` 二进制（macOS / Omarchy 均通过 `http://localhost:<port>` 加载同一份资源，永不加载远端代码）；<br>- 手机只读子集（解密、渲染、复制、Vault 解锁，无编辑器）由 **CI** 部署到 **Workers Static Assets**（信任边界见 [§4](#4-存储零知识与代码分发信任模型)）。 |

---

## 8. 逃生舱设计（反厂商锁定）

因为架构是 **Local-First + 盲密文标准化接口契约**，未来脱离 Cloudflare 的成本极低：

### 标准化同步与密钥中继契约（Cloudflare 与自建 VPS 通用）

语义以 [`sync-protocol.md`](./sync-protocol.md) 为准，请求 / 响应形状以 [`interface-contracts.md`](./interface-contracts.md) §4 为准；下表只列云端需要实现的端点与令牌范围。

| 接口 | 令牌范围 | 作用 |
| --- | :---: | --- |
| `POST /v1/sync/push` | `read-write` | 幂等追加盲加密 `ops[]`（需 BDEK 的带明文 `key_id`，其余为 `null`），可同批携带密钥记录 / 撤销 / 碎纸标记，按 §3.1 #9a 顺序（「密钥记录 → 撤销 → op → 标记」）校验并原子提交；返回 `{ ok, epoch, acked, head_seq }` |
| `GET /v1/sync/pull?since=<seq>&limit=<n>` | `read` | 按 `seq` 分页拉取密文日志 |
| `GET /v1/sync/ws` | `read` | WebSocket 唤醒通知（只含 `epoch`、`head_seq`，不携带 op） |
| `GET / POST /v1/keys` | 读：`read`；写：`read-write` | 拉取 / 更新 `block_keys` 记录（只创建或更高 `wrap_gen` 重封）与 `key_material`（`keyring` / `vault_header`，只接受更大 `gen`） |
| `POST /v1/keys/shred`、`/cancel`、`/confirm` | `read-write` | （M2）发起碎纸标记（校验 `T_grace_min`、批量阈值）/ 撤销 / 确认超阈值的待确认项 |
| `GET / PUT /v1/snapshots/state` | 读：`read`；写：`read-write` | （M2）获取 / 发布手机状态快照（同一 `epoch` 内 `covers_seq` 单调，保留 2 份） |
| `POST /v1/devices/bootstrap` | `BOOTSTRAP_TOKEN` | 凭部署环境变量注册首台 `read-write` 桌面（或全桌面丢失后重新接入并可选吊销旧设备） |
| `POST / GET / PATCH / DELETE /v1/devices[/:id]`、`POST /v1/devices/:id/refresh` | `read-write` | 发起一次性领取配对或密钥刷新（TTL 10 分钟；M6 校验 `max_devices` 与 `pr_${space_id}_` 前缀）/ 列出（含在线态与空间配额）/ 改名 / 吊销设备（`INV-MT-NO-SELF-LOCKOUT` 禁删最后一台活跃 `read-write` 桌面） |
| `POST /v1/devices/pair-claim` | 无需令牌（凭自路由或 128 位 `pair_id`） | 一次性领取：首次领取即激活设备并删除暂存记录，再次领取或过期返回 404 |
| `POST /v1/spaces/create`、`POST /v1/spaces/recover/challenge`、`POST /v1/spaces/recover/bootstrap` | 离线邀请码 HMAC / 24 词 Ed25519 挑战签名 | （M6，D11）受控无账号多租户空间一次性激活（写入空间配额与 `space_owner_pk`）及全设备丢失纯内存挑战-应答自助重连 |
| `POST /v1/clip`、`PUT /v1/clip/blob`、`GET /v1/clip`、`GET /v1/clip/:id/blob`、`POST /v1/clip/prune`、`DELETE /v1/clip[/:id]` | 写：`read-write` / `read+clip` / `clip-write`；读：`read-write` / `read+clip` / `read`；删/清理：`read-write` / `read+clip` | （M4，D8 / D8′）独立图文剪贴板滚动中继通道（`primary` `1,000 条 / 30 天 / 5 GiB`，M6 受邀默认 `500 条 / 14 天 / 512 MiB`）：小文本写 DO、图片/长文本流式读写 R2 `clip/blobs/`、支持按规则 `prune` 与作用域 `DELETE`、`ephemeral: true` 零写库纯内存 WS 直推 |

**随时脱离 Cloudflare 的 3 步逃生路径**：
1. Mac 和 Omarchy 本机始终存着完整的本地 SQLite 数据库（全量 op 历史、密钥表与物化状态）；
2. 仓库内可随时提供一个极简的 Rust 独立服务端实现上述接口（本地 SQLite + 本地文件目录代替 R2、定时器代替 DO alarm），并**跑同一套契约测试**（[§9](#9-测试真实-worker-契约测试与-dst-共用场景)）；
3. 迁回自建 VPS 或家用 NAS 时，只需修改各端 `sync_url`，首次重连检测到新 `epoch` 后自动触发 [§6 #2](#6-cloudflare-专属工程暗坑与防御清单必看) 的集合并集对账，桌面补推全量历史与密钥表。

---

## 9. 测试：真实 Worker 契约测试与 DST 共用场景

针对 F-12「DST 证明的是模型，而不是线上代码」：Rust 侧 DST 里的模拟服务端与 TypeScript Worker 是两份实现，因此**同一套场景文件**要同时驱动两边。门禁的正式定义见 [`eval-framework.md`](./eval-framework.md)。

- **运行环境**：在 workerd / miniflare（如 `@cloudflare/vitest-pool-workers`）中运行**真实 Worker 代码**，包括 SQLite DO、Hibernation WebSocket、DO alarm 与本地 R2 模拟；时间与 alarm 由测试驱动推进。
- **共用场景**：场景文件（请求序列 + 期望响应）放在仓库共享目录；Rust DST 用它驱动模拟服务端，契约测试用同一文件以 HTTP/WS 驱动真实 Worker，断言响应一致。
- **必须覆盖的场景**：
  - 幂等重推（同一 `op_id` 返回同一 `seq`）、分页边界、`epoch` 变更（重置 DO 后新 `epoch`）；
  - `read` 令牌对 `push` / 密钥与 `key_material` 写入 / 碎纸 / 撤销 / 确认 / 状态快照发布 / 发起配对返回 403；吊销令牌被拒；
  - **INV-GRACE（M2）**：`grace_ms < T_grace_min` 被拒；滚动 24 小时内第 `N+1` 个碎纸标记进入待确认且不计时，确认后按 `confirmed_at_ms + max(grace_ms, T_grace_min)` 正确起算；
  - **密钥竞态（M1 验 `KEY_UNKNOWN`，M2 全套）**：`SHRED_STALE`（本批之前该 `key_id` 已存在 `seq > seen_seq` 的远端 op）、`KEY_PENDING_SHRED`（引用待删密钥的 op 被拒；同批先撤销则接受；同批先写旧钥 op 再写换钥 op 最后挂旧钥碎纸标记则接受）、`KEY_SHREDDED` / `KEY_UNKNOWN`（无 BDEK 的 op 传 `key_id: null` 正常放行）；任一失败整批回滚、不分配 `seq`；同批「密钥记录 → op」可被接受；
  - **引导与一次性领取配对 / 刷新**：`BOOTSTRAP_TOKEN` 注册首台桌面；10 分钟 TTL 到期删除（未激活的预注册设备同步清理）、首次领取即删除（第二次 404）、服务端不接触明文 `device_token`、`read` 令牌发起配对返回 403；
  - alarm：未到期不置空、到期置空 `key_record`、已撤销不置空、重复触发幂等、DO 重启后重算 alarm；到期后撤销返回 `410 KEY_SHREDDED`；
  - `block_keys` 与 `key_material`：只创建或接受更大代际重封（同内容幂等、同代际不同内容 409）；
  - 归档：按 `epoch` + `seq` 区间追加、重试不重复、**不存在任何归档读写 / 删除 / 覆盖路由**；`latest.mnks` 与 `history/` 快照内容与已置空状态一致；
  - 状态快照（M2）：同一 `epoch` 内 `covers_seq` 不增则拒绝、新 `epoch` 重置、只保留 2 份；
  - WS 唤醒帧不包含 op 内容；
  - INV-RECOVERY 端到端：从模拟 R2 导出的本地归档目录 + `latest.mnks` + 恢复包离线恢复全部已归档未删除数据。
- R2 生命周期规则与 Spend Management 无法在 miniflare 中模拟，由 S0 在真实 CF Paid 账户上验证一次并记录。

---

## 10. 分阶段落地路线（云端切片）

总路线图以 [`architecture-proposal.md`](./architecture-proposal.md)（审查 §9.11）为准，此处只列云端需要交付的部分：

- **S0 — echo 中继 spike（CF Paid，约 100 行 [估算]）**：令牌范围（`read` / `read-write`）、WebSocket Hibernation、Spend Management 告警、DO alarm 定时置空、R2 生命周期规则、R2 Bucket Lock 可用性。
- **M1 — 桌面双端 E2EE 同步底座（预算 `< 500` 行 TS [目标]）**：
  - `cloud-cf/`：幂等 push（含 `KEY_UNKNOWN` 校验） / 分页 pull / `epoch` / WS 唤醒；`block_keys` 与 `key_material` 存储及全量列表（BDEK + 信封 `key_id` 是 M1 线格式）；`BOOTSTRAP_TOKEN` 引导与一次性领取配对 / 刷新；**无状态快照、无 `shred_marks`、无 GC**；
  - DO 每日 alarm：op 密文追加归档（永久）+ 密钥表快照（`latest.mnks` + 30 天 `history/` 生命周期），供离线 `restore --from-archive <local-dir>` 使用；
  - 只从 CI 部署；部署时配置 Spend Management 告警；
  - 门禁：真实 Worker 契约测试（与 DST 共用场景）、INV-RECOVERY。
- **M2 — 手机只读 + Vault + 碎纸**：
  - `read` 令牌范围手机接入、手机状态快照接口（同一 `epoch` 内 `covers_seq` 单调、保留 2 份）、PWA 静态资源经 CI 发布（Service Worker 固定版本 + 版本号）；
  - `shred_marks`：`T_grace_min` 校验、批量阈值与确认、撤销、`#9a` 竞态校验、DO alarm 到期置空（对 M1 期间删进回收站的存量块一次性豁免阈值补建标记）；INV-GRACE 进契约测试门禁。
- **M3 — 渲染与打磨**：云端无新增职责。
- **S-Clip & M4 — 独立图文剪贴板通道（D8 / D8′，`cloud-cf/src/` 总计 `1,025` 行 TS `[已测]`）**：
  - `S-Clip-5`：在 `workerd` 与真实 CF 账号验证 `PUT /v1/clip/blob` 流式写 `10 MiB` 密文至 R2 `clip/blobs/` 不触发内存超限，并配置 `clip/blobs/` 前缀生命周期规则（初版 8 天，D8′ 随 30 天 TTL 放宽至 **31 天** `expire-clip-blobs-31d`，确认与 `archives/ops/` Bucket Lock 互不干扰）；
  - `M4a` + `D8′`：扩展 `devices.scope`（四态）与 `key_material.kind`（新增 `'clip_key'`），实现 `clip_items` `1,000 条 / 30 天 TTL` 滚动索引、`5 GiB` R2 硬配额护栏（`507 CLIP_QUOTA_EXCEEDED`）、`/v1/clip*` 常规与流式 R2 路由、`POST /v1/clip/prune`、作用域 `DELETE /v1/clip`、`≤ 256 KiB` 零写库 `ephemeral` WS 广播、超限/清理/alarm 分批 `R2.delete(keys[])`、`INV-CLIP-ISOLATION` 与 `SEC-09` `workerd` 契约测试；
  - `M4b`：云端无新增职责（纯桌面客户端后台监听）。
- **M5 — Windows 一等桌面平台与 `wasmi` 双宿主插件（D9 / D10）**：云端 **`0 LOC` 改动 `[保证]`**（`cloud-cf/src/` 保持 `<= 1,050` 行门禁不变）。
- **M6 — 受控无账号多租户与设备生命周期管理（D11，预算 `<= 1,250` 行 TS `[目标]`）**：
  - `Slice 1`：`GET /v1/devices` 增加 `online`/`is_current`/`status`/`space_quota`，`PATCH /v1/devices/:id` 改名，`DELETE /v1/devices/:id` 落实 `INV-MT-NO-SELF-LOCKOUT`（`409 LAST_ADMIN_DEVICE_REFUSED`）、`?confirm_self=true` 与未认领票据物理清理；
  - `S-MT-1`（限时 Spike）：在 `spikes/` / `workerd` 验证原生 WebCrypto `Ed25519` 与 Rust 签名互通、惰性 DO 零写库零 Alarm 行为与 `INV-MT-IDLE-ALARM`；
  - `Slice 3`：拆分 `index.ts` / `space.ts` / `wire.ts`，落地单一 `SPACE_MASTER_SECRET` 派生的边缘自路由校验、`ALLOW_LEGACY_PRIMARY` 零停机兼容、惰性 DO 初始化、`POST /v1/spaces/create`、`POST /v1/spaces/recover/*`（纯内存挑战 Map）、R2 类别前置路径隔离、单空间硬配额、`cloud-cf/scripts/issue-invite.ts` 离线签发脚本及 `SEC-MT-01..04` 契约测试。
- **D13 — 边缘客户端版本协商与最小版本门禁（实测 `1,238/1,250` 行 TS `[已测]`，`workerd` 契约测试 `23/23` `[已测]`，严守 `<= 1,250` 行 `[目标]`）**：
  - Worker 入口新增零 DO 唤醒 `426 CLIENT_UPGRADE_REQUIRED` 硬门禁（兼容 `MIN_CLIENT_VERSION <= 0.6.0` 无头存量请求）与非 `101` `/v1/*` 响应头 `X-MyNote-Min-Version` / `X-MyNote-Latest-Version` 顺风车；`deploy-cloud.yml` 每次部署自动提取 `Cargo.toml` 版本并传入 `--var LATEST_CLIENT_VERSION:"$VER"`。

---

## 11. 已移除 / 推迟的机制（2026-11-24 / 2026-11-28 修订）

依据 [第一性原理审查](../review/2026-11-24-first-principles-review.md)：

- **DO 活跃水位滑动窗口 GC、700 MB 警戒线**：已移除。Paid 单 DO 10 GB，约 45 年无需 GC [估算]（§9.5、§9.7，D4）。
- **R2 `K=5` 多代快照 + `prev_snapshot_id` CAS、`snapshot_meta`**：已移除，改为只给手机读的状态快照（无 CAS、保留 2 份）（§9.2、§9.7，D1）。
- **`purge_op_ids` 原地墓碑擦除**：已移除。op 密文永不删除，删除只通过加密碎纸作用于密钥（§9.3，D2′）。
- **旧版写入 DO SQLite 且声称零 PITR 的 `ephemeral_clips`（`/v1/sync/ephemeral-clip`）**：已永久废弃（F-06）；2026-11-27 拍板 **D8**（2026-11-28 **D8′** 修订）改为独立图文通道（云端 `1,000 条 / 30 天 / 5 GiB` 硬护栏 + R2 流式大对象 0 DO PITR + 桌面无限归档 + 可轮换 `ClipKey` + 零写库 `--ephemeral` WS 直推，见 §3.1 #14、§3.3、§10）。
- **`vault_keys` / `vault_key_slots` 同步端点、`MNK1`、`key_seq`**：已移除，由独立密钥表 `block_keys` + `shred_marks`（2P-Set）取代（§9.3，D2′）。
- **云端 `/v1/archive/*` 下载接口**：已移除。极端双重灾难直接从 CF R2 下载对应前缀目录走纯离线 `restore --from-archive <local-dir>`；仅设备全失而 DO 健在时，`"primary"` 空间凭 `BOOTSTRAP_TOKEN`、M6 受邀空间凭 24 词 Ed25519 挑战签名 `/v1/spaces/recover/*` 直接从 DO 拉回。
- **加密图片附件（`blobs/`、`/v1/blobs/:sha256`）**：推迟至按数据触发的待办（届时每附件独立随机 `BlobKey` 存入块正文结构，避免块换钥时损坏存活附件）。
- **WebSocket 携带 op（≤16 KB 顺风车）**：推迟；WS 只发唤醒通知。触发条件：跨端粘贴 p95 > 1 s 且瓶颈确认在多出的那次 pull（§9.11、F-12）。
- **手机 Local-First 写路径（outbox、push、冲突合并）**：已移除，手机为只读 PWA（§9.2，D1）。
- **`SPAN_PATCH` 载荷**：已移除，op 只用全量载荷（§9.4，D3）。
- **「Workers Free \$0/月」成本前提**：已改为 Workers Paid 约 \$5/月 + 支出告警（§9.5，D4）。
- **iOS 上以系统相机扫 URL `#fragment` 二维码为配对主流程**：已改为粘贴配对码或 PWA 内扫码（F-15、§9.2）。
- **本地 `wrangler deploy` 发布**：改为只从 CI 部署（§9.10，D7）。
