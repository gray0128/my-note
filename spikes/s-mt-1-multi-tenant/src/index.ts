import { DurableObject } from "cloudflare:workers";

export interface Env {
  SYNC_DO: DurableObjectNamespace<LazySpaceDO>;
  ARCHIVE_BUCKET: R2Bucket;
  SPACE_MASTER_SECRET: string;
  DAILY_ARCHIVE_INTERVAL_MS?: string;
  T_GRACE_MIN_MS?: string;
  PAIRING_TTL_MS?: string;
  ALLOW_TEST_HOOKS?: string;
}

export interface InvitePayloadV1 {
  v: 1;
  u: string;
  space_id: string;
  exp_ms: number;
  max_devices: number;
  ops_quota_bytes: number;
  clip_quota_bytes: number;
  clip_max_items: number;
  clip_ttl_ms: number;
  label?: string;
}

interface ChallengeEntry {
  challengeId: string;
  nonceHex: string;
  createdAtMs: number;
  expiresAtMs: number;
}

export interface DoInspectionSnapshot {
  initialized: boolean;
  spaceId: string;
  epoch: string;
  rawInitialDbSize: number;
  postProbeDbSize: number;
  currentDbSize: number;
  userTableCount: number;
  totalRowsWrittenByProbes: number;
  alarmAtMs: number | null;
  challengeMapSize: number;
  challengeIds: string[];
  headSeq: number;
  lastArchiveSeq: number;
  currentKeysDigest: string;
  lastArchivedKeysDigest: string;
  pendingTicketCount: number;
  scheduledShredCount: number;
  activeClipCount: number;
}

// Exact regexes per `docs/data-structures.md` §1.4 (NEVER bare `split("_")` on `sp_` strings!)
export const SPACE_ID_RE = /^sp_([0-9a-hjkmnp-tv-z]{16})-([0-9a-f]{16})$/;
export const DEVICE_TOKEN_RE = /^mnt_(sp_[0-9a-hjkmnp-tv-z]{16}-[0-9a-f]{16})_([0-9a-f]{64})$/;
export const PAIR_ID_RE = /^pr_(sp_[0-9a-hjkmnp-tv-z]{16}-[0-9a-f]{16})_([0-9a-f]{32})$/;
const HEX64_RE = /^[0-9a-f]{64}$/i;
const DEV_ID_RE = /^dev_[a-z0-9_]{4,64}$/;
const INVITE_PREFIX = "mynote-invite:v1:";
const RECOVER_MSG_PREFIX = "mynote-space-recover-v1\0";
const DAY_MS = 86_400_000;
const CHALLENGE_MAX_ENTRIES = 3;
const CHALLENGE_TTL_MS = 5 * 60 * 1000;

const enc = new TextEncoder();

export const asArrayBuffer = (u8: Uint8Array): ArrayBuffer =>
  u8.buffer.slice(u8.byteOffset, u8.byteOffset + u8.byteLength) as ArrayBuffer;

const sqlBlobToBytes = (val: SqlStorageValue): Uint8Array => {
  if (val instanceof ArrayBuffer) return new Uint8Array(val);
  if (typeof val === "string") return enc.encode(val);
  return new Uint8Array(0);
};

export function hexToBytes(hex: string): Uint8Array {
  if (hex.length % 2 !== 0 || !/^[0-9a-f]*$/i.test(hex)) {
    throw new Error("invalid hex string");
  }
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i++) {
    out[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

export function bytesToHex(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    out += bytes[i].toString(16).padStart(2, "0");
  }
  return out;
}

export function b64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function bytesToB64(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin);
}

export function b64UrlEncode(bytes: Uint8Array): string {
  return bytesToB64(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

export function b64UrlDecode(b64u: string): Uint8Array {
  const padded = b64u.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((b64u.length + 3) % 4);
  return b64ToBytes(padded);
}

export function constantTimeEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.byteLength !== b.byteLength) return false;
  let diff = 0;
  for (let i = 0; i < a.byteLength; i++) diff |= a[i] ^ b[i];
  return diff === 0;
}

export async function sha256Hex(input: string | Uint8Array): Promise<string> {
  const data = typeof input === "string" ? enc.encode(input) : input;
  const digest = await crypto.subtle.digest("SHA-256", asArrayBuffer(data));
  return bytesToHex(new Uint8Array(digest));
}

/**
 * Exact domain-separated recovery challenge message (`docs/data-structures.md` §3.5):
 * `"mynote-space-recover-v1\0" || space_id || "\0" || challenge_id || "\0" || challenge_nonce_hex || "\0" || device_id || "\0" || token_sha256_hex || "\0" || (revoke_existing ? "1" : "0")`
 */
export function buildRecoverMessage(
  spaceId: string,
  challengeId: string,
  challengeNonceHex: string,
  deviceId: string,
  tokenSha256Hex: string,
  revokeExisting: boolean,
): Uint8Array {
  return enc.encode(
    `${RECOVER_MSG_PREFIX}${spaceId}\0${challengeId}\0${challengeNonceHex}\0${deviceId}\0${tokenSha256Hex}\0${revokeExisting ? "1" : "0"}`,
  );
}

/**
 * Zero-dependency WebCrypto Ed25519 verification in `workerd`.
 */
