# `cloud-cf`: Thin Blind Sync Relay, Clipboard Relay, and Mobile PWA Host

## Deployment policy and production rollout order

- **Never run manual `wrangler deploy` against production from a workstation.**
- Deploy only from GitHub Actions ([`.github/workflows/deploy-cloud.yml`](../.github/workflows/deploy-cloud.yml)) using a minimal-scope Cloudflare API Token stored in GitHub Secrets, with FIDO2 hardware 2FA enabled on the Cloudflare account.
- Execute this exact production rollout order so M6 edge routing has its secret ready before new Worker code goes live:
	1. Set `BOOTSTRAP_TOKEN` (if not already present) and set `SPACE_MASTER_SECRET` (at least 32 random bytes) in Cloudflare **before** triggering `deploy-cloud.yml`:
		```bash
		pnpm --dir cloud-cf exec wrangler secret put BOOTSTRAP_TOKEN
		pnpm --dir cloud-cf exec wrangler secret put SPACE_MASTER_SECRET
		```
	2. Verify [`wrangler.jsonc`](./wrangler.jsonc) keeps `"ALLOW_LEGACY_PRIMARY": "1"` so existing `"primary"` devices continue syncing without interruption. Check `"MIN_CLIENT_VERSION"` and `"LATEST_CLIENT_VERSION"` as well. `deploy-cloud.yml` stamps `LATEST_CLIENT_VERSION` from `Cargo.toml` on every deploy, so raise `MIN_CLIENT_VERSION` only when shipping a breaking wire change.
	3. Verify the R2 bucket `mynote-archive` has both static prefix lifecycle rules active (`30d` on `archives/keys/history/` and `31d` `expire-clip-blobs-31d` on `clip/blobs/`).
	4. Trigger `.github/workflows/deploy-cloud.yml` in GitHub Actions (`workflow_dispatch` or a `cloud-v*` tag).

## Issuing offline space invites

The `mynote` CLI binary exposes no admin subcommands. Issue signed `mynote-invite:v1:...` bundles offline with [`scripts/issue-invite.ts`](./scripts/issue-invite.ts) using the same `SPACE_MASTER_SECRET`:

```bash
SPACE_MASTER_SECRET=<secret> pnpm --dir cloud-cf issue-invite -- --url https://note.example.com --label family-alice
```

Pass `--help` to inspect optional per-space quota and TTL overrides (`--max-devices`, `--ops-quota-mib`, `--clip-quota-mib`, `--clip-max-items`, `--clip-ttl-days`, `--ttl-hours`).

## Cloudflare account checklist

1. Bind a custom domain (such as `note.example.com`) instead of `*.workers.dev`.
2. Configure monthly Spend Management billing alerts (such as `$5` and `$20` `[估算]`). Prefer alert-only or a generous cap because triggering a hard DO spend cap halts SQL writes and `alarm()` archiving.
3. Configure two R2 object expiration rules on `mynote-archive`:
	- `30` days (`T_snap`) scoped strictly to prefix `archives/keys/history/`.
	- `31` days (`expire-clip-blobs-31d`) scoped strictly to prefix `clip/blobs/`.
	Leave `archives/keys/latest` and `archives/ops/` without expiration rules.

## Local verification

```bash
pnpm --dir cloud-cf install --frozen-lockfile
pnpm --dir cloud-cf typecheck
pnpm --dir cloud-cf test
```
