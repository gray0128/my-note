# 去中心化中继、局域网直连与指定主设备同步方案

本文盘点 `my-note` 对 Cloudflare 的依赖边界，对比 Syncthing、RustDesk、Tailscale DERP、`iroh` 与同类本地优先加密软件，并给出解耦「空间协调权威」与「传输中继」的演进方案。核心结论如下。第一，密码学信封、因果图物化与密钥合并已脱离平台绑定，当前耦合集中在 `SyncJournalDO` 单写者协调状态与同源托管。第二，类似 RustDesk `hbbr` 或 Syncthing `strelaysrv` 的零存储纯字节流中继无法单独支撑异步笔记与剪贴板同步，原因是笔记本休眠时间差、移动端后台冻结以及 24 小时受控碎纸时钟均需要可达的状态锚点。第三，推荐按「可移植 Space Hub + 局域网直连优先 + 可选极简公网中继」演进，保持现有 `MNB1`/`MNS1`/`MNC1`/`MNP1` 密文格式与 `cloud-cf` 托管模式兼容。

## 1. 现有 Cloudflare 依赖全景与职责剥离矩阵

### 1.1 运行时与平台特性盘点

`cloud-cf/src/` 共 1,238 行 TypeScript（[index.ts](../cloud-cf/src/index.ts) 986 行、[space.ts](../cloud-cf/src/space.ts) 158 行、[wire.ts](../cloud-cf/src/wire.ts) 94 行，接近 `1,250` 行预算），配置见 [wrangler.jsonc](../cloud-cf/wrangler.jsonc) 与 [cloud-cf/README.md](../cloud-cf/README.md) `[已证实]`。

| 平台特性 | 位置 | 实际职责 | 职责归属 |
| :--- | :--- | :--- | :--- |
| Workers Edge 门禁 | [index.ts](../cloud-cf/src/index.ts)、[space.ts](../cloud-cf/src/space.ts) | 校验 `X-MyNote-Client-Version`（低版本返 `426`，0 次 DO 唤醒）并注入非 `101` 版本响应头；验签 `SPACE_MASTER_SECRET` 派生的路由/邀请 HMAC，非法返 `401` | 边缘门禁与多租户路由 |
| Durable Objects SQLite | [wrangler.jsonc](../cloud-cf/wrangler.jsonc)、[index.ts](../cloud-cf/src/index.ts) | 每空间 9 张表（`journal_meta`、`devices`、`pairing_tickets`、`ops`、`block_keys`、`shred_marks`、`key_material`、`phone_snapshots`、`clip_items`），经 `transactionSync` 承担单调 `seq`、CAS 与配额仲裁，单 SQL `<= 100` 参数 | 核心协调与日志存储 |
| DO `alarm()` | [index.ts](../cloud-cf/src/index.ts) | 四路复用定时器：到期 `shred_marks` 转 `executed` 并抹除 `key_record`、清理过期票据、清理过期剪贴板及 R2 键、每日归档 `MNA1`/`MNKS`；全空闲时停用 | 后台任务与碎纸时钟权威 |
| DO WebSocket Hibernation | [index.ts](../cloud-cf/src/index.ts) | 免唤醒回 `"ping"` 至 `"pong"`，用 `serializeAttachment` 存上下文，广播 `wake`/`clip_wake`/`clip_cleared`/`device_revoked`，以及零落盘内存直推 `clip_ephemeral` | 纯传输唤醒与瞬时转发 |
| R2 与生命周期 | [space.ts](../cloud-cf/src/space.ts)、[cloud-cf/README.md](../cloud-cf/README.md) | 经 `FixedLengthStream` 流式读写剪贴板（`<= 10.5 MiB`）、手机快照（`<= 16 MiB`）与冷归档；配 30 天历史密钥与 31 天剪贴板孤儿前缀过期规则 | 大对象存储与冷归档 |
| Workers Static Assets | [wrangler.jsonc](../cloud-cf/wrangler.jsonc)、[index.ts](../cloud-cf/src/index.ts) | 同源托管 `web/dist-pwa` 并注入 `connect-src 'self' wss://<host>` CSP；服务端无 CORS `OPTIONS` 预检及 `Access-Control-Expose-Headers` | PWA 托管（锁死同源） |
| Secrets 与 30 天 PITR | [cloud-cf/README.md](../cloud-cf/README.md)、[keys.rs](../crates/mynote-core/src/keys.rs) | `BOOTSTRAP_TOKEN` 与 `SPACE_MASTER_SECRET` 管准入；30 天 PITR 决定 `~37d` 碎纸残留上限、禁止 `ephemeral` 落盘及客户端 `executed_tombstones` 防复活 | 准入控制与回滚假设 |