export async function verifyEd25519RecoverSignature(
  ownerPkBytes: Uint8Array,
  msgBytes: Uint8Array,
  sigBytes: Uint8Array,
): Promise<boolean> {
  if (ownerPkBytes.byteLength !== 32 || sigBytes.byteLength !== 64) return false;
  try {
    const key = await crypto.subtle.importKey(
      "raw",
      asArrayBuffer(ownerPkBytes),
      { name: "Ed25519" },
      false,
      ["verify"],
    );
    return await crypto.subtle.verify(
      { name: "Ed25519" },
      key,
      asArrayBuffer(sigBytes),
      asArrayBuffer(msgBytes),
    );
  } catch {
    return false;
  }
}

export async function deriveHmacSubkey(
  masterSecret: string,
  info: "mynote-space-route-v1" | "mynote-space-invite-v1",
): Promise<CryptoKey> {
  const baseKey = await crypto.subtle.importKey(
    "raw",
    asArrayBuffer(enc.encode(masterSecret)),
    "HKDF",
    false,
    ["deriveKey"],
  );
  return crypto.subtle.deriveKey(
    {
      name: "HKDF",
      hash: "SHA-256",
      salt: asArrayBuffer(enc.encode("mynote-space-master-v1")),
      info: asArrayBuffer(enc.encode(info)),
    },
    baseKey,
    { name: "HMAC", hash: "SHA-256", length: 256 },
    false,
    ["sign", "verify"],
  );
}

export async function mintSpaceId(rand16: string, masterSecret: string): Promise<string> {
  if (!/^[0-9a-hjkmnp-tv-z]{16}$/.test(rand16)) {
    throw new Error(`invalid rand16: ${rand16}`);
  }
  const routeKey = await deriveHmacSubkey(masterSecret, "mynote-space-route-v1");
  const macBuf = await crypto.subtle.sign("HMAC", routeKey, asArrayBuffer(enc.encode(`sp:${rand16}`)));
  const mac16 = bytesToHex(new Uint8Array(macBuf).subarray(0, 8));
  return `sp_${rand16}-${mac16}`;
}

export async function verifySpaceIdMac(spaceId: string, masterSecret: string): Promise<boolean> {
  const m = SPACE_ID_RE.exec(spaceId);
  if (!m) return false;
  const [, rand16, mac16Hex] = m;
  const routeKey = await deriveHmacSubkey(masterSecret, "mynote-space-route-v1");
  const macBuf = await crypto.subtle.sign("HMAC", routeKey, asArrayBuffer(enc.encode(`sp:${rand16}`)));
  const expected8 = new Uint8Array(macBuf).subarray(0, 8);
  const actual8 = hexToBytes(mac16Hex);
  return constantTimeEqual(expected8, actual8);
}

export async function issueInviteCode(payload: InvitePayloadV1, masterSecret: string): Promise<string> {
  const payloadB64u = b64UrlEncode(enc.encode(JSON.stringify(payload)));
  const inviteKey = await deriveHmacSubkey(masterSecret, "mynote-space-invite-v1");
  const sigBuf = await crypto.subtle.sign(
    "HMAC",
    inviteKey,
    asArrayBuffer(enc.encode(`mynote-invite-v1.${payloadB64u}`)),
  );
  return `${INVITE_PREFIX}${payloadB64u}.${b64UrlEncode(new Uint8Array(sigBuf))}`;
}

export async function verifyInviteCode(
  inviteCode: string,
  masterSecret: string,
  nowMs: number,
): Promise<{ ok: true; payload: InvitePayloadV1 } | { ok: false; status: number; code: string }> {
  if (!inviteCode.startsWith(INVITE_PREFIX)) {
    return { ok: false, status: 400, code: "INVALID_ARGUMENT" };
  }
  const body = inviteCode.slice(INVITE_PREFIX.length);
  const dot = body.indexOf(".");
  if (dot <= 0 || body.indexOf(".", dot + 1) !== -1) {
    return { ok: false, status: 400, code: "INVALID_ARGUMENT" };
  }
  const payloadB64u = body.slice(0, dot);
  const macB64u = body.slice(dot + 1);
  let macBytes: Uint8Array;
  let payload: InvitePayloadV1;
  try {
    macBytes = b64UrlDecode(macB64u);
    payload = JSON.parse(new TextDecoder().decode(b64UrlDecode(payloadB64u))) as InvitePayloadV1;
  } catch {
    return { ok: false, status: 400, code: "INVALID_ARGUMENT" };
  }
  if (macBytes.byteLength !== 32) {
    return { ok: false, status: 401, code: "AUTH_REQUIRED" };
  }
  const inviteKey = await deriveHmacSubkey(masterSecret, "mynote-space-invite-v1");
  const expectedMac = new Uint8Array(
    await crypto.subtle.sign("HMAC", inviteKey, asArrayBuffer(enc.encode(`mynote-invite-v1.${payloadB64u}`))),
  );
  if (!constantTimeEqual(expectedMac, macBytes)) {
    return { ok: false, status: 401, code: "AUTH_REQUIRED" };
  }
  if (payload.v !== 1 || !(await verifySpaceIdMac(payload.space_id, masterSecret))) {
    return { ok: false, status: 401, code: "AUTH_REQUIRED" };
  }
  if (!Number.isSafeInteger(payload.exp_ms) || payload.exp_ms <= nowMs) {
    return { ok: false, status: 401, code: "INVITE_EXPIRED" };
  }
  return { ok: true, payload };
}

const jsonRes = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" },
  });

let edgeDoDispatchCount = 0;
export const getEdgeDoDispatchCount = (): number => edgeDoDispatchCount;
export const resetEdgeDoDispatchCount = (): void => {
  edgeDoDispatchCount = 0;
};

