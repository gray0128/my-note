#!/usr/bin/env node
import {
  DEFAULT_INVITE_TTL_MS,
  encodeSpaceLocator,
  INVITED_DEFAULT_QUOTAS,
  issueInviteCode,
  mintSpaceId,
  SPACE_ID_RE,
  verifySpaceIdMac,
  type InvitePayloadV1,
  type SpaceQuotas,
} from "../src/space.ts";

export interface IssueInviteOptions {
  url?: string;
  label?: string;
  ttlMs?: number;
  expMs?: number;
  nowMs?: number;
  spaceId?: string;
  quotas?: Partial<SpaceQuotas>;
}

export interface IssuedInviteOutput {
  invite_code: string;
  space_id: string;
  space_locator: string;
  expires_at_iso: string;
  quotas: SpaceQuotas;
  label?: string;
}

function parsePosIntFlag(flag: string, raw: string | undefined): number {
  const n = Number(raw);
  if (!raw || !Number.isSafeInteger(n) || n <= 0) {
    throw new Error(`${flag} requires a positive safe integer, got: ${String(raw)}`);
  }
  return n;
}

export async function issueInviteBundle(opts: IssueInviteOptions, masterSecret: string | undefined): Promise<IssuedInviteOutput> {
  const secret = masterSecret?.trim() ?? "";
  if (!secret) {
    throw new Error("SPACE_MASTER_SECRET environment variable is required");
  }
  const syncUrl = (opts.url ?? "https://localhost:8787").trim().replace(/\/+$/, "");
  if (!/^https?:\/\/[^/\s]+$/i.test(syncUrl)) {
    throw new Error(`Invalid sync base URL '${syncUrl}' (expected e.g. https://note.example.com)`);
  }
  let spaceId: string;
  if (opts.spaceId !== undefined) {
    if (!SPACE_ID_RE.test(opts.spaceId) || !(await verifySpaceIdMac(opts.spaceId, secret))) {
      throw new Error(`Provided --space-id '${opts.spaceId}' does not match SPACE_MASTER_SECRET K_route MAC`);
    }
    spaceId = opts.spaceId;
  } else {
    spaceId = await mintSpaceId(secret);
  }

  const nowMs = opts.nowMs ?? Date.now();
  const expMs = opts.expMs ?? nowMs + (opts.ttlMs ?? DEFAULT_INVITE_TTL_MS);
  if (!Number.isSafeInteger(expMs) || expMs <= 0) {
    throw new Error(`Invalid expiration timestamp exp_ms=${expMs}`);
  }

  const quotas: SpaceQuotas = {
    max_devices: opts.quotas?.max_devices ?? INVITED_DEFAULT_QUOTAS.max_devices,
    ops_quota_bytes: opts.quotas?.ops_quota_bytes ?? INVITED_DEFAULT_QUOTAS.ops_quota_bytes,
    clip_quota_bytes: opts.quotas?.clip_quota_bytes ?? INVITED_DEFAULT_QUOTAS.clip_quota_bytes,
    clip_max_items: opts.quotas?.clip_max_items ?? INVITED_DEFAULT_QUOTAS.clip_max_items,
    clip_ttl_ms: opts.quotas?.clip_ttl_ms ?? INVITED_DEFAULT_QUOTAS.clip_ttl_ms,
  };
  for (const [k, v] of Object.entries(quotas)) {
    if (!Number.isSafeInteger(v) || v <= 0) {
      throw new Error(`Quota '${k}' must be a positive safe integer, got: ${v}`);
    }
  }

  const label = opts.label?.trim() || undefined;
  const payload: InvitePayloadV1 = {
    v: 1,
    u: syncUrl,
    space_id: spaceId,
    exp_ms: expMs,
    ...quotas,
    ...(label ? { label } : {}),
  };

  const inviteCode = await issueInviteCode(payload, secret);
  const spaceLocator = encodeSpaceLocator(syncUrl, spaceId);

  return {
    invite_code: inviteCode,
    space_id: spaceId,
    space_locator: spaceLocator,
    expires_at_iso: new Date(expMs).toISOString(),
    quotas,
    ...(label ? { label } : {}),
  };
}