`/v1/*` 线协议中仅 `POST /v1/clip`（`ephemeral: true`）与 `GET /v1/sync/ws` 唤醒属纯传输；其余同步、密钥、碎纸、快照与设备路由均依赖单写者 SQLite 事务 `[已证实]`。

### 1.2 `mynote-core` 已去中心化层与单协调器耦合点

[crypto.rs](../crates/mynote-core/src/crypto.rs)、[materialize.rs](../crates/mynote-core/src/materialize.rs) 与 [keys.rs](../crates/mynote-core/src/keys.rs) 已具备无中心交换律 `[已证实]`。

- **作者绑定信封**。`MNS1` AAD 绑定 `(smk_kid, op_id, author_device_id, key_id)`，不含 `seq` 或 `journal_epoch`，他人密文可原样转发或救援重推。
- **全量因果图物化**。`materialize_block` 与 `materialize_buffer` 按 `op_id` 去重，依 `parent_op_ids` 求极大叶子并以 `(Hlc, OpId)` 排序，乱序与重复投递均收敛。
- **2P-Set 密钥表**。`KeyTableState::merge_from` 满足交换、结合与幂等律，`digest()` 不含 `seen_seq`。
- **物理隔离剪贴板**。`MNC1` 使用纯客户端 ULID `clip_id > since_id` 游标，不依赖笔记 `seq`。

真正绑定单一 `(journal_epoch, seq)` 协调器的耦合共 6 处 `[已证实]`。

| 耦合点 | 主要文件 | 依赖机制 | 解耦处理方式 |
| :--- | :--- | :--- | :--- |
| `last_seq` 与 `server_seq` | [sync.rs](../crates/mynote-core/src/sync.rs) | 兼作拉取游标、Outbox 标记及 `is_remote_key_trashed_by_delete` 过滤条件 | Hub 分配 `seq` 时语义不变；无主直连 op 保持 `server_seq = None` |
| `journal_epoch` | [sync.rs](../crates/mynote-core/src/sync.rs)、[sync_apply.rs](../crates/mynote-store/src/store/sync_apply.rs) | 纪元变更或 `head_seq < last_seq` 时清空旧 `server_seq` 并走 `op_id` 集合并集重对账 | 直接复用为主设备切换（Hub Failover）收敛机制 |
| Bootstrap Gate | [sync.rs](../crates/mynote-core/src/sync.rs) | 首次追平 `has_more == false && keys_match` 前禁止改写远端实体 | 首次同步连向完整 Space Hub 即可满足 |
| 碎纸时钟与 `seen_seq` | [sync.rs](../crates/mynote-core/src/sync.rs)、[index.ts](../cloud-cf/src/index.ts) | 禁客户端凭本地时钟将 `scheduled` 转 `executed`；服务端查 `seq > seen_seq` 拦 `409 SHRED_STALE` 并守 `>= 24h` / 20 项确认 | 仅由 Space Hub 执行定时器与仲裁，不下放给盲中继 |
| `MNP1` 手机快照 | [snapshot.rs](../crates/mynote-core/src/snapshot.rs) | 头部 AAD 绑定 `(journal_epoch, covers_seq)`，手机仅拉取 `(covers_seq, head_seq]` 尾部 | 由 Hub 或已追平桌面按既有格式生成 |
| 设备生命周期与配对 | [index.ts](../cloud-cf/src/index.ts)、[daemon_devices.rs](../crates/mynote-cli/src/daemon_devices.rs) | 维护 `devices` 令牌哈希、4 态 Scope、`409 LAST_ADMIN_DEVICE_REFUSED`、10 分钟 `pair_id` 与恢复挑战 | 内聚至 Space Hub；反向中继仅透传或缓存短期票据 |