export class LazySpaceDO extends DurableObject<Env> {
  private sql: SqlStorage;
  private initialized = false;
  private spaceId = "";
  private epoch = "";
  private clockOffsetMs = 0;
  private rawInitialDbSize = 0;
  private postProbeDbSize = 0;
  private probeRowsWritten = 0;
  private challenges = new Map<string, ChallengeEntry>();
  private challengeHourWindow: number[] = [];
  private challengeHourlyLimit = 5;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
    this.ctx.blockConcurrencyWhile(async () => {
      this.rawInitialDbSize = this.sql.databaseSize;
      // Read-only probe against `sqlite_master`: 0 CREATE TABLE, 0 row writes, 0 setAlarm() when uninitialized!
      const metaTableCursor = this.sql.exec(
        `SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'journal_meta' LIMIT 1`,
      );
      const hasMetaTable = metaTableCursor.toArray().length > 0;
      this.probeRowsWritten += metaTableCursor.rowsWritten;
      if (hasMetaTable) {
        const initCursor = this.sql.exec(
          `SELECT value FROM journal_meta WHERE key = 'space_initialized' LIMIT 1`,
        );
        const row = initCursor.toArray()[0];
        this.probeRowsWritten += initCursor.rowsWritten;
        this.initialized = row?.value === "1";
      }
      this.postProbeDbSize = this.sql.databaseSize;
      if (this.initialized) {
        this.spaceId = this.metaGet("space_id") ?? "";
        this.epoch = this.metaGet("journal_epoch") ?? "";
        await this.rescheduleAlarm(this.nowMs());
      }
    });
  }

  private nowMs(): number {
    return Date.now() + this.clockOffsetMs;
  }

  private archiveIntervalMs(): number {
    return Number(this.env.DAILY_ARCHIVE_INTERVAL_MS ?? DAY_MS);
  }

  private tGraceMinMs(): number {
    return Number(this.env.T_GRACE_MIN_MS ?? DAY_MS);
  }

  private metaGet(key: string): string | null {
    const r = this.sql.exec(`SELECT value FROM journal_meta WHERE key = ?`, key).toArray()[0];
    return r ? String(r.value) : null;
  }

  private metaSet(key: string, value: string): void {
    this.sql.exec(`INSERT OR REPLACE INTO journal_meta (key, value) VALUES (?, ?)`, key, value);
  }

  private headSeq(): number {
    if (!this.initialized) return 0;
    return Number(this.sql.exec(`SELECT COALESCE(MAX(seq), 0) AS h FROM ops`).toArray()[0]?.h ?? 0);
  }

  setClockOffsetMs(offsetMs: number): number {
    if (this.env.ALLOW_TEST_HOOKS !== "1") throw new Error("test hooks disabled");
    this.clockOffsetMs = offsetMs;
    return this.nowMs();
  }

  setChallengeHourlyLimitForTest(limit: number): void {
    if (this.env.ALLOW_TEST_HOOKS !== "1") throw new Error("test hooks disabled");
    this.challengeHourlyLimit = limit;
  }

  seedChallengeForTest(challengeId: string, nonceHex: string): void {
    if (this.env.ALLOW_TEST_HOOKS !== "1") throw new Error("test hooks disabled");
    const now = this.nowMs();
    this.challenges.set(challengeId, {
      challengeId,
      nonceHex,
      createdAtMs: now,
      expiresAtMs: now + CHALLENGE_TTL_MS,
    });
  }

  async inspectState(): Promise<DoInspectionSnapshot> {
    const userTableCount = Number(
      this.sql
        .exec(`SELECT COUNT(*) AS cnt FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_cf_%'`)
        .toArray()[0]?.cnt ?? 0,
    );
    const alarmAtMs = await this.ctx.storage.getAlarm();
    if (!this.initialized) {
      return {
        initialized: false,
        spaceId: "",
        epoch: "",
        rawInitialDbSize: this.rawInitialDbSize,
        postProbeDbSize: this.postProbeDbSize,
        currentDbSize: this.sql.databaseSize,
        userTableCount,
        totalRowsWrittenByProbes: this.probeRowsWritten,
        alarmAtMs,
        challengeMapSize: this.challenges.size,
        challengeIds: [...this.challenges.keys()],
        headSeq: 0,
        lastArchiveSeq: 0,
        currentKeysDigest: "",
        lastArchivedKeysDigest: "",
        pendingTicketCount: 0,
        scheduledShredCount: 0,
        activeClipCount: 0,
      };
    }
    const currentKeysDigest = await this.computeKeysDigest();
    const pendingTicketCount = Number(
      this.sql.exec(`SELECT COUNT(*) AS cnt FROM pairing_tickets`).toArray()[0]?.cnt ?? 0,
    );
    const scheduledShredCount = Number(
      this.sql.exec(`SELECT COUNT(*) AS cnt FROM shred_marks WHERE state = 'scheduled'`).toArray()[0]?.cnt ?? 0,
    );
    const activeClipCount = Number(
      this.sql.exec(`SELECT COUNT(*) AS cnt FROM clip_items`).toArray()[0]?.cnt ?? 0,
    );
    return {
      initialized: true,
      spaceId: this.spaceId,
      epoch: this.epoch,
      rawInitialDbSize: this.rawInitialDbSize,
      postProbeDbSize: this.postProbeDbSize,
      currentDbSize: this.sql.databaseSize,
      userTableCount,
      totalRowsWrittenByProbes: this.probeRowsWritten,
      alarmAtMs,
      challengeMapSize: this.challenges.size,
      challengeIds: [...this.challenges.keys()],
      headSeq: this.headSeq(),
      lastArchiveSeq: Number(this.metaGet("last_archive_seq") ?? 0),
      currentKeysDigest,
      lastArchivedKeysDigest: this.metaGet("last_archived_keys_digest") ?? "",
      pendingTicketCount,
      scheduledShredCount,
      activeClipCount,
    };
  }

  private initTablesInTx(): void {
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS journal_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS devices (
        device_id TEXT PRIMARY KEY,
        device_name TEXT NOT NULL,
        token_sha256_hex TEXT NOT NULL UNIQUE,
        scope TEXT NOT NULL CHECK (scope IN ('read', 'read+clip', 'clip-write', 'read-write')),
        created_at_ms INTEGER NOT NULL,
        claimed_at_ms INTEGER,
        revoked_at_ms INTEGER
      );
      CREATE TABLE IF NOT EXISTS pairing_tickets (
        pair_id TEXT PRIMARY KEY,
        kind TEXT NOT NULL CHECK (kind IN ('pair', 'refresh')),
        device_id TEXT NOT NULL REFERENCES devices(device_id),
        scope TEXT NOT NULL,
        ciphertext BLOB NOT NULL,
        expires_at_ms INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS ops (
        seq INTEGER PRIMARY KEY,
        op_id TEXT NOT NULL UNIQUE,
        device_id TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        key_id TEXT,
        envelope BLOB NOT NULL
      );
      CREATE TABLE IF NOT EXISTS block_keys (
        key_id TEXT PRIMARY KEY,
        wrap_gen INTEGER NOT NULL,
        key_record BLOB,
        created_at_ms INTEGER NOT NULL,
        shredded_at_ms INTEGER
      );
      CREATE TABLE IF NOT EXISTS shred_marks (
        mark_id TEXT PRIMARY KEY,
        key_id TEXT NOT NULL REFERENCES block_keys(key_id),
        seen_seq INTEGER NOT NULL,
        grace_ms INTEGER NOT NULL,
        not_before_ms INTEGER,
        state TEXT NOT NULL CHECK (state IN ('pending_confirm', 'scheduled', 'cancelled', 'executed')),
        executed_at_ms INTEGER
      );
      CREATE TABLE IF NOT EXISTS clip_items (
        clip_id TEXT PRIMARY KEY,
        expires_at_ms INTEGER NOT NULL,
        r2_key TEXT
      );
    `);
  }

  private async computeKeysDigest(): Promise<string> {
    const records = this.sql
      .exec(`SELECT key_id, wrap_gen, key_record FROM block_keys ORDER BY key_id ASC`)
      .toArray()
      .map((r) => ({
        key_id: String(r.key_id),
        wrap_gen: Number(r.wrap_gen),
        key_record_hex: r.key_record === null ? null : bytesToHex(sqlBlobToBytes(r.key_record)),
      }));
    const marks = this.sql
      .exec(`SELECT mark_id, key_id, state, not_before_ms, executed_at_ms FROM shred_marks ORDER BY mark_id ASC`)
      .toArray()
      .map((m) => ({
        mark_id: String(m.mark_id),
        key_id: String(m.key_id),
        state: String(m.state),
        not_before_ms: m.not_before_ms === null ? null : Number(m.not_before_ms),
        executed_at_ms: m.executed_at_ms === null ? null : Number(m.executed_at_ms),
      }));
    return `sha256:${await sha256Hex(JSON.stringify({ records, marks }))}`;
  }

  private encodeMnksSnapshot(now: number): Uint8Array {
    const liveRecords = this.sql
      .exec(`SELECT key_id, wrap_gen, key_record, created_at_ms FROM block_keys WHERE key_record IS NOT NULL ORDER BY key_id ASC`)
      .toArray()
      .map((r) => ({
        key_id: String(r.key_id),
        wrap_gen: Number(r.wrap_gen),
        created_at_ms: Number(r.created_at_ms),
        key_record_b64: bytesToB64(sqlBlobToBytes(r.key_record)),
      }));
    const marks = this.sql
      .exec(`SELECT mark_id, key_id, state, executed_at_ms FROM shred_marks ORDER BY mark_id ASC`)
      .toArray()
      .map((m) => ({
        mark_id: String(m.mark_id),
        key_id: String(m.key_id),
        state: String(m.state),
        executed_at_ms: m.executed_at_ms === null ? null : Number(m.executed_at_ms),
      }));
    const bodyJson = enc.encode(
      JSON.stringify({
        magic: "MNKS",
        v: 1,
        space_id: this.spaceId,
        created_at_ms: now,
        live_records: liveRecords,
        marks,
      }),
    );
    return bodyJson;
  }

  /**
   * `INV-MT-IDLE-ALARM` (`docs/cloudflare-cloud-architecture.md` §3.1 & `F-MT-06`):
   * Skip scheduling next alarm if and only if ALL 4 conditions hold:
   * 1. `head_seq === last_archive_seq`
   * 2. `current_keys_digest === last_archived_keys_digest`
   * 3. `pairing_tickets` is empty
   * 4. `scheduled` `shred_marks` is empty AND `clip_items` is empty
   */
  private async rescheduleAlarm(now: number): Promise<void> {
    if (!this.initialized) return;

    const headSeq = this.headSeq();
    const lastArchiveSeq = Number(this.metaGet("last_archive_seq") ?? 0);
    const currentKeysDigest = await this.computeKeysDigest();
    const lastArchivedKeysDigest = this.metaGet("last_archived_keys_digest") ?? "";

    const duePair = this.sql.exec(`SELECT MIN(expires_at_ms) AS t FROM pairing_tickets`).toArray()[0];
    const dueShred = this.sql
      .exec(`SELECT MIN(not_before_ms) AS t FROM shred_marks WHERE state = 'scheduled' AND not_before_ms IS NOT NULL`)
      .toArray()[0];
    const dueClip = this.sql.exec(`SELECT MIN(expires_at_ms) AS t FROM clip_items`).toArray()[0];

    const hasPendingPair = duePair?.t !== null && duePair?.t !== undefined;
    const hasPendingShred = dueShred?.t !== null && dueShred?.t !== undefined;
    const hasPendingClip = dueClip?.t !== null && dueClip?.t !== undefined;
    const needsArchiveOrKeySnap = headSeq !== lastArchiveSeq || currentKeysDigest !== lastArchivedKeysDigest;

    if (!needsArchiveOrKeySnap && !hasPendingPair && !hasPendingShred && !hasPendingClip) {
      await this.ctx.storage.deleteAlarm();
      return;
    }

    let nextAt = Number.POSITIVE_INFINITY;
    if (needsArchiveOrKeySnap) {
      const metaNext = this.metaGet("next_archive_at_ms");
      const archiveAt = metaNext ? Number(metaNext) : now + this.archiveIntervalMs();
      if (!metaNext) this.metaSet("next_archive_at_ms", String(archiveAt));
      nextAt = Math.min(nextAt, archiveAt);
    }
    if (hasPendingPair) nextAt = Math.min(nextAt, Number(duePair.t));
    if (hasPendingShred) nextAt = Math.min(nextAt, Number(dueShred.t));
    if (hasPendingClip) nextAt = Math.min(nextAt, Number(dueClip.t));

    await this.ctx.storage.setAlarm(Math.max(Date.now() + 1_000, nextAt - this.clockOffsetMs));
  }

  private async authenticateBearer(req: Request): Promise<{ deviceId: string; scope: string } | null> {
    const auth = req.headers.get("authorization") ?? "";
    if (!auth.startsWith("Bearer ")) return null;
    const token = auth.slice(7);
    const tokenHash = await sha256Hex(token);
    const row = this.sql
      .exec(`SELECT device_id, scope, claimed_at_ms, revoked_at_ms FROM devices WHERE token_sha256_hex = ?`, tokenHash)
      .toArray()[0];
    if (!row || row.claimed_at_ms === null || row.revoked_at_ms !== null) return null;
    return { deviceId: String(row.device_id), scope: String(row.scope) };
  }

  async fetch(req: Request): Promise<Response> {
    const url = new URL(req.url);
    const path = url.pathname;
    const now = this.nowMs();

    // Uninitialized DO gate: 0 CREATE TABLE, 0 row writes, 0 setAlarm() for every path except valid POST /v1/spaces/create!
    if (!this.initialized && !(req.method === "POST" && path === "/v1/spaces/create")) {
      if (req.body && !req.bodyUsed) await req.body.cancel();
      return jsonRes({ ok: false, error: { code: "NOT_FOUND", message: "space not initialized" } }, 404);
    }

    if (req.method === "POST" && path === "/v1/spaces/create") {
      const b = (await req.json()) as {
        invite_code: string;
        device_id: string;
        device_name: string;
        token_sha256_hex: string;
        owner_pk_hex: string;
      };
      if (this.initialized) {
        return jsonRes(
          { ok: false, error: { code: "SPACE_ALREADY_INITIALIZED", message: "space already initialized" } },
          409,
        );
      }
      const verified = await verifyInviteCode(b.invite_code, this.env.SPACE_MASTER_SECRET, now);
      if (!verified.ok) {
        return jsonRes({ ok: false, error: { code: verified.code, message: "invalid invite" } }, verified.status);
      }
      if (!DEV_ID_RE.test(b.device_id) || !HEX64_RE.test(b.token_sha256_hex) || !HEX64_RE.test(b.owner_pk_hex)) {
        return jsonRes({ ok: false, error: { code: "INVALID_ARGUMENT", message: "invalid device or owner_pk" } }, 400);
      }

      const p = verified.payload;
      const epoch = crypto.randomUUID();
      this.ctx.storage.transactionSync(() => {
        this.initTablesInTx();
        this.metaSet("space_id", p.space_id);
        this.metaSet("space_initialized", "1");
        this.metaSet("space_owner_pk", b.owner_pk_hex.toLowerCase());
        this.metaSet("journal_epoch", epoch);
        this.metaSet("last_archive_seq", "0");
        this.metaSet("max_devices", String(p.max_devices));
        this.metaSet("ops_quota_bytes", String(p.ops_quota_bytes));
        this.metaSet("clip_quota_bytes", String(p.clip_quota_bytes));
        this.metaSet("clip_max_items", String(p.clip_max_items));
        this.metaSet("clip_ttl_ms", String(p.clip_ttl_ms));
        this.sql.exec(
          `INSERT INTO devices (device_id, device_name, token_sha256_hex, scope, created_at_ms, claimed_at_ms, revoked_at_ms) VALUES (?, ?, ?, 'read-write', ?, ?, NULL)`,
          b.device_id,
          b.device_name,
          b.token_sha256_hex.toLowerCase(),
          now,
          now,
        );
      });
      this.initialized = true;
      this.spaceId = p.space_id;
      this.epoch = epoch;
      const emptyDigest = await this.computeKeysDigest();
      this.metaSet("last_archived_keys_digest", emptyDigest);
      await this.rescheduleAlarm(now);

      return jsonRes({
        ok: true,
        space_id: p.space_id,
        device_id: b.device_id,
        scope: "read-write",
        epoch,
      });
    }

    if (req.method === "POST" && path === "/v1/spaces/recover/challenge") {
      await req.text();
      const ownerPk = this.metaGet("space_owner_pk");
      if (!ownerPk) {
        return jsonRes({ ok: false, error: { code: "NOT_FOUND", message: "no space_owner_pk" } }, 404);
      }

      // Prune expired challenges (in-memory only: 0 SQLite reads/writes, 0 setAlarm)
      for (const [cid, entry] of this.challenges.entries()) {
        if (entry.expiresAtMs <= now) this.challenges.delete(cid);
      }
      this.challengeHourWindow = this.challengeHourWindow.filter((ts) => now - ts < 3_600_000);
      if (this.challengeHourWindow.length >= this.challengeHourlyLimit) {
        return jsonRes({ ok: false, error: { code: "RATE_LIMITED", message: "too many challenges" } }, 429);
      }
      this.challengeHourWindow.push(now);

      // Strictly bounded `<= 3` entries: evict oldest FIFO entry when full
      while (this.challenges.size >= CHALLENGE_MAX_ENTRIES) {
        const oldestKey = this.challenges.keys().next().value;
        if (oldestKey === undefined) break;
        this.challenges.delete(oldestKey);
      }

      const challengeBytes = new Uint8Array(32);
      crypto.getRandomValues(challengeBytes);
      const idBytes = new Uint8Array(12);
      crypto.getRandomValues(idBytes);
      const challengeId = `chal_${bytesToHex(idBytes)}`;
      const nonceHex = bytesToHex(challengeBytes);
      const expiresAtMs = now + CHALLENGE_TTL_MS;
      this.challenges.set(challengeId, {
        challengeId,
        nonceHex,
        createdAtMs: now,
        expiresAtMs,
      });

      return jsonRes({
        ok: true,
        challenge_id: challengeId,
        challenge_nonce_hex: nonceHex,
        expires_at_ms: expiresAtMs,
      });
    }

    if (req.method === "POST" && path === "/v1/spaces/recover/bootstrap") {
      const b = (await req.json()) as {
        space_id: string;
        challenge_id: string;
        device_id: string;
        device_name: string;
        token_sha256_hex: string;
        revoke_existing: boolean;
        signature_b64: string;
      };
      if (b.space_id !== this.spaceId) {
        return jsonRes({ ok: false, error: { code: "AUTH_REQUIRED", message: "space_id mismatch" } }, 401);
      }
      // Atomic single-use removal BEFORE signature verification (`F-MT-07` / `interface-contracts.md` §4.2(8))
      const entry = this.challenges.get(b.challenge_id);
      this.challenges.delete(b.challenge_id);
      if (!entry || entry.expiresAtMs <= now) {
        return jsonRes(
          { ok: false, error: { code: "AUTH_REQUIRED", message: "challenge missing or expired" } },
          401,
        );
      }
      if (!DEV_ID_RE.test(b.device_id) || !HEX64_RE.test(b.token_sha256_hex)) {
        return jsonRes({ ok: false, error: { code: "INVALID_ARGUMENT", message: "invalid device fields" } }, 400);
      }
      const ownerPkHex = this.metaGet("space_owner_pk");
      if (!ownerPkHex) {
        return jsonRes({ ok: false, error: { code: "NOT_FOUND", message: "no space_owner_pk" } }, 404);
      }

      let sigBytes: Uint8Array;
      try {
        sigBytes = b64ToBytes(b.signature_b64);
      } catch {
        return jsonRes({ ok: false, error: { code: "AUTH_REQUIRED", message: "invalid base64 signature" } }, 401);
      }
      const msg = buildRecoverMessage(
        this.spaceId,
        entry.challengeId,
        entry.nonceHex,
        b.device_id,
        b.token_sha256_hex.toLowerCase(),
        Boolean(b.revoke_existing),
      );
      const valid = await verifyEd25519RecoverSignature(hexToBytes(ownerPkHex), msg, sigBytes);
      if (!valid) {
        return jsonRes({ ok: false, error: { code: "AUTH_REQUIRED", message: "Ed25519 signature invalid" } }, 401);
      }

      const maxDevices = Number(this.metaGet("max_devices") ?? 12);
      let quotaExceeded = false;
      this.ctx.storage.transactionSync(() => {
        if (b.revoke_existing) {
          this.sql.exec(`UPDATE devices SET revoked_at_ms = COALESCE(revoked_at_ms, ?)`, now);
          this.sql.exec(`DELETE FROM pairing_tickets`);
        } else {
          const activeOrPending = Number(
            this.sql.exec(`SELECT COUNT(*) AS cnt FROM devices WHERE revoked_at_ms IS NULL`).toArray()[0]?.cnt ?? 0,
          );
          if (activeOrPending >= maxDevices) {
            quotaExceeded = true;
            return;
          }
        }
        this.sql.exec(
          `INSERT INTO devices (device_id, device_name, token_sha256_hex, scope, created_at_ms, claimed_at_ms, revoked_at_ms) VALUES (?, ?, ?, 'read-write', ?, ?, NULL)`,
          b.device_id,
          b.device_name,
          b.token_sha256_hex.toLowerCase(),
          now,
          now,
        );
      });
      if (quotaExceeded) {
        return jsonRes({ ok: false, error: { code: "SPACE_QUOTA_EXCEEDED", message: "max_devices reached" } }, 507);
      }
      await this.rescheduleAlarm(now);
      return jsonRes({
        ok: true,
        space_id: this.spaceId,
        device_id: b.device_id,
        scope: "read-write",
        epoch: this.epoch,
      });
    }

    const auth = await this.authenticateBearer(req);
    if (!auth) {
      if (req.body && !req.bodyUsed) await req.body.cancel();
      return jsonRes({ ok: false, error: { code: "AUTH_REQUIRED", message: "unauthorized" } }, 401);
    }

    if (req.method === "POST" && path === "/v1/sync/push") {
      const b = (await req.json()) as {
        key_records?: Array<{ key_id: string; wrap_gen: number; key_record_b64: string }>;
        ops: Array<{ op_id: string; key_id: string | null; envelope_b64: string }>;
      };
      const acked: Array<{ op_id: string; seq: number }> = [];
      this.ctx.storage.transactionSync(() => {
        for (const kr of b.key_records ?? []) {
          this.sql.exec(
            `INSERT OR REPLACE INTO block_keys (key_id, wrap_gen, key_record, created_at_ms, shredded_at_ms) VALUES (?, ?, ?, ?, NULL)`,
            kr.key_id,
            kr.wrap_gen,
            b64ToBytes(kr.key_record_b64),
            now,
          );
        }
        for (const op of b.ops) {
          const dup = this.sql.exec(`SELECT seq FROM ops WHERE op_id = ?`, op.op_id).toArray()[0];
          if (dup) {
            acked.push({ op_id: op.op_id, seq: Number(dup.seq) });
            continue;
          }
          this.sql.exec(
            `INSERT INTO ops (op_id, device_id, created_at, key_id, envelope) VALUES (?, ?, ?, ?, ?)`,
            op.op_id,
            auth.deviceId,
            now,
            op.key_id,
            b64ToBytes(op.envelope_b64),
          );
          const seq = Number(this.sql.exec(`SELECT last_insert_rowid() AS s`).toArray()[0].s);
          acked.push({ op_id: op.op_id, seq });
        }
      });
      if (!this.metaGet("next_archive_at_ms")) {
        this.metaSet("next_archive_at_ms", String(now + this.archiveIntervalMs()));
      }
      await this.rescheduleAlarm(now);
      return jsonRes({ ok: true, epoch: this.epoch, acked, head_seq: this.headSeq() });
    }

    if (req.method === "POST" && path === "/v1/keys/shred") {
      const b = (await req.json()) as {
        seen_seq: number;
        marks: Array<{ mark_id: string; key_id: string; grace_ms: number }>;
      };
      const minGrace = this.tGraceMinMs();
      for (const m of b.marks) {
        if (m.grace_ms < minGrace) {
          return jsonRes({ ok: false, error: { code: "GRACE_TOO_SHORT", message: "grace too short" } }, 422);
        }
      }
      const results: Array<{ key_id: string; state: string; not_before_ms: number }> = [];
      this.ctx.storage.transactionSync(() => {
        for (const m of b.marks) {
          const notBefore = now + m.grace_ms;
          this.sql.exec(
            `INSERT INTO shred_marks (mark_id, key_id, seen_seq, grace_ms, not_before_ms, state, executed_at_ms) VALUES (?, ?, ?, ?, ?, 'scheduled', NULL)`,
            m.mark_id,
            m.key_id,
            b.seen_seq,
            m.grace_ms,
            notBefore,
          );
          results.push({ key_id: m.key_id, state: "scheduled", not_before_ms: notBefore });
        }
      });
      await this.rescheduleAlarm(now);
      return jsonRes({ ok: true, results });
    }

    if (req.method === "GET" && path === "/v1/sync/pull") {
      return jsonRes({
        ok: true,
        epoch: this.epoch,
        head_seq: this.headSeq(),
        keys_digest: await this.computeKeysDigest(),
      });
    }

    return jsonRes({ ok: false, error: { code: "NOT_FOUND", message: "unknown route" } }, 404);
  }

  async alarm(): Promise<void> {
    if (!this.initialized) return;
    const now = this.nowMs();
    let executedShreds = 0;
    const expiredClipR2Keys: string[] = [];

    this.ctx.storage.transactionSync(() => {
      for (const m of this.sql
        .exec(
          `SELECT DISTINCT key_id FROM shred_marks WHERE state = 'scheduled' AND not_before_ms IS NOT NULL AND not_before_ms <= ?`,
          now,
        )
        .toArray()) {
        executedShreds++;
        this.sql.exec(
          `UPDATE block_keys SET key_record = NULL, shredded_at_ms = COALESCE(shredded_at_ms, ?) WHERE key_id = ?`,
          now,
          m.key_id,
        );
        this.sql.exec(
          `UPDATE shred_marks SET state = 'executed', executed_at_ms = ? WHERE key_id = ? AND state IN ('pending_confirm', 'scheduled')`,
          now,
          m.key_id,
        );
      }
      for (const t of this.sql
        .exec(`SELECT pair_id, kind, device_id FROM pairing_tickets WHERE expires_at_ms <= ?`, now)
        .toArray()) {
        this.sql.exec(`DELETE FROM pairing_tickets WHERE pair_id = ?`, t.pair_id);
        if (t.kind === "pair") {
          this.sql.exec(`DELETE FROM devices WHERE device_id = ? AND claimed_at_ms IS NULL`, t.device_id);
        }
      }
      for (const c of this.sql
        .exec(`SELECT clip_id, r2_key FROM clip_items WHERE expires_at_ms <= ?`, now)
        .toArray()) {
        if (c.r2_key !== null) expiredClipR2Keys.push(String(c.r2_key));
        this.sql.exec(`DELETE FROM clip_items WHERE clip_id = ?`, c.clip_id);
      }
    });

    if (expiredClipR2Keys.length > 0) {
      await this.env.ARCHIVE_BUCKET.delete(expiredClipR2Keys);
    }

    // 1. Archive new ops if `head_seq > last_archive_seq`
    const headSeq = this.headSeq();
    const lastArchiveSeq = Number(this.metaGet("last_archive_seq") ?? 0);
    if (headSeq > lastArchiveSeq) {
      const opsBatch = this.sql
        .exec(`SELECT seq, op_id, key_id, device_id, created_at FROM ops WHERE seq > ? ORDER BY seq ASC`, lastArchiveSeq)
        .toArray();
      if (opsBatch.length > 0) {
        const fromSeq = Number(opsBatch[0].seq);
        const toSeq = Number(opsBatch[opsBatch.length - 1].seq);
        const r2OpsKey = `archives/ops/${this.spaceId}/${this.epoch}/${String(fromSeq).padStart(12, "0")}-${String(toSeq).padStart(12, "0")}.mna1`;
        if (!(await this.env.ARCHIVE_BUCKET.head(r2OpsKey))) {
          await this.env.ARCHIVE_BUCKET.put(
            r2OpsKey,
            enc.encode(JSON.stringify({ magic: "MNA1", epoch: this.epoch, fromSeq, toSeq, count: opsBatch.length })),
          );
        }
        this.metaSet("last_archive_seq", String(toSeq));
      }
    }

    // 2. CRITICAL `INV-MT-IDLE-ALARM` (`F-MT-06`):
    // Whenever `currentKeysDigest !== lastArchivedKeysDigest` (including post-shred execution when `now < nextArchiveAt`!),
    // immediately overwrite `archives/keys/latest/<space_id>.mnks` to purge shredded keys before entering idle hibernation!
    const currentKeysDigest = await this.computeKeysDigest();
    const lastArchivedKeysDigest = this.metaGet("last_archived_keys_digest") ?? "";
    const nextArchiveAt = Number(this.metaGet("next_archive_at_ms") ?? 0);

    if (currentKeysDigest !== lastArchivedKeysDigest || (executedShreds > 0)) {
      const mnksBytes = this.encodeMnksSnapshot(now);
      const day = new Date(now).toISOString().slice(0, 10);
      await this.env.ARCHIVE_BUCKET.put(`archives/keys/latest/${this.spaceId}.mnks`, mnksBytes);
      await this.env.ARCHIVE_BUCKET.put(`archives/keys/history/${this.spaceId}/${day}.mnks`, mnksBytes);
      this.metaSet("last_archived_keys_digest", currentKeysDigest);
    }

    if (now >= nextArchiveAt) {
      this.metaSet("next_archive_at_ms", String(now + this.archiveIntervalMs()));
    }

    await this.rescheduleAlarm(now);
  }
}

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    const url = new URL(req.url);
    const path = url.pathname;

    // Route 1: `POST /v1/spaces/create` — validate invite HMAC + space_id MAC at edge BEFORE waking DO
    if (req.method === "POST" && path === "/v1/spaces/create") {
      const cloned = (await req.clone().json()) as { invite_code?: unknown };
      if (typeof cloned.invite_code !== "string") {
        await req.body?.cancel();
        return jsonRes({ ok: false, error: { code: "INVALID_ARGUMENT", message: "missing invite_code" } }, 400);
      }
      const verified = await verifyInviteCode(cloned.invite_code, env.SPACE_MASTER_SECRET, Date.now());
      if (!verified.ok) {
        await req.body?.cancel();
        return jsonRes({ ok: false, error: { code: verified.code, message: "edge rejected invite" } }, verified.status);
      }
      edgeDoDispatchCount++;
      return env.SYNC_DO.get(env.SYNC_DO.idFromName(verified.payload.space_id)).fetch(req);
    }

    // Route 2: `POST /v1/spaces/recover/*` — validate `space_id` MAC at edge BEFORE waking DO
    if (req.method === "POST" && path.startsWith("/v1/spaces/recover/")) {
      const cloned = (await req.clone().json()) as { space_id?: unknown };
      if (typeof cloned.space_id !== "string" || !(await verifySpaceIdMac(cloned.space_id, env.SPACE_MASTER_SECRET))) {
        await req.body?.cancel();
        return jsonRes({ ok: false, error: { code: "AUTH_REQUIRED", message: "invalid space_id MAC" } }, 401);
      }
      edgeDoDispatchCount++;
      return env.SYNC_DO.get(env.SYNC_DO.idFromName(cloned.space_id)).fetch(req);
    }

    // Route 3: Self-routing `mnt_<space_id>_<64hex>` bearer token — validate MAC at edge BEFORE waking DO
    const auth = req.headers.get("authorization") ?? "";
    const token = auth.startsWith("Bearer ") ? auth.slice(7) : "";
    const tokMatch = DEVICE_TOKEN_RE.exec(token);
    if (!tokMatch) {
      if (req.body && !req.bodyUsed) await req.body.cancel();
      return jsonRes({ ok: false, error: { code: "AUTH_REQUIRED", message: "malformed bearer token" } }, 401);
    }
    const spaceId = tokMatch[1];
    if (!(await verifySpaceIdMac(spaceId, env.SPACE_MASTER_SECRET))) {
      if (req.body && !req.bodyUsed) await req.body.cancel();
      return jsonRes({ ok: false, error: { code: "AUTH_REQUIRED", message: "invalid token space_id MAC" } }, 401);
    }

    edgeDoDispatchCount++;
    return env.SYNC_DO.get(env.SYNC_DO.idFromName(spaceId)).fetch(req);
  },
};