export function parseIssueInviteArgv(argv: string[], envVars: Record<string, string | undefined> = {}): { help: boolean; options: IssueInviteOptions } {
  const opts: IssueInviteOptions = { url: envVars.MYNOTE_SYNC_URL, quotas: {} };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--") continue;
    if (arg === "-h" || arg === "--help") return { help: true, options: opts };
    const next = argv[++i];
    switch (arg) {
      case "--url":
        if (!next) throw new Error("--url requires a value");
        opts.url = next;
        break;
      case "--label":
        if (!next) throw new Error("--label requires a value");
        opts.label = next;
        break;
      case "--space-id":
        if (!next) throw new Error("--space-id requires a value");
        opts.spaceId = next;
        break;
      case "--ttl-hours":
        opts.ttlMs = parsePosIntFlag(arg, next) * 3_600_000;
        break;
      case "--ttl-ms":
        opts.ttlMs = parsePosIntFlag(arg, next);
        break;
      case "--exp-ms":
        opts.expMs = parsePosIntFlag(arg, next);
        break;
      case "--max-devices":
        opts.quotas!.max_devices = parsePosIntFlag(arg, next);
        break;
      case "--ops-quota-bytes":
        opts.quotas!.ops_quota_bytes = parsePosIntFlag(arg, next);
        break;
      case "--ops-quota-mib":
        opts.quotas!.ops_quota_bytes = parsePosIntFlag(arg, next) * 1024 * 1024;
        break;
      case "--clip-quota-bytes":
        opts.quotas!.clip_quota_bytes = parsePosIntFlag(arg, next);
        break;
      case "--clip-quota-mib":
        opts.quotas!.clip_quota_bytes = parsePosIntFlag(arg, next) * 1024 * 1024;
        break;
      case "--clip-max-items":
        opts.quotas!.clip_max_items = parsePosIntFlag(arg, next);
        break;
      case "--clip-ttl-ms":
        opts.quotas!.clip_ttl_ms = parsePosIntFlag(arg, next);
        break;
      case "--clip-ttl-days":
        opts.quotas!.clip_ttl_ms = parsePosIntFlag(arg, next) * 86_400_000;
        break;
      default:
        throw new Error(`Unknown argument: ${arg} (pass --help for usage)`);
    }
  }
  return { help: false, options: opts };
}

const USAGE = `Usage: SPACE_MASTER_SECRET=<secret> pnpm --dir cloud-cf issue-invite -- --url <https://...> [options]

Options:
  --url <https://...>        Cloudflare Worker base URL (or MYNOTE_SYNC_URL)
  --label <name>             Optional invite label (e.g. family-alice)
  --ttl-hours <int>          Invite validity in hours (default: 72)
  --ttl-ms <int>             Invite validity in milliseconds
  --exp-ms <int>             Explicit expiration Unix timestamp in ms
  --max-devices <int>        Per-space unrevoked device limit (default: 12)
  --ops-quota-bytes <int>    Per-space ops ciphertext limit in bytes (default: 268435456 / 256 MiB)
  --ops-quota-mib <int>      Per-space ops ciphertext limit in MiB
  --clip-quota-bytes <int>   Per-space R2 clip blob limit in bytes (default: 536870912 / 512 MiB)
  --clip-quota-mib <int>     Per-space R2 clip blob limit in MiB
  --clip-max-items <int>     Per-space rolling clip item limit (default: 500)
  --clip-ttl-ms <int>        Per-space clip TTL in ms (default: 1209600000 / 14d)
  --clip-ttl-days <int>      Per-space clip TTL in days
  --space-id <sp_...>        Bind invite to a pre-minted space_id`;

interface NodeProcessLike {
  argv?: string[];
  env?: Record<string, string | undefined>;
  stdout?: { write(s: string): unknown };
  stderr?: { write(s: string): unknown };
  exitCode?: number;
}

const nodeProc = (globalThis as { process?: NodeProcessLike }).process;
if (nodeProc?.argv?.[1]?.endsWith("issue-invite.ts")) {
  (async () => {
    try {
      const { help, options } = parseIssueInviteArgv(nodeProc.argv!.slice(2), nodeProc.env ?? {});
      if (help) {
        nodeProc.stdout?.write(`${USAGE}\n`);
        return;
      }
      const out = await issueInviteBundle(options, nodeProc.env?.SPACE_MASTER_SECRET);
      nodeProc.stdout?.write(`${JSON.stringify(out, null, 2)}\n`);
    } catch (err) {
      nodeProc.stderr?.write(`error: ${err instanceof Error ? err.message : String(err)}\n`);
      nodeProc.exitCode = 1;
    }
  })();
}
