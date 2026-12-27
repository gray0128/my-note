# `cloud-cf` operational runbook

## Production deployment policy and rollout order

- Never run manual `wrangler deploy` against production from a workstation. Deploy only through GitHub Actions ([`.github/workflows/deploy-cloud.yml`](../.github/workflows/deploy-cloud.yml)) using a minimal-scope Cloudflare API token in GitHub Secrets and FIDO2 hardware 2FA on the Cloudflare account.
- Follow this rollout order before triggering `deploy-cloud.yml`:
	1. Set `BOOTSTRAP_TOKEN` and `SPACE_MASTER_SECRET` (at least 32 random bytes) in Cloudflare before deploying Worker code:
		```bash
		pnpm --dir cloud-cf exec wrangler secret put BOOTSTRAP_TOKEN
		pnpm --dir cloud-cf exec wrangler secret put SPACE_MASTER_SECRET
		```
	2. Confirm [`wrangler.jsonc`](./wrangler.jsonc) keeps `"ALLOW_LEGACY_PRIMARY": "1"` so existing `"primary"` devices keep syncing. `deploy-cloud.yml` stamps `LATEST_CLIENT_VERSION` from `Cargo.toml` automatically. Raise `MIN_CLIENT_VERSION` only for a breaking wire change.
	3. Confirm the R2 lifecycle rules below are active on `mynote-archive`.
	4. Stable `v*` releases auto-trigger `.github/workflows/deploy-cloud.yml` after publish; deploy manually via `workflow_dispatch` or a `cloud-v*` tag.

## Issuing offline space invites

User binaries expose no admin subcommands. Mint signed `mynote-invite:v1:...` bundles offline with [`scripts/issue-invite.ts`](./scripts/issue-invite.ts) and the production `SPACE_MASTER_SECRET` (pass `--help` for quota and TTL flags):

```bash
SPACE_MASTER_SECRET=<secret> pnpm --dir cloud-cf issue-invite -- --url https://note.example.com --label family-alice
```

## Cloudflare account checklist

1. Bind a custom domain instead of `*.workers.dev`.
2. Configure monthly Spend Management billing alerts rather than a tight hard cap. Hitting a hard Durable Object spend cap halts SQLite writes and `alarm()` archiving.
3. Configure two prefix expiration rules on R2 bucket `mynote-archive` (category precedes `space_id` so shared prefixes cover invited spaces):
	- `30` days on prefix `archives/keys/history/`.
	- `31` days (`expire-clip-blobs-31d`) on prefix `clip/blobs/`.
	Leave `archives/keys/latest` and `archives/ops/` without expiration rules so offline recovery remains intact.
