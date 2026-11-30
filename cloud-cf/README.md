# `cloud-cf`: Thin Blind Sync Relay, Clipboard Relay, and Mobile PWA Host

Zero-knowledge blind sync relay, isolated clipboard relay (M4, D8'), controlled accountless multi-tenant router (M6, D11), edge client version gate (D13), and mobile read-only PWA host on Cloudflare Workers Paid (`1,238` LOC TypeScript `[已测]`, `<= 1,250` LOC `[目标]`). See [`docs/cloudflare-cloud-architecture.md`](../docs/cloudflare-cloud-architecture.md) and [`docs/interface-contracts.md`](../docs/interface-contracts.md) §4 for the authoritative specification.

## Architecture and guarantees

- **Zero plaintext.** Each space maps to an isolated SQLite Durable Object (`SyncJournalDO`) and isolated prefixes in `ARCHIVE_BUCKET`. Storage holds only opaque AEAD envelopes (`MNS1` ops, `MNR1` wrapped keys, `MNP1` mobile state snapshots, `MNPR` pairing tickets, and `MNC1` clipboard items), keyrings (`RecoveryKeyringV1`, `VaultHeaderV1`), and public `ed25519-space-owner-v1` recovery keys.
- **Edge client version negotiation (D13).** At the top of `/v1/*` handling, before reading request bodies, checking `BOOTSTRAP_TOKEN`, or dispatching to `SyncJournalDO`, the Worker validates `X-MyNote-Client-Version` against `MIN_CLIENT_VERSION` (`0.1.0` in [`wrangler.jsonc`](./wrangler.jsonc)). Malformed version headers or clients below `MIN_CLIENT_VERSION` receive `426 CLIENT_UPGRADE_REQUIRED` at the edge with `0` DO wakeups `[保证]`. Headerless `/v1/*` requests stay allowed while `MIN_CLIENT_VERSION` is unset or at most `0.6.0`, and receive `426` once `MIN_CLIENT_VERSION` exceeds `0.6.0` `[保证]`. Every non-`101` `/v1/*` HTTP response attaches `X-MyNote-Min-Version` and `X-MyNote-Latest-Version` (`0.6.3` in [`wrangler.jsonc`](./wrangler.jsonc)) when configured with valid SemVer values, while `101` WebSocket upgrades return unwrapped so Hibernation stays intact `[保证]`.
- **Controlled accountless multi-tenancy (M6, D11).** The Worker uses zero KV and zero D1. A single `SPACE_MASTER_SECRET` derives edge routing MAC keys (`K_route`) and offline invite signing keys (`K_invite`) via HKDF-SHA256. Invalid tokens (`mnt_<space_id>_<64hex>`), pairing IDs (`pr_<space_id>_<32hex>`), or invites return `401` or `400` at the Worker edge with `0` DO wakeups `[保证]`. Uninitialized spaces (`space_initialized != '1'`) create zero tables, write zero rows, and set zero alarms `[保证]`. Setting `ALLOW_LEGACY_PRIMARY="1"` in [`wrangler.jsonc`](./wrangler.jsonc) keeps existing `"primary"` space tokens (`mnt_<64hex>`) and 32-hex pairing IDs working without downtime. Invited spaces default to `max_devices = 12`, `ops_quota_bytes = 256 MiB`, and `clip = 512 MiB / 500 items / 14d` `[保证]`. `DELETE /v1/devices/:id` refuses to revoke the last active `read-write` desktop (`409 LAST_ADMIN_DEVICE_REFUSED`).
- **Isolated clipboard channel (M4, D8').** Clipboard records stay physically isolated from note `ops`, `block_keys`, `shred_marks`, `MNP1` snapshots, and R2 op archives (`INV-CLIP-ISOLATION`). DO SQLite `clip_items` keeps a rolling index (`1,000 items / 30d / 5 GiB` on `"primary"`, `500 items / 14d / 512 MiB` on invited spaces `[保证]`) with inline small text (`<= 64 KiB`) and encrypted thumbnails (`<= 16 KiB`). Images and large text (`<= 10 MiB` per item) stream directly through `PUT /v1/clip/blob` into R2 `clip/blobs/` (`0` DO PITR exposure `[保证]`, returning `507 CLIP_QUOTA_EXCEEDED` at quota). `POST /v1/clip/prune` and scoped `DELETE /v1/clip` delete R2 blobs in batches of at most `1,000` keys. Ephemeral clips (`<= 256 KiB`) relay over WebSocket with zero SQLite or R2 writes.
- **Category-first R2 layout and zero `/v1/archive/*` HTTP routes.** R2 keys place the category prefix before `<space_id>` so static R2 lifecycle rules apply uniformly across `"primary"` and invited spaces:
	- `archives/ops/[<space_id>/]<epoch>/<from>-<to>.mna1`: append-only op archives written by DO `alarm()`, compatible with R2 Bucket Lock.
	- `archives/keys/latest.mnks` and `archives/keys/latest/<space_id>.mnks`: latest key table snapshots, overwritten when `keys_digest` changes and never expired.
	- `archives/keys/history/[<space_id>/]<yyyy-mm-dd>.mnks`: daily key history snapshots covered by the 30-day R2 lifecycle rule.
	- `snapshots/state/[<space_id>/]<epoch>/<seq>-<id>.mnp1`: mobile `MNP1` state snapshots (retaining the latest `2` per space).
	- `clip/blobs/[<space_id>/]<clip_id>.mnc1`: streaming clipboard blobs deleted by DO eviction, prune, or alarm, backed by the shared 31-day orphan cleanup rule `expire-clip-blobs-31d`.
	Extreme dual-loss recovery downloads the space's `archives/` prefix offline via Cloudflare Dashboard, `wrangler`, or `rclone`, then runs `mynote restore --from-archive <local-dir> [--space-id <space_id>]`.
- **Controlled shred and DO platform invariants.** Op ciphertexts remain append-only forever. `shred_marks` enforces `T_grace_min = 24h`, the rolling 24h batch threshold (`N = 20` -> `pending_confirm`), and `SHRED_STALE` / `KEY_PENDING_SHRED` guards. `SyncJournalDO` runs single-row SQL loops inside `ctx.storage.transactionSync` (`<= 100` bind parameters), uses WebSocket Hibernation (`ctx.acceptWebSocket`, `setWebSocketAutoResponse("ping", "pong")`, `serializeAttachment`), and multiplexes a single `alarm()` that stops rescheduling when an invited space is completely idle (`INV-MT-IDLE-ALARM`). Worker Static Assets serves `web/dist-pwa/` with strict per-origin CSP.

## Deployment policy and production rollout order

Per [`docs/threat-model.md`](../docs/threat-model.md) §4 and [`AGENTS.md`](../AGENTS.md) §6:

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