## 2. 同类软件与协议横向调研

### 2.1 架构对比

| 系统 | 发现与寻址 | 中继数据驻留 | 异步离线方案 | PWA 与 iOS 兼容 | 自托管复杂度 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| [Syncthing](https://docs.syncthing.net/specs/bep-v1.html)（BEP v1 + `strelaysrv`） | 局域网 UDP `21027` + `stdiscosrv` | 零存储 TCP 密文拼接，免 CA 证书哈希认证 | 常驻 [`receiveencrypted`](https://docs.syncthing.net/users/untrusted.html) 加密存储节点 | 无后台 iOS 客户端；浏览器无法直连裸 BEP | 低，但文件级同步易生冲突副本 |
| [RustDesk](https://rustdesk.com/docs/en/self-host/)（`hbbs` + `hbbr`） | `hbbs` 注册打洞 + Direct IP | 零存储双向流转发，`crypto_box` 加密 | 无（实时控屏要求双端同时在线） | 需额外 WS 端口（`21118`/`21119`） | 低（双静态二进制） |
| [Tailscale DERP](https://tailscale.com/blog/how-nat-traversal-works) / [`iroh`](https://www.iroh.computer/docs/concepts/relay) | mDNS + STUN/QAD + Pkarr/DNS | 零存储内存包队列，`TCP 443` HTTPS/WS | 需上层另建持久化节点 | `iroh` 在 WASM 下退化为重型 `wss://` | 中（自建 `derper` 或 `iroh-relay`） |
| [Anytype](https://tech.anytype.io/any-sync/overview)（`any-sync`） | mDNS 直连（`yamux`/QUIC） | `any-sync-node` 缓冲加密 DAG | 依赖三类后端节点；Local-Only 断跨网 | 原生 App 绕开浏览器限制 | 高（Mongo + Redis + MinIO + 4 个以上服务） |
| [Obsidian LiveSync](https://github.com/vrtmrz/obsidian-livesync) | 手填 HTTPS CouchDB | CouchDB 持久存储修订树 | 服务端常驻多主复制 | 需公网 CA 证书与 CORS | 中（CouchDB 需 compaction） |
| [SimpleX SMP](https://github.com/simplex-chat/simplexmq/blob/stable/protocol/simplex-messaging.md) | `smp://fingerprint@host` 单向队列 | 固定 16 KB 帧有界 FIFO，无账号 | 全端 `ACK` 或 TTL 到期即物理删除 | 需独立客户端或 WS 桥接 | 低（单二进制无全局状态库） |
| [LocalSend](https://github.com/localsend/protocol) / [KDE Connect](https://invent.kde.org/network/kdeconnect-kde) | 组播 `224.0.0.167:53317` / `1716` + mDNS | 无公网中继，自签 TLS 指纹钉扎 | 无（纯前台即时传输） | iOS 禁后台读剪贴板与监听 | 极低（零服务端） |

### 2.2 关键约束与取舍

**纯无状态流中继无法单独满足异步同步** `[架构推论]`。RustDesk `hbbr` 假设被控端在线，而笔记与剪贴板常见场景是桌面写完立即合盖或 iOS 快捷指令瞬时推送。即便 Syncthing 也靠常驻 `receiveencrypted` 节点（`AES-SIV` 加密路径 + `XChaCha20-Poly1305` 分块）解决离线时间差，而非让 `strelaysrv` 落盘。

**不宜将 `iroh` 引入核心同步层** `[已证实]`。引入 `iroh` 会拉入 `noq`、`netwatch`、`portmapper`、`hickory-resolver` 与 `pkarr` 等约 120 至 180 个 crate，LTO strip 后二进制净增约 2.5 至 4.5 MiB。更受限的是浏览器 `WebTransport` 强制 WebPKI 证书，`serverCertificateHashes` 限定自签证书有效期 `<= 14` 天；`iroh` 在 `wasm32` 下退化为重型 `wss://` 客户端，且无法兼容无 JIT 单文件 [mynote-clip-push.js](../deploy/ios-shortcuts/mynote-clip-push.js)。复用既有 `axum`、`reqwest`、`tokio-tungstenite` 与 `rustls` 走 `TCP 443` HTTPS/WSS，更利于穿透企业代理与七层网关。

**PWA 与 iOS 快捷指令的局域网硬边界** `[已证实]`。[pwaApp.ts](../web/src/pwa/pwaApp.ts) 的 `validateSyncUrl` 强制 `https:`（仅豁免 `localhost` 与 `127.0.0.1`），符合 W3C Secure Contexts 与 Mixed Content 规则。iOS/macOS Safari WebKit 未实现 Chrome Local Network Access 的私网 `ws://192.168.x.x` 豁免。公共 CA 禁签 `192.168.0.0/16` 或 `.local` 证书；自签证书下子资源 `fetch()`/`WebSocket` 静默报 `ERR_CERT_AUTHORITY_INVALID` 且 JS 无法钉扎证书。iOS 快捷指令 `URLSession` 无忽略自签 SSL 开关，iOS 锁屏数秒即冻结 PWA 后台 WS。因此移动端只能作为主动短连接客户端，接入以下四类方案之一。

1. **Tailscale `*.ts.net`（推荐）**。DNS-01 自动签发 Let's Encrypt 证书，局域网自动直连打洞，蜂窝网漫游零证书配置；代价是移动端需常开 Tailscale 且域名进入 CT 日志。
2. **同源托管 PWA + `mkcert` 本地根 CA**。彻底规避混合内容与跨域；代价是每台 iOS 须导入描述文件并开启完全信任，DHCP 换 IP 会使证书 SAN 失效。
3. **自有域名 ACME DNS-01 指向私网 IP**。无需装根 CA 或 VPN，但需在路由器（`dnsmasq`/OpenWrt/Pi-hole）放行 `rebind-domain-ok`。
4. **远期原生移动端客户端**。原生 Socket 绕开浏览器限制，可复刻 LocalSend 的 mDNS 加二维码指纹钉扎。

## 3. 分层演进架构：Space Hub 与传输中继解耦

系统拆分为三层。密码学内核（`MNB1`/`MNS1`/`MNC1`/`MNP1` 与 `KeyTableState`）零改动；「Space Hub」负责单调 `seq`、碎纸定时器与设备表，可运行在常驻桌面、家庭 NAS 或现有 Cloudflare Worker；传输层在桌面端优先走局域网直连或无主对等快路径，公网侧可选零存储反向隧道或全端确认即擦除的盲信箱。

```mermaid
flowchart LR
    subgraph Clients["客户端（密钥不离端）"]
        D1["GPUI 桌面 / CLI A"]
        D2["GPUI 桌面 / CLI B"]
        PWA["手机只读 PWA / iOS 快捷指令"]
    end

    subgraph LAN["局域网快路径"]
        PEER["UDP / mDNS + 自签 TLS 钉扎"]
    end

    subgraph Backend["可选 Hub 与中继形态"]
        H["指定主设备内置 Hub (SQLite + 本地目录)"]
        TR["公网零存储反向隧道 (wss + yamux)"]
        MB["便携盲信箱 (ephemeral_ack)"]
        CF["现有 Cloudflare Worker + DO + R2"]
    end

    D1 <-->|"直连 MNS1 / MNC1"| PEER
    PEER <-->|"直连 MNS1 / MNC1"| D2
    D1 -->|"400 ms 优先直连"| H
    D2 -->|"回退或异地"| TR
    PWA -->|"WebPKI HTTPS / WSS"| TR
    TR <-->|"出站主动长连"| H
    D2 -.->|"无常驻主设备"| MB
    PWA -.->|"WebPKI HTTPS / WSS"| MB
    D1 -.->|"托管选项"| CF
    PWA -.->|"托管选项"| CF
```

### 3.1 单二进制可移植 Space Hub

规划独立服务入口（如 `mynote relay serve` 或 `crates/mynote-relay`），复用 `axum`、`rusqlite`、`tokio-tungstenite` 与 `mynote-core` 实现与 [index.ts](../cloud-cf/src/index.ts) 语义一致的 `/v1/*` 接口。

- **存储与定时**。单写者 SQLite WAL 承载 9 张协调表；本地分类目录（`blobs/clip/`、`snapshots/`、`archives/`）配合临时文件 `fsync` 原子重命名替代 R2 `FixedLengthStream`；单一 `tokio` 定时器替代 DO `alarm()`。
- **开箱单空间**。自托管默认单空间模式（免配 `SPACE_MASTER_SECRET`），按需开启邀请码多空间模式。
- **静态托管与 CORS**。支持可选挂载 `web/dist-pwa` 同源运行；同时补齐 `OPTIONS` 预检、白名单 `Access-Control-Allow-Origin`、`Access-Control-Allow-Headers`（`Authorization`、`X-Mynote-Protocol`、`X-MyNote-Client-Version`、`X-Clip-*`）与 `Access-Control-Expose-Headers`（版本头、`x-covers-seq`、`x-journal-epoch`、`x-snapshot-id`、`x-clip-*`），并允许配置 PWA CSP `connect-src`。

### 3.2 多端点级联与纯局域网模式

在 [sync_client.rs](../crates/mynote-cli/src/sync_client.rs) 与 [space.rs](../crates/mynote-core/src/space.rs) 中，将单一 `sync_url` 扩展为绑定 `space_id` 的有序候选列表 `[lan_discovered_hub, configured_lan_url, tailnet_url, public_relay_url]`。探测局域网超时设为约 `400 ms`，可达时大体积剪贴板图片与 `clip_ephemeral` 均走内网，否则无感回退公网中继。同步将 [onboarding_space.rs](../crates/mynote-store/src/store/onboarding_space.rs) 的 `re_pair_revoked_in_place` 改为校验 `space_id` 而非死锁旧 URL。

1. **盲化发现与免 CA 钉扎**。桌面周期广播 UDP 或 mDNS 公告，仅含 `blake3("mynote-lan-v1" || space_id)`、`device_id`、角色（`hub`/`peer`）、`journal_epoch`、`head_seq`、端口与自签 TLS 1.3 证书 `SHA-256` 指纹。原生客户端用自定义 `rustls` 校验器钉扎指纹，叠加 `SMK` HMAC 或设备公钥双向挑战，防止旁路嗅探与伪造连接。
2. **无主在场对等快路径（LAN Peer Gossip）**。两台桌面同处隔离局域网且主设备不可达时，无需重写版本向量。`MNC1` 剪贴板按 ULID 双向补齐；笔记与密钥表经受限对等端点交换 `MNS1` 密文集并调用 `KeyTableState::merge_from`，未经主设备定序的远端 op 以 `server_seq = None` 入库，`materialize_block_view` 立即呈现一致视图，任一端重连主设备后保留原作者 `device_id` 幂等补推。两条硬护栏不可省略：`plan_outbox_reconciliation` 仅对 `op.device_id == self.device_id` 的本机未定序叶子做自动换钥折叠；对等节点绝不自行置 `ShredMarkState::Executed` 或消费设备配额。

### 3.3 两类极简公网中继模式

- **零存储反向隧道流中继（Dumb Tunnel Relay）**。适合有常驻指定主设备的用户。主设备主动向公网轻量中继建立 `wss://` 长连接（`yamux` over WebSocket），无需端口映射。中继零 SQLite、零落盘，仅按 `space_id` 路由将手机与异地桌面的 HTTPS/WSS 请求转发进活跃隧道；主设备离线返 `503 HUB_OFFLINE`。
- **全端确认即擦除的有界盲信箱（ACK-Evicted Blind Mailbox）**。适合无常驻主设备且拒存永久历史的用户。借鉴 SimpleX SMP，在便携 Hub 开启 `retention = "ephemeral_ack"`，仅留最新 1 份 `MNP1` 快照、2P-Set 密钥表（含碎纸墓碑）与 TTL 剪贴板队列。当 `ops` 满足 `seq <= min(active_read_write_devices.last_pulled_seq)` 且 `seq <= latest_snapshot.covers_seq` 时，立即物理删除对应密文行并启用 SQLite `secure_delete`。

### 3.4 指定主设备晋升与故障切换

原主设备损坏或长期离线时，可在持有完整库的 `read-write` 桌面执行晋升并生成新 `journal_epoch`（辅以恢复私钥签名或本地二次确认防双主）。其余桌面连入后自动命中 [sync.rs](../crates/mynote-core/src/sync.rs) 既有的 `ClearServerSeqsForReconcile`，无损完成 `op_id` 并集收敛；本地永久 `executed_tombstones` 阻止已碎纸密钥复活。

## 4. 安全核验、分阶段路线图与待确认决策

### 4.1 `.ael/system.k` 不变量兼容性

全部既有线格式零改动，完全兼容 [.ael/system.k](../.ael/system.k) 与 [threat-model.md](../docs/threat-model.md)。

| 不变量 | 兼容性 |
| :--- | :--- |
| `daemon_zero_tier2_plaintext` | 内置 Hub、盲信箱与隧道均不触碰 `VKEK` 或 Tier 2 明文，解锁仍隔离于 `mynote-desktop` 独立进程 |
| `full_dag_leaves_before_keys` | 对等合入的 `server_seq = None` op 仍参与全量因果图求叶子，碎纸节点不复活旧明文 |
| `immutable_author_aad_and_compile_time_write_guard` | 救援与对等转发保留原作者 `device_id`；PWA 保持只读 |
| `shred_liveness_and_forensic_scrub` | 仅 Space Hub 执行碎纸宽限期；盲信箱额外缩短公网密文留存窗口 |
| `clipboard_physical_isolation` | `MNC1` 继续物理隔离；`clip_ephemeral` 在隧道与局域网直连均保持零落盘 |
| `anti_302_and_non_destructive_cli_fuses` | 多端点探测继续禁自动重定向并校验 `application/json` 与 `ok === true` |

### 4.2 四阶段路线图

| 阶段 | 交付内容 | 可验证完成条件 |
| :--- | :--- | :--- |
| 阶段一 | 单二进制便携 Space Hub（`axum` + `rusqlite` + 本地目录），补齐 CORS 与可配置 CSP | 与 `cloud-cf` 共享 `/v1/*` 契约用例通过；跨源 PWA 完成扫码、同步与剪贴板流传输 |
| 阶段二 | 指定主设备内置 Hub、多端点级联回退与 `epoch` 晋升切换 | 停用 `cloud-cf` 后多端可切至指定桌面；主设备切换后 `op_id` 集合零丢失 |
| 阶段三 | 盲化 UDP/mDNS 发现、自签 TLS 钉扎直连与无主对等同步 | 断公网后同网段双桌面自动收敛；DST 验证作者作用域换钥折叠与不误碎纸 |
| 阶段四 | 零存储 `wss://` 反向隧道流中继与 `ephemeral_ack` 擦除策略 | 隧道节点磁盘零 SQLite/密文残留；盲信箱在全端确认后物理擦除对应 `ops` 行 |

### 4.3 待确认决策

进入实现前请确认以下 3 项取舍 `[待确认决策]`。

1. **首期非 Cloudflare 形态**。推荐优先推进阶段一与阶段二（便携单二进制 Hub 与指定常驻设备内置 Hub 加多端点回退），保留 `cloud-cf` 并行共存。
2. **移动端局域网直连默认 TLS 方案**。推荐以 Tailscale `*.ts.net` 自动公共 CA 证书为首选指引，同时内置静态托管支持 `mkcert` 本地根 CA 纯断网部署。
3. **阶段三无主对等快路径范围**。确认同期支持「桌面间无主对等同步笔记与剪贴板」，还是先收敛于「自动发现直连主设备 + 桌面间纯对等剪贴板直传」。
