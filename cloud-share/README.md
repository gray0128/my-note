# `cloud-share` 运维手册

`cloud-share` 为独立于 [`cloud-cf`](../cloud-cf/README.md) 的 Cloudflare 3 平面块分享 Worker（`mynote-share`，[`cloudflare.config.ts`](./cloudflare.config.ts)）：

- **平面 1（展示壳）**：`GET /s/:id` 下发 SHA-256 CSP 与 `about:srcdoc#` 隔离壳，浏览器 WebCrypto 本地解密。
- **平面 2（账本）**：`ShareLedgerDO`（SQLite DO）仅存元数据、TTL `alarm()`、限流与 `DELETE /v1/shares` 全局销毁，不落盘 blob。
- **平面 3（存储）**：默认私有 R2 `mynote-shares`（`cf_r2`），可选私有 S3 SigV4（`s3`，免公开 ACL/CORS）。

## 部署、配置与同步

- **禁本机生产 `cf deploy`**：仅经 [`.github/workflows/deploy-share.yml`](../.github/workflows/deploy-share.yml)（`share-v*` 或 `workflow_dispatch`，`production` 凭 `CLOUDFLARE_API_TOKEN`/`CLOUDFLARE_ACCOUNT_ID` 执行 `pnpm --dir cloud-share exec cf deploy`；桌面 `v*` 不触发）。
- **强制异源**：GitHub `vars` 设 `SHARE_CUSTOM_DOMAIN`，须与 `cloud-cf` / PWA 不同 Origin。
- **密钥与 S3**：必填 Secret `SHARE_PUBLISH_TOKEN`；选 S3 时设 `SHARE_STORAGE_BACKEND=s3` 及 `S3_ENDPOINT`（HTTPS）、`S3_BUCKET`、`S3_REGION`、`S3_ACCESS_KEY_ID`、`S3_SECRET_ACCESS_KEY`（可选 `S3_PATH_STYLE`、`S3_KEY_PREFIX`）。
- **配置同步**：`MNSC` v1（`share_config`）在 `SMK` 下经 [`cloud-cf`](../cloud-cf/README.md) `/v1/keys` 仅在 `read-write` 桌面同步；边界见 [信任边界](../docs/threat-model.md)。
