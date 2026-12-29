# `cloud-cf` 运维手册

`cloud-cf` 运行盲同步中继（`mynote-sync-relay`）并经 [`wrangler.jsonc`](./wrangler.jsonc) `ASSETS` 同源托管移动只读 PWA（`web/dist-pwa`）；块分享运维见 [`cloud-share/README.md`](../cloud-share/README.md)。

## 生产部署与上线顺序

- **禁本机生产 `wrangler deploy`**：仅经 [`.github/workflows/deploy-cloud.yml`](../.github/workflows/deploy-cloud.yml) 在 `production`（`CLOUDFLARE_API_TOKEN`/`CLOUDFLARE_ACCOUNT_ID`，账号开 FIDO2 2FA）构建 `web/dist-pwa` 并发布。
- 触发前按序核对：
  1. 先写入 `BOOTSTRAP_TOKEN` 与 `SPACE_MASTER_SECRET`（>= 32 字节随机）：
     ```bash
     pnpm --dir cloud-cf exec wrangler secret put BOOTSTRAP_TOKEN
     pnpm --dir cloud-cf exec wrangler secret put SPACE_MASTER_SECRET
     ```
  2. 核对 [`wrangler.jsonc`](./wrangler.jsonc) 保持 `"ALLOW_LEGACY_PRIMARY": "1"`。`deploy-cloud.yml` 自动按 `Cargo.toml` 写入 `LATEST_CLIENT_VERSION`。仅破坏性变更时提高 `MIN_CLIENT_VERSION`；**升至 `> 0.6.0`（`LEGACY_HEADERLESS_MAX`）将以 `426` 拒绝无 `X-MyNote-Client-Version` 的老客户端与旧版 iOS 快捷指令**。
  3. 确认 R2 桶 `mynote-archive` 已启用下方过期规则。
  4. 仅 `push` 稳定 `v*` 标签（非预发布）时，[`.github/workflows/release.yml`](../.github/workflows/release.yml) 发布后自动触发 `deploy-cloud.yml`（`workflow_dispatch` 不触发，也不触发 `deploy-share.yml`）；手动发布走 `workflow_dispatch` 或 `cloud-v*` 标签。

## 离线签发邀请码

用户二进制无管理命令；用 [`scripts/issue-invite.ts`](./scripts/issue-invite.ts) 与 `SPACE_MASTER_SECRET` 离线签发 `mynote-invite:v1:...`（`--help` 查参数）：

```bash
SPACE_MASTER_SECRET=<secret> pnpm --dir cloud-cf issue-invite -- --url https://note.example.com --label family-alice
```

## Cloudflare 清单

1. 绑定自定义域名，不用 `*.workers.dev`。
2. Spend Management 配告警而非硬上限，避免中断 DO 写入与 `alarm()`。
3. R2 `mynote-archive` 配两条前缀过期（类别在 `space_id` 前，覆盖受邀空间）：`archives/keys/history/` `30` 天、`clip/blobs/` `31` 天（`expire-clip-blobs-31d`）；勿为 `archives/keys/latest`、`archives/ops/` 与 `snapshots/state/` 设短过期（快照每纪元留 2 份）。
